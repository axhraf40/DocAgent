//! Compte de la personne connectée : profil, mot de passe, préférences et jetons d'accès personnels.
use axum::{Json, Router, extract::{FromRequest, Path, Query, Request}, http::{HeaderValue, StatusCode, header}, response::{IntoResponse, Response}, routing::{delete, get, patch, post}};
use rusqlite::{Row, params};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};

use crate::{App, accounts::{self, User, random_token, read_user}, caller::{Anyone, Member, SESSION_COOKIE, set_cookie}, db::{iso, now, parsed}, error::{ApiError, Result}, notifications::KINDS, text::clip};

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS api_tokens (id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  name TEXT NOT NULL, token_hash TEXT NOT NULL UNIQUE, prefix TEXT NOT NULL, created_at REAL NOT NULL, expires_at REAL,
  last_used_at REAL, revoked INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS preferences (user_id INTEGER PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
  prefs TEXT NOT NULL DEFAULT '{}', bell_seen_at REAL NOT NULL DEFAULT 0);
";

const MAX_TOKENS: i64 = 50;
const MODES: [&str; 3] = ["Quick", "Thorough", "Research"];

pub fn routes() -> Router<App> {
    Router::new().route("/auth/config", get(config)).route("/auth/me", get(me)).route("/auth/logout", post(logout)).route("/auth/password", post(password))
        .route("/auth/tokens", get(tokens).post(create_token)).route("/auth/tokens/{id}", delete(revoke_token))
        .route("/me/preferences", get(preferences).patch(change_preferences)).route("/me/profile", patch(profile))
}

/// Corps JSON d'une requête. Un corps invalide reçoit un refus en français, au format de l'interface.
pub struct Body<T>(pub T);
impl<T: DeserializeOwned> FromRequest<App> for Body<T> {
    type Rejection = ApiError;
    async fn from_request(request: Request, app: &App) -> Result<Self> {
        match Json::<T>::from_request(request, app).await {
            Ok(Json(body)) => Ok(Body(body)),
            Err(e) if e.status() == StatusCode::PAYLOAD_TOO_LARGE => Err(ApiError::new(413, "La requête est trop longue.")),
            Err(_) => Err(ApiError::new(422, "La demande est incomplète ou mal écrite.")),
        }
    }
}

async fn config(axum::extract::State(app): axum::extract::State<App>) -> Json<Value> {
    Json(json!({"mode": "cookie", "google": !app.config.google_client_id.trim().is_empty(), "signup": true}))
}

async fn me(who: Anyone) -> Result<Json<Value>> {
    let guest = who.user.is_guest();
    Ok(Json(json!({
        "id": if guest { None } else { Some(who.user.id) }, "email": if guest { "" } else { &who.user.email }, "name": who.user.name,
        "is_admin": who.admin, "auth_provider": who.user.provider, "guest": guest,
        "guest_left": if guest { Some(who.app.accounts.guest_left(&who.guest_token)?) } else { None },
    })))
}

/// Un script muni d'un jeton ne gère pas le compte : un jeton volé ne permet pas d'en créer d'autres.
fn from_the_site(who: &Anyone) -> Result<()> {
    if who.by_token() { return Err(ApiError::forbidden("Cette action se fait depuis le site, pas avec un jeton.")); }
    Ok(())
}

fn signed_out(app: &App) -> Response {
    let mut response = StatusCode::NO_CONTENT.into_response();
    if let Ok(v) = HeaderValue::from_str(&set_cookie(app, SESSION_COOKIE, "", 0)) { response.headers_mut().insert(header::SET_COOKIE, v); }
    response
}

#[derive(Deserialize)]
struct Logout { #[serde(default)] everywhere: bool }

async fn logout(who: Anyone, Query(q): Query<Logout>) -> Result<Response> {
    from_the_site(&who)?;
    who.app.accounts.close_session(&who.session)?;
    if q.everywhere && !who.user.is_guest() { who.app.accounts.close_all_sessions(&who.user)?; }
    Ok(signed_out(&who.app))
}

#[derive(Deserialize)]
struct PasswordIn { #[serde(default)] current_password: String, new_password: String }

/// Change le mot de passe et ferme toutes les sessions, celle-ci comprise.
async fn password(who: Member, Body(b): Body<PasswordIn>) -> Result<Response> {
    from_the_site(&who)?;
    let (app, user) = (who.app.clone(), who.user.clone());
    tokio::task::spawn_blocking(move || {
        app.accounts.change_password(&user, &b.current_password, &b.new_password)?;
        app.accounts.close_all_sessions(&user)
    }).await??;
    Ok(signed_out(&who.app))
}

#[derive(Deserialize)]
struct ProfileIn { name: String }

async fn profile(who: Member, Body(b): Body<ProfileIn>) -> Result<Json<Value>> {
    let name = who.app.accounts.rename(&who.user, &b.name)?;
    Ok(Json(json!({"id": who.user.id, "email": who.user.email, "name": name})))
}

// Jetons personnels

/// Compte auquel appartient ce jeton, s'il est encore valable.
pub fn token_user(app: &App, token: &str) -> Result<Option<User>> {
    let (at, key) = (now(), accounts::hash(token));
    let user = app.db.one("SELECT u.* FROM api_tokens t JOIN users u ON u.id = t.user_id \
                           WHERE token_hash = ? AND revoked = 0 AND (expires_at IS NULL OR expires_at > ?)", params![key, at], read_user)?;
    if user.is_some() { app.db.run("UPDATE api_tokens SET last_used_at = ?1 WHERE token_hash = ?2 AND COALESCE(last_used_at, 0) < ?1 - 60", params![at, key])?; }
    Ok(user)
}

/// Dates sans « Z » final : l'interface l'ajoute elle-même pour les jetons.
fn read_token(r: &Row) -> rusqlite::Result<Value> {
    let date = |at: f64| iso(at).trim_end_matches('Z').to_string();
    Ok(json!({"id": r.get::<_, i64>("id")?, "name": r.get::<_, String>("name")?, "prefix": r.get::<_, String>("prefix")?,
              "created_at": date(r.get("created_at")?), "expires_at": r.get::<_, Option<f64>>("expires_at")?.map(date),
              "last_used_at": r.get::<_, Option<f64>>("last_used_at")?.map(date), "revoked": r.get::<_, bool>("revoked")?}))
}

async fn tokens(who: Member) -> Result<Json<Vec<Value>>> {
    from_the_site(&who)?;
    Ok(Json(who.app.db.all("SELECT * FROM api_tokens WHERE user_id = ? ORDER BY id DESC", [who.user.id], read_token)?))
}

#[derive(Deserialize)]
struct TokenIn { name: String, expires_days: Option<i64> }

async fn create_token(who: Member, Body(b): Body<TokenIn>) -> Result<(StatusCode, Json<Value>)> {
    from_the_site(&who)?;
    let (name, at) = (clip(&b.name, 100), now());
    if name.is_empty() { return Err(ApiError::new(422, "Donnez un nom à ce jeton.")); }
    if b.expires_days.is_some_and(|d| !(1..=3650).contains(&d)) { return Err(ApiError::new(422, "La durée doit être comprise entre 1 et 3650 jours.")); }
    let secret = format!("docagent_{}", random_token());
    // Seule l'empreinte est gardée. Le début sert à reconnaître le jeton dans la liste.
    let mut out = who.app.db.one(
        "INSERT INTO api_tokens (user_id, name, token_hash, prefix, created_at, expires_at) \
         SELECT ?1, ?2, ?3, ?4, ?5, ?6 WHERE (SELECT COUNT(*) FROM api_tokens WHERE user_id = ?1 AND revoked = 0) < ?7 RETURNING *",
        params![who.user.id, name, accounts::hash(&secret), &secret[..14], at, b.expires_days.map(|d| at + d as f64 * 86400.0), MAX_TOKENS], read_token)?
        .ok_or_else(|| ApiError::bad("Vous avez déjà beaucoup de jetons. Supprimez-en un d'abord."))?;
    out["token"] = secret.into();
    Ok((StatusCode::CREATED, Json(out)))
}

async fn revoke_token(who: Member, Path(id): Path<i64>) -> Result<StatusCode> {
    from_the_site(&who)?;
    match who.app.db.run("UPDATE api_tokens SET revoked = 1 WHERE id = ? AND user_id = ?", [id, who.user.id])? {
        0 => Err(ApiError::missing("Jeton introuvable.")),
        _ => Ok(StatusCode::NO_CONTENT),
    }
}

// Préférences

/// Préférences enregistrées, complétées par les valeurs de départ.
fn merged(saved: &Value) -> Value {
    let mut notify: Map<String, Value> = KINDS.iter().map(|k| (k.kind.to_string(), json!(true))).collect();
    let mut ui = json!({"followups": true, "tab_complete": true, "usage_line": true, "skill_offers": true, "toasts": true,
                        "reasoning": true, "default_mode": "Thorough"}).as_object().cloned().unwrap_or_default();
    for (section, values) in [("notify", &mut notify), ("ui", &mut ui)] {
        for (key, value) in values.iter_mut() {
            if let Some(v) = saved[section].get(key).filter(|v| v.is_boolean() == value.is_boolean()) { *value = v.clone(); }
        }
    }
    json!({"notify": notify, "ui": ui})
}

pub fn read_preferences(app: &App, user_id: i64) -> Result<Value> {
    let saved: Option<String> = app.db.one("SELECT prefs FROM preferences WHERE user_id = ?", [user_id], |r| r.get(0))?;
    Ok(merged(&saved.map_or(Value::Null, |text| parsed(&text))))
}

fn with_kinds(mut prefs: Value) -> Json<Value> {
    prefs["kinds"] = KINDS.iter().map(|k| json!({"kind": k.kind, "label": k.label, "description": k.description, "who": k.who})).collect();
    Json(prefs)
}

/// Un visiteur reçoit les valeurs de départ, sans pouvoir les changer.
async fn preferences(who: Anyone) -> Result<Json<Value>> {
    Ok(with_kinds(if who.user.is_guest() { merged(&Value::Null) } else { read_preferences(&who.app, who.user.id)? }))
}

async fn change_preferences(who: Member, Body(patch): Body<Map<String, Value>>) -> Result<Json<Value>> {
    let mut prefs = read_preferences(&who.app, who.user.id)?;
    for (section, values) in &patch {
        let values = values.as_object().ok_or_else(|| ApiError::new(422, "Préférence inconnue."))?;
        for (key, value) in values {
            // Une faute de frappe est refusée plutôt que gardée en silence.
            let known = prefs.get(section).and_then(|s| s.get(key)).ok_or_else(|| ApiError::new(422, "Préférence inconnue."))?;
            let valid = if known.is_boolean() { value.is_boolean() } else { value.as_str().is_some_and(|v| MODES.contains(&v)) };
            if !valid { return Err(ApiError::new(422, "Valeur de préférence non acceptée.")); }
            prefs[section][key] = value.clone();
        }
    }
    who.app.db.run("INSERT INTO preferences (user_id, prefs) VALUES (?1, ?2) ON CONFLICT (user_id) DO UPDATE SET prefs = ?2", params![who.user.id, prefs.to_string()])?;
    Ok(with_kinds(prefs))
}
