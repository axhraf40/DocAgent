//! Comptes et sessions. Mêmes tables et mêmes règles que docagent/accounts.py : les comptes existants continuent de marcher.
//! Aucun mot de passe ni jeton n'est écrit en clair.
use rand::{TryRngCore, rngs::OsRng};
use rusqlite::{OptionalExtension, Row, params};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use unicode_normalization::UnicodeNormalization;

use crate::{db::{Db, now}, error::{ApiError, Result}, text::clip};

pub const SESSION_DAYS: i64 = 7;
const IDLE_HOURS: f64 = 12.0;
pub const MIN_PASSWORD: usize = 8;
const MAX_FAILURES: i64 = 5;
const LOCK_SECONDS: f64 = 900.0;
const MAX_PER_ADDRESS: i64 = 30;
pub const GUEST_QUESTIONS: i64 = 3;

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS users (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, email TEXT NOT NULL,
  provider TEXT NOT NULL, password BLOB, created_at REAL NOT NULL, UNIQUE (provider, email));
CREATE TABLE IF NOT EXISTS browser_sessions (token_hash TEXT PRIMARY KEY, user_id INTEGER NOT NULL REFERENCES users(id),
  browser TEXT NOT NULL, seen_at REAL NOT NULL, expires_at REAL NOT NULL);
CREATE TABLE IF NOT EXISTS login_failures (email TEXT PRIMARY KEY, failures INTEGER NOT NULL, last_at REAL NOT NULL);
CREATE TABLE IF NOT EXISTS guests (token_hash TEXT PRIMARY KEY, questions INTEGER NOT NULL, user_id INTEGER REFERENCES users(id));
";

#[derive(Clone, Debug, PartialEq)]
pub struct User { pub id: i64, pub name: String, pub email: String, /** local, google ou guest */ pub provider: String }

impl User {
    /// Visiteur qui n'a encore rien demandé.
    pub fn guest() -> Self { User { id: 0, name: "Invité".into(), email: String::new(), provider: "guest".into() } }
    pub fn is_guest(&self) -> bool { self.provider == "guest" }
}

pub fn read_user(r: &Row) -> rusqlite::Result<User> {
    Ok(User { id: r.get("id")?, name: r.get("name")?, email: r.get("email")?, provider: r.get("provider")? })
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    OsRng.try_fill_bytes(&mut out).expect("le système ne fournit pas de nombres aléatoires");
    out
}

pub fn random_token() -> String {
    use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
    BASE64_URL_SAFE_NO_PAD.encode(random_bytes::<32>())
}

pub fn hash(token: &str) -> String { hex::encode(Sha256::digest(token.as_bytes())) }

fn derive(password: &str, salt: &[u8]) -> [u8; 32] {
    // Un même accent peut être codé de deux façons selon le clavier : NFKC les ramène à une seule.
    let secret: String = password.nfkc().collect();
    let mut out = [0u8; 32];
    scrypt::scrypt(secret.as_bytes(), salt, &scrypt::Params::new(15, 8, 3, 32).expect("réglages scrypt"), &mut out).expect("longueur scrypt");
    out
}

fn sealed(password: &str) -> Vec<u8> {
    let salt = random_bytes::<16>();
    [salt.as_slice(), &derive(password, &salt)].concat()
}

fn clean_email(email: &str) -> String { email.trim().to_lowercase() }

fn valid_email(email: &str) -> bool {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"^[^@\s<>"',;]+@[^@\s<>"',;]+\.[^@\s<>"',;.]+$"#).unwrap()
    });
    email.len() <= 254 && RE.is_match(email)
}

fn check_password(password: &str) -> Result<()> {
    if password.chars().count() < MIN_PASSWORD { return Err(ApiError::bad(format!("Le mot de passe doit compter au moins {MIN_PASSWORD} caractères."))); }
    if password.len() > 1024 { return Err(ApiError::bad("Ce mot de passe est trop long.")); }
    Ok(())
}

/// Les fonctions qui calculent un mot de passe prennent du temps : appelez-les avec tokio::task::spawn_blocking.
#[derive(Clone)]
pub struct Accounts { db: Db }

impl Accounts {
    pub fn new(db: Db) -> Self { Self { db } }

    pub fn create(&self, name: &str, email: &str, password: &str) -> Result<User> {
        let (name, email) = (clip(name, 80), clean_email(email));
        if name.is_empty() { return Err(ApiError::bad("Indiquez votre nom.")); }
        if !valid_email(&email) { return Err(ApiError::bad("Cette adresse e-mail n'est pas valide.")); }
        check_password(password)?;
        self.insert(&name, &email, "local", Some(sealed(password)))?.ok_or_else(|| ApiError::bad("Un compte existe déjà avec cette adresse."))
    }

    pub fn verify(&self, email: &str, password: &str) -> Result<User> {
        let email = clean_email(email);
        // L'essai est compté avant le calcul : des essais simultanés ne contournent pas la limite.
        self.count(&email, MAX_FAILURES)?;
        let row = self.db.one("SELECT * FROM users WHERE provider = 'local' AND email = ?", [&email],
                              |r| Ok((read_user(r)?, r.get::<_, Option<Vec<u8>>>("password")?)))?;
        let (user, stored) = match row { Some((u, Some(p))) if p.len() == 48 => (Some(u), p), _ => (None, vec![7; 48]) };
        // Le calcul a lieu même sans compte, pour que la durée ne révèle pas les adresses connues.
        let password = if password.len() > 1024 { "" } else { password };
        let same: bool = derive(password, &stored[..16]).as_slice().ct_eq(&stored[16..]).into();
        match user {
            Some(user) if same => { self.db.run("DELETE FROM login_failures WHERE email = ?", [&email])?; Ok(user) }
            _ => Err(ApiError::new(401, "Adresse ou mot de passe incorrect.")),
        }
    }

    pub fn change_password(&self, user: &User, current: &str, new: &str) -> Result<()> {
        if user.provider != "local" { return Err(ApiError::bad("Ce compte utilise Google : il n'a pas de mot de passe ici.")); }
        if self.verify(&user.email, current).map_err(|e| if e.status == 401 { ApiError::forbidden("Le mot de passe actuel est incorrect.") } else { e })?.id != user.id {
            return Err(ApiError::forbidden("Le mot de passe actuel est incorrect."));
        }
        check_password(new)?;
        self.db.run("UPDATE users SET password = ? WHERE id = ?", params![sealed(new), user.id])?;
        Ok(())
    }

    /// Compte lié à une adresse que Google a vérifiée, distinct du compte local de même adresse.
    pub fn google(&self, email: &str, name: &str) -> Result<User> {
        let (email, name) = (clean_email(email), clip(name, 80));
        if email.is_empty() { return Err(ApiError::bad("Google n'a pas transmis d'adresse e-mail.")); }
        if let Some(user) = self.insert(if name.is_empty() { &email } else { &name }, &email, "google", None)? { return Ok(user); }
        self.db.one("SELECT * FROM users WHERE provider = 'google' AND email = ?", [&email], read_user)?.ok_or_else(|| ApiError::new(500, "Compte introuvable."))
    }

    /// Premier compte créé : il gère aussi ce qui appartient aux autres.
    pub fn administrator(&self) -> Result<Option<i64>> {
        Ok(self.db.one("SELECT MIN(id) FROM users WHERE provider IN ('local', 'google')", [], |r| r.get(0))?.flatten())
    }

    pub fn is_admin(&self, user: &User) -> Result<bool> { Ok(!user.is_guest() && self.administrator()? == Some(user.id)) }

    pub fn rename(&self, user: &User, name: &str) -> Result<String> {
        let name = clip(name, 80);
        if name.is_empty() { return Err(ApiError::bad("Indiquez votre nom.")); }
        self.db.run("UPDATE users SET name = ? WHERE id = ?", params![name, user.id])?;
        Ok(name)
    }

    fn insert(&self, name: &str, email: &str, provider: &str, password: Option<Vec<u8>>) -> Result<Option<User>> {
        self.db.one("INSERT INTO users (name, email, provider, password, created_at) VALUES (?, ?, ?, ?, ?) \
                     ON CONFLICT (provider, email) DO NOTHING RETURNING *", params![name, email, provider, password, now()], read_user)
    }

    fn count(&self, key: &str, limit: i64) -> Result<()> {
        let at = now();
        self.db.transaction(|t| {
            t.execute("DELETE FROM login_failures WHERE last_at <= ?", [at - LOCK_SECONDS])?;
            let known: Option<(i64, f64)> = t.query_row("SELECT failures, last_at FROM login_failures WHERE email = ?", [key], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
            if let Some((failures, last)) = known && failures >= limit {
                let minutes = ((last + LOCK_SECONDS - at) / 60.0).ceil().max(1.0) as i64;
                return Err(ApiError::new(429, format!("Trop d'essais. Réessayez dans {minutes} minute{}.", if minutes > 1 { "s" } else { "" })));
            }
            t.execute("INSERT INTO login_failures VALUES (?1, 1, ?2) ON CONFLICT (email) DO UPDATE SET failures = failures + 1, last_at = ?2", params![key, at])?;
            Ok(())
        })
    }

    /// Freine les essais répétés depuis une même adresse IP. En majuscules : une adresse e-mail ne peut pas prendre cette clé.
    pub fn count_address(&self, address: &str) -> Result<()> { self.count(&format!("IP:{address}"), MAX_PER_ADDRESS) }

    // Sessions

    /// Le jeton est toujours neuf : un jeton connu avant la connexion ne donne accès à rien.
    pub fn open_session(&self, user: &User, browser: &str) -> Result<String> {
        let (token, at) = (random_token(), now());
        self.db.transaction(|t| {
            t.execute("DELETE FROM browser_sessions WHERE expires_at <= ? OR seen_at <= ?", [at, at - IDLE_HOURS * 3600.0])?;
            t.execute("INSERT INTO browser_sessions VALUES (?, ?, ?, ?, ?)", params![hash(&token), user.id, hash(browser), at, at + SESSION_DAYS as f64 * 86400.0])?;
            Ok(())
        })?;
        Ok(token)
    }

    /// Utilisateur de cette session. Un jeton présenté par un autre navigateur est refusé.
    pub fn session_user(&self, token: &str, browser: &str) -> Result<Option<User>> {
        if token.is_empty() { return Ok(None); }
        let (at, key) = (now(), hash(token));
        let row = self.db.one("SELECT users.*, seen_at FROM browser_sessions s JOIN users ON users.id = s.user_id \
                               WHERE token_hash = ? AND browser = ? AND expires_at > ? AND seen_at > ?",
                              params![key, hash(browser), at, at - IDLE_HOURS * 3600.0], |r| Ok((read_user(r)?, r.get::<_, f64>("seen_at")?)))?;
        if let Some((_, seen)) = &row && at - seen > 60.0 { self.db.run("UPDATE browser_sessions SET seen_at = ? WHERE token_hash = ?", params![at, key])?; }
        Ok(row.map(|(user, _)| user))
    }

    /// La session est-elle encore ouverte ? Ne compte pas comme une activité, à la différence de session_user.
    pub fn session_open(&self, token: &str) -> Result<bool> {
        let at = now();
        Ok(self.db.one("SELECT 1 FROM browser_sessions WHERE token_hash = ? AND expires_at > ? AND seen_at > ?",
                       params![hash(token), at, at - IDLE_HOURS * 3600.0], |_| Ok(()))?.is_some())
    }

    pub fn close_session(&self, token: &str) -> Result<()> { self.db.run("DELETE FROM browser_sessions WHERE token_hash = ?", [hash(token)])?; Ok(()) }

    pub fn close_all_sessions(&self, user: &User) -> Result<()> { self.db.run("DELETE FROM browser_sessions WHERE user_id = ?", [user.id])?; Ok(()) }

    // Visiteurs sans compte

    pub fn guest_left(&self, token: &str) -> Result<i64> {
        let asked: i64 = self.db.one("SELECT questions FROM guests WHERE token_hash = ?", [hash(token)], |r| r.get(0))?.unwrap_or(0);
        Ok((GUEST_QUESTIONS - asked).max(0))
    }

    /// Visiteur déjà connu de ce navigateur, avec son numéro ; sinon User::guest().
    pub fn guest_user(&self, token: &str) -> Result<User> {
        if token.is_empty() { return Ok(User::guest()); }
        let id: Option<i64> = self.db.one("SELECT user_id FROM guests WHERE token_hash = ?", [hash(token)], |r| r.get(0))?.flatten();
        Ok(User { id: id.unwrap_or(0), ..User::guest() })
    }

    /// Compte une question et rend le visiteur, ou None si la limite est atteinte, même avec plusieurs onglets.
    pub fn use_guest_question(&self, token: &str) -> Result<Option<User>> {
        if token.is_empty() { return Err(ApiError::bad("Votre navigateur refuse les cookies. Connectez-vous pour poser une question.")); }
        let key = hash(token);
        self.db.transaction(|t| {
            let counted = t.execute("INSERT INTO guests VALUES (?1, 1, NULL) ON CONFLICT (token_hash) DO UPDATE SET questions = questions + 1 WHERE questions < ?2", params![key, GUEST_QUESTIONS])?;
            if counted == 0 { return Ok(None); }
            let known: Option<i64> = t.query_row("SELECT user_id FROM guests WHERE token_hash = ?", [&key], |r| r.get(0))?;
            let id = match known {
                Some(id) => id,
                None => {
                    t.execute("INSERT INTO users (name, email, provider, created_at) VALUES ('Invité', ?, 'guest', ?)", params![hex::encode(random_bytes::<16>()), now()])?;
                    let id = t.last_insert_rowid();
                    t.execute("UPDATE guests SET user_id = ? WHERE token_hash = ?", params![id, key])?;
                    id
                }
            };
            Ok(Some(User { id, ..User::guest() }))
        })
    }

    /// Une question restée sans réponse à cause d'une panne ne compte pas.
    pub fn return_guest_question(&self, token: &str) -> Result<()> {
        self.db.run("UPDATE guests SET questions = questions - 1 WHERE token_hash = ? AND questions > 0", [hash(token)])?;
        Ok(())
    }

    /// Détache le visiteur de ce navigateur et rend son numéro. Le nombre de questions posées est gardé.
    pub fn release_guest(&self, token: &str) -> Result<Option<i64>> {
        let key = hash(token);
        self.db.transaction(|t| {
            let id: Option<Option<i64>> = t.query_row("SELECT user_id FROM guests WHERE token_hash = ?", [&key], |r| r.get(0)).optional()?;
            t.execute("UPDATE guests SET user_id = NULL WHERE token_hash = ?", [&key])?;
            Ok(id.flatten())
        })
    }
}
