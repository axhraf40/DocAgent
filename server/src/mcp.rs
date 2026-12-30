//! Outils extérieurs : les serveurs MCP qu'un propriétaire connecte à son espace, la politique de chaque outil et le journal des appels.
//! Un outil reste coupé tant qu'un propriétaire n'a pas approuvé sa description. La clé d'un serveur n'est jamais rendue.
mod agent;
mod client;
mod images;
mod oauth;
mod tools;
mod vault;

use std::time::Duration;

use axum::{Json, Router, extract::{Path, Query, State}, http::StatusCode, routing::{get, patch, post}};
use rusqlite::{Row, Transaction, params};
use serde::Deserialize;
use serde_json::{Value, json};

pub use agent::{Emit, Jobs, gather};
pub use oauth::SCHEMA as ACCOUNTS;
use crate::{App, accounts::User, caller::{Member, Role}, db::{iso, now, parsed}, error::{ApiError, Result}, notifications::Notice};

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS mcp_servers (id INTEGER PRIMARY KEY AUTOINCREMENT, workspace_id INTEGER NOT NULL REFERENCES workspaces (id) ON DELETE CASCADE,
  name TEXT NOT NULL, url TEXT NOT NULL, auth_header TEXT, auth_value BLOB, enabled INTEGER NOT NULL DEFAULT 1, min_role TEXT NOT NULL DEFAULT 'editor',
  allow_local INTEGER NOT NULL DEFAULT 0, server_name TEXT, server_version TEXT, last_checked_at REAL, last_error TEXT, created_by INTEGER,
  connector_id INTEGER, created_at REAL NOT NULL, UNIQUE (workspace_id, name));
CREATE TABLE IF NOT EXISTS mcp_tools (id INTEGER PRIMARY KEY AUTOINCREMENT, server_id INTEGER NOT NULL REFERENCES mcp_servers (id) ON DELETE CASCADE,
  name TEXT NOT NULL, definition TEXT NOT NULL, hash TEXT NOT NULL, reviewed TEXT, reviewed_hash TEXT, policy TEXT NOT NULL DEFAULT 'off',
  status TEXT NOT NULL DEFAULT 'ok', flags TEXT NOT NULL DEFAULT '[]', updated_at REAL NOT NULL, UNIQUE (server_id, name));
CREATE TABLE IF NOT EXISTS mcp_calls (id INTEGER PRIMARY KEY AUTOINCREMENT, workspace_id INTEGER NOT NULL REFERENCES workspaces (id) ON DELETE CASCADE,
  server_id INTEGER REFERENCES mcp_servers (id) ON DELETE SET NULL, chat_id INTEGER, user_id INTEGER NOT NULL, server_name TEXT NOT NULL, tool_name TEXT NOT NULL,
  args TEXT NOT NULL, ask_reason TEXT, status TEXT NOT NULL, ok INTEGER, ms INTEGER, result_chars INTEGER, error TEXT, created_at REAL NOT NULL, decided_at REAL);
";

const MAX_SERVERS: i64 = 20;
/// En-têtes réservés au transport : ils ne peuvent pas porter la clé.
const RESERVED: [&str; 10] = ["host", "content-type", "content-length", "accept", "connection", "transfer-encoding", "mcp-session-id", "mcp-protocol-version", "cookie", "user-agent"];

pub fn routes() -> Router<App> {
    Router::new()
        .route("/workspaces/{ws}/mcp/servers", get(list).post(add))
        .route("/workspaces/{ws}/mcp/servers/{id}", patch(update).delete(remove))
        .route("/workspaces/{ws}/mcp/servers/{id}/refresh", post(refresh))
        .route("/workspaces/{ws}/mcp/servers/{id}/tools/{tool}", patch(set_policy))
        .route("/workspaces/{ws}/mcp/oauth/start", post(oauth::start))
        .route("/workspaces/{ws}/mcp/calls", get(calls))
        .route("/workspaces/{ws}/mcp/calls/{id}/decision", post(decide))
        .route("/workspaces/{ws}/mcp/calls/{id}/images/{n}", get(images::show))
}

/// Retour de la page de connexion d'un service : une page du navigateur, donc hors de /api.
pub fn callback_route() -> Router<App> { Router::new().route("/mcp/callback", get(oauth::callback)) }

/// Durées limites, et adresse du registre public. Modifiables par l'environnement et par les tests.
pub struct Settings { pub timeout: Duration, pub approval_wait: Duration, pub registry: String }

impl Default for Settings {
    fn default() -> Self {
        let seconds = |name: &str, default| Duration::from_secs(std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default));
        let registry = std::env::var("MCP_REGISTRY_URL").unwrap_or_else(|_| "https://registry.modelcontextprotocol.io".into());
        Settings { timeout: seconds("MCP_TIMEOUT", 30), approval_wait: seconds("MCP_APPROVAL_WAIT", 120), registry: registry.trim_end_matches('/').into() }
    }
}

pub(crate) fn refused(text: impl Into<Value>) -> ApiError { ApiError::new(422, text) }

// Lignes de la base

pub(crate) struct Server {
    id: i64, workspace_id: i64, pub(crate) name: String, url: String, auth_header: Option<String>, auth_value: Option<Vec<u8>>, enabled: bool, min_role: String,
    allow_local: bool, server_name: Option<String>, server_version: Option<String>, last_checked_at: Option<f64>, last_error: Option<String>, connector_id: Option<i64>,
}

fn read_server(r: &Row) -> rusqlite::Result<Server> {
    Ok(Server { id: r.get("id")?, workspace_id: r.get("workspace_id")?, name: r.get("name")?, url: r.get("url")?, auth_header: r.get("auth_header")?, auth_value: r.get("auth_value")?,
                enabled: r.get("enabled")?, min_role: r.get("min_role")?, allow_local: r.get("allow_local")?, server_name: r.get("server_name")?, server_version: r.get("server_version")?,
                last_checked_at: r.get("last_checked_at")?, last_error: r.get("last_error")?, connector_id: r.get("connector_id")? })
}

struct Tool { id: i64, name: String, definition: Value, hash: String, reviewed: Option<String>, reviewed_hash: Option<String>, policy: String, status: String, flags: Value, updated_at: f64 }

fn read_tool(r: &Row) -> rusqlite::Result<Tool> {
    Ok(Tool { id: r.get("id")?, name: r.get("name")?, definition: parsed(&r.get::<_, String>("definition")?), hash: r.get("hash")?, reviewed: r.get("reviewed")?, reviewed_hash: r.get("reviewed_hash")?,
              policy: r.get("policy")?, status: r.get("status")?, flags: parsed(&r.get::<_, String>("flags")?), updated_at: r.get("updated_at")? })
}

fn server(app: &App, ws: i64, id: i64) -> Result<Server> {
    app.db.one("SELECT * FROM mcp_servers WHERE id = ? AND workspace_id = ?", [id, ws], read_server)?.ok_or_else(|| ApiError::missing("Serveur introuvable."))
}

fn tools_of(app: &App, server: i64) -> Result<Vec<Tool>> { app.db.all("SELECT * FROM mcp_tools WHERE server_id = ? ORDER BY name", [server], read_tool) }

impl Tool {
    /// Pourquoi l'outil ne peut pas servir maintenant, ou None.
    fn why_not(&self, server: &Server) -> Option<&'static str> {
        if !server.enabled { return Some("server_off"); }
        if self.policy == "off" { return Some("off"); }
        if self.status == "gone" { return Some("gone"); }
        if self.status != "ok" || self.reviewed_hash.as_deref() != Some(&self.hash) { return Some("changed"); }
        None
    }

    fn json(&self, server: &Server) -> Value {
        let (d, name, why) = (&self.definition, tools::model_name(&server.name, &self.name), self.why_not(server));
        let hints: serde_json::Map<String, Value> = ["readOnlyHint", "destructiveHint", "idempotentHint", "openWorldHint"].into_iter()
            .filter_map(|k| Some((k.to_string(), d["annotations"].get(k).filter(|v| v.is_boolean())?.clone()))).collect();
        json!({"id": self.id, "name": self.name, "nameable": name.is_some(), "model_name": name, "title": d["title"], "description": d["description"], "input_schema": d["input_schema"],
               "hints": hints, "policy": self.policy, "status": self.status, "reviewed": self.reviewed_hash.is_some(), "flags": self.flags, "usable": why.is_none(), "why_not": why,
               "updated_at": iso(self.updated_at)})
    }
}

impl Server {
    /// L'adresse et l'en-tête ne sont montrés qu'aux propriétaires. La clé n'est jamais rendue.
    fn json(&self, app: &App, owner: bool) -> Result<Value> {
        let tools: Vec<Value> = tools_of(app, self.id)?.iter().map(|t| t.json(self)).collect();
        let mut out = json!({"id": self.id, "name": self.name, "enabled": self.enabled, "min_role": self.min_role, "server_name": self.server_name, "server_version": self.server_version,
                             "last_checked_at": self.last_checked_at.map(iso), "last_error": self.last_error, "tools": tools, "catalog_item_id": self.connector_id});
        if owner {
            out["url"] = json!(self.url);
            out["auth_header"] = json!(self.auth_header);
            out["has_auth"] = json!(self.auth_value.is_some());
            out["allow_local"] = json!(self.allow_local);
            out["account"] = oauth::shown(app, self.id)?;
        }
        Ok(out)
    }

    /// En-tête et clé saisis par un propriétaire.
    fn key(&self, app: &App) -> Result<Option<(String, String)>> {
        Ok(match (&self.auth_header, &self.auth_value) {
            (Some(name), Some(sealed)) => Some((name.clone(), vault::open(app, sealed)?.ok_or_else(|| refused("La clé enregistrée ne peut plus être lue. Un propriétaire doit la saisir de nouveau."))?)),
            _ => None,
        })
    }

    /// Adresse et autorisation d'une demande : la clé saisie, sinon le jeton du compte connecté, renouvelé au besoin.
    async fn target(&self, app: &App) -> Result<client::Target> {
        let auth = match self.key(app)? { Some(key) => Some(key), None => oauth::token(app, self).await? };
        Ok(client::Target { url: self.url.clone(), auth, allow_local: self.allow_local })
    }
}

// Lecture de la liste des outils

/// Ce qu'un serveur dit de lui et de ses outils.
pub(crate) struct Seen { pub name: Option<String>, pub version: Option<String>, pub tools: Vec<Value> }

async fn look(app: &App, target: &client::Target) -> Result<Seen, String> {
    let mut session = client::connect(target, app.shared::<Settings>().timeout).await?;
    let found = session.tools().await;
    let seen = Seen { name: session.name.clone(), version: session.server_version.clone(), tools: found?.iter().filter_map(tools::definition).collect() };
    session.close().await;
    Ok(seen)
}

/// Relit un serveur enregistré. Si le jeton du compte est refusé avant sa fin prévue, il est renouvelé une fois.
async fn look_again(app: &App, s: &Server) -> Result<Seen, String> {
    let mut target = s.target(app).await.map_err(|e| e.message())?;
    let seen = look(app, &target).await;
    let Some(used) = target.auth.clone().filter(|_| s.auth_value.is_none() && matches!(&seen, Err(e) if e == client::DENIED)) else { return seen };
    let fresh = oauth::renew(app, s.id, used).await.map_err(|e| e.message())?;
    target.auth = Some(fresh.clone());
    let seen = look(app, &target).await;
    if !matches!(&seen, Err(e) if e == client::DENIED) { return seen; }
    oauth::denied(app, s.id, &fresh).map_err(|e| e.message())?;
    Err(oauth::RECONNECT.into())
}

/// Adresse demandée par une personne. Seul l'administrateur peut en autoriser une locale.
async fn address(admin: bool, url: &str, allow_local: bool) -> Result<client::Address> {
    if allow_local && !admin { return Err(ApiError::forbidden("Seul l'administrateur peut autoriser une adresse locale.")); }
    client::check(url, allow_local).await.map_err(|e| match e {
        client::Refusal::Local if admin => refused("Cette adresse est sur cet ordinateur ou sur le réseau local. Cochez « Autoriser cette adresse locale » pour l'utiliser."),
        e => refused(e.message()),
    })
}

/// Connexion demandée par une personne : l'adresse et la clé sont contrôlées avant tout envoi.
pub(crate) async fn probe(app: &App, admin: bool, url: &str, auth: Option<(String, String)>, allow_local: bool) -> Result<(String, Seen)> {
    let url = address(admin, url, allow_local).await?.url.to_string();
    let seen = look(app, &client::Target { url: url.clone(), auth, allow_local }).await.map_err(|e| refused(format!("Connexion impossible. {e}")))?;
    Ok((url, seen))
}

pub(crate) fn describe(d: &Value) -> Value {
    let short = |key: &str, max| crate::text::clip(d[key].as_str().unwrap_or(""), max);
    json!({"name": d["name"], "title": Some(short("title", 200)).filter(|t| !t.is_empty()), "description": short("description", 500), "flags": tools::flags(d)})
}

#[derive(Default)]
struct Sync { new: Vec<String>, changed: Vec<String>, gone: Vec<String> }

/// Met la liste enregistrée à jour. Un outil approuvé dont la description a changé attend une nouvelle approbation.
fn apply(t: &Transaction, server: i64, seen: &Seen) -> Result<Sync> {
    let (at, mut sync) = (now(), Sync::default());
    let mut known: std::collections::HashMap<String, Tool> = t.prepare("SELECT * FROM mcp_tools WHERE server_id = ?")?.query_map([server], read_tool)?
        .map(|r| r.map(|tool| (tool.name.clone(), tool))).collect::<rusqlite::Result<_>>()?;
    let mut names = std::collections::HashSet::new();
    for d in &seen.tools {
        let name = d["name"].as_str().unwrap_or("").to_string();
        if !names.insert(name.clone()) { continue; }
        let (hash, flags) = (tools::fingerprint(d), json!(tools::flags(d)).to_string());
        let Some(old) = known.remove(&name) else {
            t.execute("INSERT INTO mcp_tools (server_id, name, definition, hash, flags, updated_at) VALUES (?, ?, ?, ?, ?, ?)", params![server, name, d.to_string(), hash, flags, at])?;
            sync.new.push(name);
            continue;
        };
        let changed = old.reviewed_hash.as_ref().is_some_and(|h| *h != hash);
        t.execute("UPDATE mcp_tools SET definition = ?1, hash = ?2, flags = ?3, status = ?4, updated_at = CASE WHEN hash = ?2 THEN updated_at ELSE ?5 END WHERE id = ?6",
                  params![d.to_string(), hash, flags, if changed { "changed" } else { "ok" }, at, old.id])?;
        if changed && old.status != "changed" { sync.changed.push(name); }
    }
    for (name, tool) in known {
        if tool.status == "gone" { continue; }
        t.execute("UPDATE mcp_tools SET status = 'gone', updated_at = ? WHERE id = ?", params![at, tool.id])?;
        sync.gone.push(name);
    }
    t.execute("UPDATE mcp_servers SET server_name = ?, server_version = ?, last_checked_at = ?, last_error = NULL WHERE id = ?", params![seen.name, seen.version, at, server])?;
    Ok(sync)
}

/// Relit les outils d'un serveur déjà enregistré. L'échec est gardé pour être montré.
async fn resync(app: &App, s: &Server) -> Result<Sync> {
    let seen = match look_again(app, s).await {
        Ok(seen) => seen,
        Err(e) => {
            app.db.run("UPDATE mcp_servers SET last_checked_at = ?, last_error = ? WHERE id = ?", params![now(), e, s.id])?;
            return Err(refused(e));
        }
    };
    let on: Vec<String> = app.db.all("SELECT name FROM mcp_tools WHERE server_id = ? AND policy <> 'off'", [s.id], |r| r.get(0))?;
    let sync = app.db.transaction(|t| apply(t, s.id, &seen))?;
    let waiting: Vec<&str> = sync.changed.iter().chain(&sync.gone).filter(|n| on.contains(n)).map(String::as_str).collect();
    if !waiting.is_empty() {
        let mut owners: Vec<i64> = app.db.all("SELECT user_id FROM members WHERE workspace_id = ? AND role = 'owner'", [s.workspace_id], |r| r.get(0))?;
        if owners.is_empty() { owners.extend(app.accounts.administrator()?); }
        app.notify(&owners, Notice { kind: "mcp.changed", title: format!("{} : des outils sont à vérifier", s.name), body: format!("Coupés en attendant : {}.", crate::text::clip(&waiting.join(", "), 300)),
                                     workspace_id: Some(s.workspace_id), link: format!("/w/{}/tools", s.workspace_id), data: json!({"server_id": s.id, "changed": sync.changed, "gone": sync.gone}), key: format!("mcp:{}", s.id) })?;
    }
    Ok(sync)
}

// Adresses

#[derive(Deserialize)]
struct ServerIn { name: String, url: String, auth_header: Option<String>, auth_value: Option<String>, min_role: Option<String>, #[serde(default)] allow_local: bool }

#[derive(Deserialize)]
struct ServerPatch { name: Option<String>, url: Option<String>, auth_header: Option<String>, auth_value: Option<String>, enabled: Option<bool>, min_role: Option<String>, allow_local: Option<bool> }

pub(crate) fn clean_name(name: &str) -> Result<String> {
    let name = name.trim().to_lowercase();
    let good = (2..=24).contains(&name.len()) && name.starts_with(|c: char| c.is_ascii_lowercase()) && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if good { Ok(name) } else { Err(refused("Le nom doit compter 2 à 24 lettres minuscules sans accent, chiffres ou _, et commencer par une lettre.")) }
}

pub(crate) fn clean_header(name: Option<&str>) -> Result<Option<String>> {
    let name = name.unwrap_or("").trim();
    if name.is_empty() { return Ok(None); }
    let good = name.len() <= 100 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') && !RESERVED.contains(&name.to_lowercase().as_str());
    if good { Ok(Some(name.into())) } else { Err(refused("Cet en-tête ne peut pas porter la clé.")) }
}

pub(crate) fn clean_auth(header: Option<&str>, value: Option<&str>) -> Result<Option<(String, String)>> {
    let (header, value) = (clean_header(header)?, value.unwrap_or("").trim());
    if value.len() > 4000 { return Err(refused("Cette clé est trop longue.")); }
    Ok((!value.is_empty()).then(|| (header.unwrap_or_else(|| "Authorization".into()), value.into())))
}

fn clean_role(role: &str) -> Result<&str> { if matches!(role, "viewer" | "editor") { Ok(role) } else { Err(refused("Ce rôle n'est pas prévu.")) } }

fn name_taken(name: &str) -> ApiError { ApiError::new(409, format!("Un serveur nommé {name} existe déjà dans cet espace.")) }

async fn list(who: Member, Path(ws): Path<i64>) -> Result<Json<Value>> {
    let role = who.require(ws, Role::Viewer)?;
    let owner = role == Role::Owner;
    let servers = who.app.db.all("SELECT * FROM mcp_servers WHERE workspace_id = ? ORDER BY name", [ws], read_server)?;
    let servers = servers.iter().map(|s| s.json(&who.app, owner)).collect::<Result<Vec<_>>>()?;
    Ok(Json(json!({"enabled": true, "can_manage": owner, "role": role.name(), "servers": servers})))
}

/// Un nouveau serveur, saisi par un propriétaire ou installé depuis le catalogue.
pub(crate) struct NewServer<'a> { pub name: &'a str, pub url: &'a str, pub auth: Option<(String, String)>, pub min_role: &'a str, pub allow_local: bool, pub connector_id: Option<i64> }

/// Nom et rôle d'un nouveau serveur, s'il reste de la place et si le nom est libre.
fn check_new(app: &App, ws: i64, name: &str, min_role: &str) -> Result<(String, String)> {
    let (name, min_role) = (clean_name(name)?, clean_role(min_role)?);
    let count: i64 = app.db.one("SELECT COUNT(*) FROM mcp_servers WHERE workspace_id = ?", [ws], |r| r.get(0))?.unwrap_or(0);
    if count >= MAX_SERVERS { return Err(refused(format!("Un espace peut avoir {MAX_SERVERS} serveurs au plus."))); }
    if app.db.one("SELECT 1 FROM mcp_servers WHERE workspace_id = ? AND name = ?", params![ws, name], |_| Ok(()))?.is_some() { return Err(name_taken(&name)); }
    Ok((name, min_role.into()))
}

pub(crate) async fn create(who: &Member, ws: i64, new: NewServer<'_>) -> Result<Value> { create_with(who, ws, new, None).await }

/// Se connecte d'abord : un serveur qui ne répond pas n'est pas enregistré. Tous ses outils commencent coupés.
/// Avec un compte, `new.auth` sert à cette première connexion et le jeton est gardé avec le compte.
async fn create_with(who: &Member, ws: i64, new: NewServer<'_>, account: Option<&oauth::Account>) -> Result<Value> {
    who.require(ws, Role::Owner)?;
    let app = &who.app;
    let (name, min_role) = check_new(app, ws, new.name, new.min_role)?;
    // Une adresse locale d'un connecteur a déjà été autorisée par l'administrateur.
    let (url, seen) = probe(app, who.admin || new.connector_id.is_some(), new.url, new.auth.clone(), new.allow_local).await?;
    let (header, sealed) = match &new.auth { Some((header, value)) if account.is_none() => (Some(header), Some(vault::seal(app, value)?)), _ => (None, None) };
    let id = app.db.transaction(|t| {
        let added = t.execute("INSERT OR IGNORE INTO mcp_servers (workspace_id, name, url, auth_header, auth_value, min_role, allow_local, created_by, connector_id, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                              params![ws, name, url, header, sealed, min_role, new.allow_local, who.user.id, new.connector_id, now()])?;
        if added == 0 { return Err(name_taken(&name)); }
        let id = t.last_insert_rowid();
        apply(t, id, &seen)?;
        if let Some(account) = account { oauth::save(app, t, id, who.user.id, account)?; }
        Ok(id)
    })?;
    server(app, ws, id)?.json(app, true)
}

async fn add(who: Member, Path(ws): Path<i64>, Json(body): Json<ServerIn>) -> Result<(StatusCode, Json<Value>)> {
    who.require(ws, Role::Owner)?;
    let auth = clean_auth(body.auth_header.as_deref(), body.auth_value.as_deref())?;
    let keyless = auth.is_none();
    let new = NewServer { name: &body.name, url: &body.url, auth, min_role: body.min_role.as_deref().unwrap_or("editor"), allow_local: body.allow_local, connector_id: None };
    let made = create(&who, ws, new).await.map_err(|e| if keyless && e.message().ends_with(client::DENIED) {
        refused(json!({"code": "login_required", "message": "Ce serveur demande une connexion. Connectez-vous avec votre compte, ou saisissez une clé."}))
    } else { e })?;
    Ok((StatusCode::CREATED, Json(made)))
}

async fn update(who: Member, Path((ws, id)): Path<(i64, i64)>, Json(body): Json<ServerPatch>) -> Result<Json<Value>> {
    who.require(ws, Role::Owner)?;
    let (app, mut s) = (&who.app, server(&who.app, ws, id)?);
    let new_value = body.auth_value.as_deref().map(str::trim);
    if let Some(name) = &body.name { s.name = clean_name(name)?; }
    if let Some(role) = &body.min_role { s.min_role = clean_role(role)?.into(); }
    if let Some(enabled) = body.enabled { s.enabled = enabled; }
    if let Some(header) = clean_header(body.auth_header.as_deref())? { s.auth_header = Some(header); }
    match new_value {
        Some("") => (s.auth_header, s.auth_value) = (None, None),
        Some(_) => {
            let (header, value) = clean_auth(s.auth_header.as_deref(), new_value)?.expect("clé non vide");
            (s.auth_header, s.auth_value) = (Some(header), Some(vault::seal(app, &value)?));
        }
        None if s.auth_value.is_none() => s.auth_header = None,
        None => {}
    }
    // Une clé saisie remplace le compte connecté.
    let (mut seen, mut forget) = (None, new_value.is_some_and(|v| !v.is_empty()));
    if let Some(url) = body.url.as_deref().filter(|u| u.trim() != s.url) {
        let same_site = matches!((url::Url::parse(url.trim()), url::Url::parse(&s.url)), (Ok(a), Ok(b)) if a.origin() == b.origin());
        // La clé a été confiée à un site : elle ne part pas vers un autre sans être saisie de nouveau.
        if !same_site && s.auth_value.is_some() && new_value.is_none() { return Err(refused("Saisissez de nouveau la clé : elle n'est pas envoyée à une nouvelle adresse sans votre accord.")); }
        if !same_site || body.allow_local.is_some() { s.allow_local = body.allow_local.unwrap_or(false); }
        // Les jetons du compte non plus : ils sont supprimés.
        forget |= !same_site;
        let auth = if forget { s.key(app)? } else { s.target(app).await?.auth };
        // Sur le même site, l'autorisation donnée par l'administrateur reste valable.
        let (url, found) = probe(app, who.admin || (same_site && body.allow_local.is_none()), url, auth, s.allow_local).await?;
        if url != s.url { (s.url, seen) = (url, Some(found)); }
    }
    app.db.transaction(|t| {
        let done = t.execute("UPDATE OR IGNORE mcp_servers SET name = ?, url = ?, auth_header = ?, auth_value = ?, enabled = ?, min_role = ?, allow_local = ? WHERE id = ?",
                             params![s.name, s.url, s.auth_header, s.auth_value, s.enabled, s.min_role, s.allow_local, id])?;
        if done == 0 { return Err(name_taken(&s.name)); }
        if forget { oauth::forget(t, id)?; }
        if let Some(seen) = &seen {
            // Une autre adresse est un autre serveur : plus rien n'est approuvé.
            t.execute("UPDATE mcp_tools SET policy = 'off', reviewed = NULL, reviewed_hash = NULL, status = 'ok' WHERE server_id = ?", [id])?;
            apply(t, id, seen)?;
        }
        Ok(())
    })?;
    Ok(Json(server(app, ws, id)?.json(app, true)?))
}

async fn refresh(who: Member, Path((ws, id)): Path<(i64, i64)>) -> Result<Json<Value>> {
    who.require(ws, Role::Owner)?;
    let sync = resync(&who.app, &server(&who.app, ws, id)?).await?;
    let mut out = server(&who.app, ws, id)?.json(&who.app, true)?;
    out["sync"] = json!({"new": sync.new, "changed": sync.changed, "gone": sync.gone});
    Ok(Json(out))
}

async fn remove(who: Member, Path((ws, id)): Path<(i64, i64)>) -> Result<StatusCode> {
    who.require(ws, Role::Owner)?;
    server(&who.app, ws, id)?;
    who.app.db.run("DELETE FROM mcp_servers WHERE id = ?", [id])?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct PolicyIn { policy: String }

async fn set_policy(who: Member, Path((ws, id, tool)): Path<(i64, i64, i64)>, Json(body): Json<PolicyIn>) -> Result<Json<Value>> {
    who.require(ws, Role::Owner)?;
    if !matches!(body.policy.as_str(), "off" | "ask" | "auto") { return Err(refused("Ce réglage n'est pas prévu.")); }
    let (app, s) = (&who.app, server(&who.app, ws, id)?);
    let read = || app.db.one("SELECT * FROM mcp_tools WHERE id = ? AND server_id = ?", [tool, id], read_tool)?.ok_or_else(|| ApiError::missing("Outil introuvable."));
    let t = read()?;
    if body.policy == "off" {
        app.db.run("UPDATE mcp_tools SET policy = 'off', updated_at = ? WHERE id = ?", params![now(), tool])?;
    } else {
        if t.status == "gone" { return Err(refused("Le serveur ne propose plus cet outil.")); }
        if tools::for_model(&s.name, &t.definition).is_none() { return Err(refused("Cet outil ne peut pas être proposé à l'assistant : son nom ou ses paramètres ne sont pas pris en charge.")); }
        if body.policy == "auto" && t.flags != json!([]) { return Err(refused("La description de cet outil semble donner des ordres à l'assistant : il ne peut servir qu'avec votre accord à chaque appel.")); }
        // Approuve la description lue ici, et elle seule : si elle vient de changer, l'outil reste à vérifier.
        app.db.run("UPDATE mcp_tools SET policy = ?1, reviewed = ?2, reviewed_hash = ?3, status = CASE WHEN hash = ?3 THEN 'ok' ELSE 'changed' END, updated_at = ?4 WHERE id = ?5",
                   params![body.policy, t.definition.to_string(), t.hash, now(), tool])?;
    }
    Ok(Json(read()?.json(&s)))
}

#[derive(Deserialize)]
struct Limit { limit: Option<i64> }

async fn calls(who: Member, Path(ws): Path<i64>, Query(q): Query<Limit>) -> Result<Json<Value>> {
    who.require(ws, Role::Owner)?;
    let rows = who.app.db.all("SELECT * FROM mcp_calls WHERE workspace_id = ? ORDER BY id DESC LIMIT ?", [ws, q.limit.unwrap_or(50).clamp(1, 200)], |r| {
        Ok(json!({"id": r.get::<_, i64>("id")?, "server": r.get::<_, String>("server_name")?, "tool": r.get::<_, String>("tool_name")?, "args": parsed(&r.get::<_, String>("args")?),
                  "status": r.get::<_, String>("status")?, "ask_reason": r.get::<_, Option<String>>("ask_reason")?, "ok": r.get::<_, Option<bool>>("ok")?, "ms": r.get::<_, Option<i64>>("ms")?,
                  "result_chars": r.get::<_, Option<i64>>("result_chars")?, "error": r.get::<_, Option<String>>("error")?, "user_id": r.get::<_, i64>("user_id")?,
                  "chat_id": r.get::<_, Option<i64>>("chat_id")?, "created_at": iso(r.get("created_at")?)}))
    })?;
    Ok(Json(rows.into()))
}

#[derive(Deserialize)]
struct DecisionIn { approve: bool }

/// Seule la personne qui a posé la question peut autoriser l'appel.
async fn decide(State(app): State<App>, who: Member, Path((ws, id)): Path<(i64, i64)>, Json(body): Json<DecisionIn>) -> Result<Json<Value>> {
    who.require(ws, Role::Viewer)?;
    let status: Option<String> = app.db.one("SELECT status FROM mcp_calls WHERE id = ? AND workspace_id = ? AND user_id = ?", [id, ws, who.user.id], |r| r.get(0))?;
    let status = status.ok_or_else(|| ApiError::missing("Demande introuvable."))?;
    if status != "pending" || !agent::answer(&app, id, body.approve) { return Err(ApiError::new(409, "Cette demande est déjà terminée.")); }
    Ok(Json(json!({"id": id, "status": if body.approve { "approved" } else { "denied" }})))
}

/// Rôle suffisant pour utiliser les outils d'un serveur.
fn allowed(app: &App, user: &User, s: &Server) -> Result<bool> {
    let needed = Role::parse(&s.min_role).unwrap_or(Role::Editor);
    Ok(!user.is_guest() && app.role(user, s.workspace_id)?.is_some_and(|mine| mine >= needed))
}
