//! Qui fait la requête, et ce qu'il a le droit de faire. À mettre en paramètre d'une fonction d'adresse :
//! `Anyone` (visiteur compris), `Member` (compte), `Admin` (premier compte).
use axum::{extract::FromRequestParts, http::{HeaderMap, request::Parts}};
use rusqlite::{Row, params};

use crate::{App, accounts::User, db::now, error::{ApiError, Result}};

pub const SESSION_COOKIE: &str = "docagent_session";
pub const GUEST_COOKIE: &str = "docagent_visiteur";
pub const NONCE_COOKIE: &str = "docagent_nonce";
/// Espace commun à tous les comptes, qui reçoit les documents déjà présents.
pub const HOME: i64 = 1;

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS workspaces (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, description TEXT,
  system_prompt TEXT, created_by INTEGER, settings TEXT NOT NULL DEFAULT '{}', created_at REAL NOT NULL, updated_at REAL NOT NULL);
CREATE TABLE IF NOT EXISTS members (workspace_id INTEGER NOT NULL REFERENCES workspaces (id) ON DELETE CASCADE,
  user_id INTEGER NOT NULL, role TEXT NOT NULL, created_at REAL NOT NULL, PRIMARY KEY (workspace_id, user_id));
CREATE TABLE IF NOT EXISTS workspace_documents (id INTEGER PRIMARY KEY AUTOINCREMENT,
  workspace_id INTEGER NOT NULL REFERENCES workspaces (id) ON DELETE CASCADE, doc_id TEXT NOT NULL, uploaded_by INTEGER,
  access TEXT NOT NULL DEFAULT 'workspace', created_at REAL NOT NULL, updated_at REAL NOT NULL, UNIQUE (workspace_id, doc_id));
CREATE TABLE IF NOT EXISTS documents (doc_id TEXT PRIMARY KEY, user_id INTEGER NOT NULL);
INSERT OR IGNORE INTO workspaces (id, name, description, created_at, updated_at)
  VALUES (1, 'Documents de santé', 'Espace commun à tous les comptes', unixepoch(), unixepoch());
";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role { Viewer, Editor, Owner }

impl Role {
    pub fn parse(name: &str) -> Option<Role> { Some(match name { "viewer" => Role::Viewer, "editor" => Role::Editor, "owner" => Role::Owner, _ => return None }) }
    pub fn name(self) -> &'static str { match self { Role::Viewer => "viewer", Role::Editor => "editor", Role::Owner => "owner" } }
}

/// Un document dans un espace. L'interface le désigne par `id`, l'assistant par `doc_id`.
#[derive(Clone, Debug)]
pub struct DocRef { pub id: i64, pub workspace_id: i64, pub doc_id: String, pub uploaded_by: Option<i64>, pub access: String, pub created_at: f64, pub updated_at: f64 }

fn read_ref(r: &Row) -> rusqlite::Result<DocRef> {
    Ok(DocRef { id: r.get("id")?, workspace_id: r.get("workspace_id")?, doc_id: r.get("doc_id")?, uploaded_by: r.get("uploaded_by")?, access: r.get("access")?, created_at: r.get("created_at")?, updated_at: r.get("updated_at")? })
}

pub struct Anyone { pub app: App, pub user: User, pub admin: bool, pub guest_token: String, pub session: String }
pub struct Member(pub Anyone);
pub struct Admin(pub Anyone);
impl std::ops::Deref for Member { type Target = Anyone; fn deref(&self) -> &Anyone { &self.0 } }
impl std::ops::Deref for Admin { type Target = Anyone; fn deref(&self) -> &Anyone { &self.0 } }

/// Le préfixe « __Host- » interdit à un autre sous-domaine de remplacer le cookie. Il exige HTTPS.
pub fn cookie_name(app: &App, name: &str) -> String { if app.config.https { format!("__Host-{name}") } else { name.into() } }

pub fn cookie(app: &App, headers: &HeaderMap, name: &str) -> String {
    let name = cookie_name(app, name);
    headers.get_all("cookie").iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';'))
        .filter_map(|c| c.trim().split_once('=')).find(|(k, _)| *k == name).map(|(_, v)| v.to_string()).unwrap_or_default()
}

/// Valeur d'un en-tête Set-Cookie. seconds = 0 efface le cookie. HttpOnly : aucun script de la page ne peut le lire.
pub fn set_cookie(app: &App, name: &str, value: &str, seconds: i64) -> String {
    format!("{}={value}; Path=/; Max-Age={seconds}; HttpOnly; SameSite=Lax{}", cookie_name(app, name), if app.config.https { "; Secure" } else { "" })
}

pub fn browser(headers: &HeaderMap) -> &str { headers.get("user-agent").and_then(|v| v.to_str().ok()).unwrap_or("") }

/// Jeton personnel d'un script : « Authorization: Bearer … ».
pub fn bearer(headers: &HeaderMap) -> Option<&str> {
    let (kind, token) = headers.get("authorization")?.to_str().ok()?.split_once(' ')?;
    kind.eq_ignore_ascii_case("bearer").then(|| token.trim())
}

impl FromRequestParts<App> for Anyone {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self> {
        // Avec un jeton, les cookies ne comptent pas : c'est ce qui permet de ne pas contrôler l'origine (security.rs).
        if let Some(token) = bearer(&parts.headers) {
            let user = crate::me::token_user(app, token)?.ok_or_else(|| ApiError::new(401, "Ce jeton n'est pas valide ou a expiré."))?;
            return Ok(Anyone { admin: app.accounts.is_admin(&user)?, app: app.clone(), user, guest_token: String::new(), session: String::new() });
        }
        let (session, guest_token) = (cookie(app, &parts.headers, SESSION_COOKIE), cookie(app, &parts.headers, GUEST_COOKIE));
        let user = match app.accounts.session_user(&session, browser(&parts.headers))? { Some(user) => user, None => app.accounts.guest_user(&guest_token)? };
        Ok(Anyone { admin: app.accounts.is_admin(&user)?, app: app.clone(), user, guest_token, session })
    }
}
impl FromRequestParts<App> for Member {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self> {
        let who = Anyone::from_request_parts(parts, app).await?;
        if who.user.is_guest() { return Err(ApiError::new(401, "Connectez-vous pour continuer.")); }
        Ok(Member(who))
    }
}
impl FromRequestParts<App> for Admin {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self> {
        let who = Member::from_request_parts(parts, app).await?.0;
        if !who.admin { return Err(ApiError::forbidden("Réservé à l'administrateur.")); }
        Ok(Admin(who))
    }
}

impl App {
    /// Rôle dans un espace. L'espace commun est ouvert à tous : chaque compte y ajoute des documents, l'administrateur le gère.
    pub fn role(&self, user: &User, ws: i64) -> Result<Option<Role>> {
        if self.db.one("SELECT 1 FROM workspaces WHERE id = ?", [ws], |_| Ok(()))?.is_none() { return Ok(None); }
        if self.accounts.is_admin(user)? { return Ok(Some(Role::Owner)); }
        let found: Option<String> = if user.is_guest() { None } else { self.db.one("SELECT role FROM members WHERE workspace_id = ? AND user_id = ?", params![ws, user.id], |r| r.get(0))? };
        Ok(match found { Some(name) => Role::parse(&name), None if ws == HOME => Some(if user.is_guest() { Role::Viewer } else { Role::Editor }), None => None })
    }

    /// Tous les documents d'un espace, sans regarder les droits. L'espace commun adopte ceux qui n'ont pas d'espace.
    pub async fn all_documents(&self, ws: i64) -> Result<Vec<DocRef>> {
        let library = self.worker.documents().await?;
        if ws == HOME {
            let at = now();
            self.db.transaction(|t| {
                for d in &library {
                    t.execute("INSERT OR IGNORE INTO workspace_documents (workspace_id, doc_id, uploaded_by, created_at, updated_at) \
                               SELECT ?1, ?2, (SELECT user_id FROM documents WHERE doc_id = ?2), ?3, ?3 \
                               WHERE NOT EXISTS (SELECT 1 FROM workspace_documents WHERE doc_id = ?2)", params![HOME, d.id, at])?;
                }
                Ok(())
            })?;
        }
        let rows = self.db.all("SELECT * FROM workspace_documents WHERE workspace_id = ? ORDER BY id", [ws], read_ref)?;
        Ok(rows.into_iter().filter(|r| library.iter().any(|d| d.id == r.doc_id)).collect())
    }
}

impl Anyone {
    /// La requête vient d'un script muni d'un jeton, pas d'une page du site.
    pub fn by_token(&self) -> bool { !self.user.is_guest() && self.session.is_empty() }

    pub fn require(&self, ws: i64, role: Role) -> Result<Role> {
        // Ne révèle pas qu'un espace existe.
        let mine = self.app.role(&self.user, ws)?.ok_or_else(|| ApiError::missing("Espace introuvable."))?;
        if mine < role { return Err(ApiError::forbidden("Vous n'avez pas le droit de faire cette action dans cet espace.")); }
        Ok(mine)
    }

    /// Documents que cette personne peut lire : un document restreint se limite à son auteur et aux propriétaires.
    pub async fn documents(&self, ws: i64) -> Result<Vec<DocRef>> {
        let role = self.require(ws, Role::Viewer)?;
        Ok(self.app.all_documents(ws).await?.into_iter()
            .filter(|d| d.access == "workspace" || role == Role::Owner || (!self.user.is_guest() && d.uploaded_by == Some(self.user.id))).collect())
    }

    pub async fn document(&self, id: i64) -> Result<DocRef> {
        let missing = || ApiError::missing("Document introuvable.");
        let ws: i64 = self.app.db.one("SELECT workspace_id FROM workspace_documents WHERE id = ?", [id], |r| r.get(0))?.ok_or_else(missing)?;
        self.documents(ws).await.map_err(|e| if e.status == 404 { missing() } else { e })?.into_iter().find(|d| d.id == id).ok_or_else(missing)
    }
}
