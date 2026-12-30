//! Catalogue de connecteurs : des serveurs MCP vérifiés par l'administrateur, que chaque propriétaire installe avec sa propre clé.
//! Il est vide au départ. Le registre public n'est lu que lorsque l'administrateur ouvre la recherche.
use std::{cmp::Reverse, collections::HashMap, sync::Mutex, time::{Duration, Instant}};

use axum::{Json, Router, extract::{Path, Query}, http::StatusCode, routing::{get, post}};
use futures::StreamExt;
use rusqlite::{Row, params};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{App, caller::{Admin, Member, Role}, db::{iso, now, parsed}, error::{ApiError, Result}, mcp::{self, NewServer, Settings, refused}, text::clip};

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS connectors (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE, version INTEGER NOT NULL DEFAULT 1,
  content TEXT NOT NULL, hash TEXT NOT NULL, checked_at REAL NOT NULL, created_by INTEGER, updated_at REAL NOT NULL, taken_down_at REAL, takedown_reason TEXT);
";

pub fn routes() -> Router<App> {
    Router::new()
        .route("/catalog/connectors", get(list).post(add))
        .route("/catalog/connectors/probe", post(probe))
        .route("/catalog/connectors/{id}", get(one))
        .route("/catalog/connectors/{id}/takedown", post(takedown))
        .route("/catalog/connectors/{id}/restore", post(restore))
        .route("/catalog/registry", get(registry))
        .route("/workspaces/{ws}/catalog/connectors/{id}/install", post(install))
}

struct Connector { id: i64, name: String, version: i64, content: Value, hash: String, checked_at: f64, updated_at: f64, down: bool, reason: Option<String>, installs: i64 }

const SELECT: &str = "SELECT c.*, (SELECT COUNT(DISTINCT workspace_id) FROM mcp_servers WHERE connector_id = c.id) installs FROM connectors c";

fn read(r: &Row) -> rusqlite::Result<Connector> {
    Ok(Connector { id: r.get("id")?, name: r.get("name")?, version: r.get("version")?, content: parsed(&r.get::<_, String>("content")?), hash: r.get("hash")?, checked_at: r.get("checked_at")?,
                   updated_at: r.get("updated_at")?, down: r.get::<_, Option<f64>>("taken_down_at")?.is_some(), reason: r.get("takedown_reason")?, installs: r.get("installs")? })
}

impl Connector {
    fn json(&self) -> Value {
        let mut out = self.content.clone();
        let host = out["url"].as_str().and_then(|u| url::Url::parse(u).ok()).and_then(|u| u.host_str().map(String::from));
        for (key, value) in [("id", json!(self.id)), ("name", json!(self.name)), ("version", json!(self.version)), ("version_id", json!(self.version)), ("host", json!(host)), ("checked_at", json!(iso(self.checked_at))),
                             ("taken_down", json!(self.down)), ("takedown_reason", json!(self.reason)), ("updated_at", json!(iso(self.updated_at))), ("installs", json!(self.installs))] { out[key] = value; }
        out
    }
}

/// Un connecteur retiré n'existe plus que pour l'administrateur.
fn find(app: &App, id: i64, admin: bool) -> Result<Connector> {
    app.db.one(&format!("{SELECT} WHERE c.id = ?"), [id], read)?.filter(|c| admin || !c.down).ok_or_else(|| ApiError::missing("Connecteur introuvable."))
}

fn fingerprint(content: &Value) -> String { hex::encode(Sha256::digest(content.to_string().as_bytes())) }

#[derive(Deserialize)]
struct Workspace { workspace_id: Option<i64> }

async fn list(who: Member, Query(q): Query<Workspace>) -> Result<Json<Value>> {
    let mut installed: HashMap<i64, Value> = HashMap::new();
    if let Some(ws) = q.workspace_id {
        who.require(ws, Role::Viewer)?;
        let rows = who.app.db.all("SELECT connector_id, id, name, enabled FROM mcp_servers WHERE workspace_id = ? AND connector_id IS NOT NULL ORDER BY id DESC", [ws],
            |r| Ok((r.get::<_, i64>(0)?, json!({"server_id": r.get::<_, i64>(1)?, "server_name": r.get::<_, String>(2)?, "enabled": r.get::<_, bool>(3)?}))))?;
        installed.extend(rows);
    }
    let rows = who.app.db.all(&format!("{SELECT} WHERE ? OR c.taken_down_at IS NULL ORDER BY c.name LIMIT 500"), [who.admin], read)?;
    let connectors: Vec<Value> = rows.iter().map(|c| {
        let mut out = c.json();
        if q.workspace_id.is_some() { out["installed"] = installed.get(&c.id).cloned().unwrap_or(Value::Null); }
        out
    }).collect();
    Ok(Json(json!({"connectors": connectors, "is_admin": who.admin, "registry": !who.app.shared::<Settings>().registry.is_empty()})))
}

async fn one(who: Member, Path(id): Path<i64>) -> Result<Json<Value>> { Ok(Json(find(&who.app, id, who.admin)?.json())) }

#[derive(Deserialize)]
struct ProbeIn { url: String, auth_header: Option<String>, auth_value: Option<String>, #[serde(default)] allow_local: bool }

/// Se connecte et rend les outils trouvés, sans rien enregistrer. La clé d'essai ne sert qu'ici.
async fn look(who: &Admin, body: &ProbeIn) -> Result<Value> {
    let auth = mcp::clean_auth(body.auth_header.as_deref(), body.auth_value.as_deref())?;
    let (url, seen) = mcp::probe(&who.app, who.admin, &body.url, auth, body.allow_local).await?;
    let mut tools: Vec<Value> = seen.tools.iter().map(mcp::describe).collect();
    tools.sort_by_key(|t| t["name"].as_str().unwrap_or("").to_string());
    Ok(json!({"url": url, "server_name": seen.name, "server_version": seen.version, "tools": tools}))
}

async fn probe(who: Admin, Json(body): Json<ProbeIn>) -> Result<Json<Value>> { Ok(Json(look(&who, &body).await?)) }

#[derive(Deserialize)]
struct ConnectorIn {
    #[serde(flatten)] server: ProbeIn,
    name: String,
    title: Option<String>, description: Option<String>,
    #[serde(default)] auth_required: bool,
    auth_description: Option<String>, note: Option<String>, registry_name: Option<String>, registry_version: Option<String>,
}

async fn add(who: Admin, Json(mut body): Json<ConnectorIn>) -> Result<(StatusCode, Json<Value>)> {
    let name = mcp::clean_name(&body.name)?;
    let header = mcp::clean_header(body.server.auth_header.as_deref())?.or_else(|| body.auth_required.then(|| "Authorization".to_string()));
    body.server.auth_header = header.clone();
    // Le serveur est relu ici : ce qui est enregistré est ce qui vient d'être vu.
    let seen = look(&who, &body.server).await?;
    let short = |text: &Option<String>, max| Some(clip(text.as_deref().unwrap_or(""), max)).filter(|t| !t.is_empty());
    let registry = short(&body.registry_name, 200);
    let content = json!({"title": short(&body.title, 200).unwrap_or_else(|| name.clone()), "description": short(&body.description, 1000).unwrap_or_default(), "url": seen["url"],
        "auth_header": header, "auth_required": body.auth_required, "auth_description": short(&body.auth_description, 300), "note": short(&body.note, 2000),
        "source": if registry.is_some() { "registry" } else { "manual" }, "registry_name": registry, "registry_version": short(&body.registry_version, 100),
        "server_name": seen["server_name"], "tools": seen["tools"], "allow_local": body.server.allow_local});
    let (hash, at) = (fingerprint(&content), now());
    // Même nom : nouvelle version, sauf si rien n'a changé.
    let id: Option<i64> = who.app.db.one("INSERT INTO connectors (name, content, hash, checked_at, created_by, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?4) \
        ON CONFLICT (name) DO UPDATE SET version = version + 1, content = ?2, hash = ?3, checked_at = ?4, updated_at = ?4 WHERE hash <> ?3 RETURNING id",
        params![name, content.to_string(), hash, at, who.user.id], |r| r.get(0))?;
    let id = id.ok_or_else(|| ApiError::new(409, format!("Le connecteur {name} est déjà au catalogue avec ce contenu.")))?;
    Ok((StatusCode::CREATED, Json(find(&who.app, id, true)?.json())))
}

#[derive(Deserialize)]
struct ReasonIn { reason: String }

async fn takedown(who: Admin, Path(id): Path<i64>, Json(body): Json<ReasonIn>) -> Result<Json<Value>> {
    find(&who.app, id, true)?;
    let reason = clip(&body.reason, 1000);
    if reason.is_empty() { return Err(refused("Indiquez pourquoi vous retirez ce connecteur.")); }
    who.app.db.run("UPDATE connectors SET taken_down_at = ?1, takedown_reason = ?2, updated_at = ?1 WHERE id = ?3", params![now(), reason, id])?;
    Ok(Json(json!({"id": id, "taken_down": true, "takedown_reason": reason})))
}

async fn restore(who: Admin, Path(id): Path<i64>) -> Result<Json<Value>> {
    find(&who.app, id, true)?;
    who.app.db.run("UPDATE connectors SET taken_down_at = NULL, takedown_reason = NULL, updated_at = ? WHERE id = ?", params![now(), id])?;
    Ok(Json(json!({"id": id, "taken_down": false})))
}

#[derive(Deserialize)]
struct InstallIn { name: Option<String>, auth_value: Option<String>, min_role: Option<String> }

async fn install(who: Member, Path((ws, id)): Path<(i64, i64)>, Json(body): Json<InstallIn>) -> Result<(StatusCode, Json<Value>)> {
    who.require(ws, Role::Owner)?;
    let c = find(&who.app, id, false)?;
    let text = |key: &str| c.content[key].as_str();
    if fingerprint(&c.content) != c.hash { return Err(ApiError::new(409, "Ce connecteur a été modifié hors du site. L'administrateur doit l'ajouter de nouveau.")); }
    let auth = mcp::clean_auth(text("auth_header"), body.auth_value.as_deref())?;
    if c.content["auth_required"] == true && auth.is_none() { return Err(refused("Ce connecteur demande une clé.")); }
    let new = NewServer { name: body.name.as_deref().unwrap_or(&c.name), url: text("url").unwrap_or(""), auth, min_role: body.min_role.as_deref().unwrap_or("editor"),
                          allow_local: c.content["allow_local"] == true, connector_id: Some(id) };
    let mut out = mcp::create(&who, ws, new).await?;
    let names = |tools: &Value| tools.as_array().into_iter().flatten().filter_map(|t| t["name"].as_str().map(String::from)).collect::<std::collections::BTreeSet<_>>();
    let (before, after) = (names(&c.content["tools"]), names(&out["tools"]));
    out["catalog"] = json!({"item_id": id, "version": c.version, "tools_added_since_check": after.difference(&before).collect::<Vec<_>>(), "tools_gone_since_check": before.difference(&after).collect::<Vec<_>>()});
    Ok((StatusCode::CREATED, Json(out)))
}

// Registre public (registry.modelcontextprotocol.io). Personne n'en vérifie le contenu : il est montré à l'administrateur seulement, jamais au modèle.

const OFFICIAL: &str = "io.modelcontextprotocol.registry/official";
const MAX_BYTES: usize = 2 * 1024 * 1024;
const PAGES: usize = 3;
const KEEP: Duration = Duration::from_secs(600);

#[derive(Default)]
struct Cache(Mutex<HashMap<String, (Instant, Value)>>);

#[derive(Deserialize)]
struct Search { #[serde(default)] q: String }

async fn page(http: &reqwest::Client, base: &str, query: &[(&str, &str)]) -> Result<Value, String> {
    let r = http.get(format!("{base}/v0/servers")).query(query).send().await
        .map_err(|e| if e.is_timeout() { "il n'a pas répondu à temps" } else { "vérifiez votre connexion internet" })?;
    if r.status() != 200 { return Err(format!("il a répondu par une erreur {}", r.status().as_u16())); }
    let (mut body, mut data) = (r.bytes_stream(), Vec::new());
    while let Some(part) = body.next().await {
        data.extend_from_slice(&part.map_err(|_| "sa réponse a été interrompue")?);
        if data.len() > MAX_BYTES { return Err("sa réponse est trop longue".into()); }
    }
    serde_json::from_slice::<Value>(&data).ok().filter(|v| v["servers"].is_array()).ok_or_else(|| "sa réponse est illisible".into())
}

/// « 1.10.0 » après « 1.9.0 ».
fn version_key(version: &str) -> Vec<(bool, u64, &str)> {
    version.split(['.', '-', '+']).map(|p| match p.parse() { Ok(n) => (true, n, ""), Err(_) => (false, 0, p) }).collect()
}

/// Un serveur du registre auquel le site sait se connecter : actif, en https, par Streamable HTTP, à une adresse fixe.
fn entry(raw: &Value) -> Option<Value> {
    let (s, meta) = (&raw["server"], &raw["_meta"][OFFICIAL]);
    if meta["status"] != "active" { return None; }
    let text = |v: &Value, max| clip(&v.as_str().unwrap_or("").replace(|c: char| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'), " "), max);
    let link = |v: &Value| v.as_str().filter(|u| u.starts_with("https://")).map(String::from);
    let remotes: Vec<&Value> = s["remotes"].as_array().into_iter().flatten()
        .filter(|r| r["type"] == "streamable-http" && link(&r["url"]).is_some_and(|u| !u.contains(['{', '}']) && url::Url::parse(&u).is_ok())).collect();
    let first = remotes.first()?;
    let headers: Vec<Value> = first["headers"].as_array().into_iter().flatten().filter(|h| h["name"].is_string())
        .map(|h| json!({"name": text(&h["name"], 100), "description": text(&h["description"], 300), "required": h["isRequired"] == true, "secret": h["isSecret"] == true})).collect();
    Some(json!({"name": text(&s["name"], 200), "title": text(&s["title"], 200), "description": text(&s["description"], 1000), "version": text(&s["version"], 100), "url": first["url"],
        "other_urls": remotes[1..].iter().map(|r| &r["url"]).collect::<Vec<_>>(), "repository": link(&s["repository"]["url"]), "website": link(&s["websiteUrl"]),
        "published_at": meta["publishedAt"].as_str(), "reviewed": false,
        // Le site envoie une seule clé par serveur.
        "installable": headers.iter().filter(|h| h["required"] == true).count() <= 1, "headers": headers}))
}

/// Par serveur, la dernière version seulement : une ancienne version ne remplace pas une version récente retirée.
fn entries(records: &[Value]) -> Vec<Value> {
    let mut sorted: Vec<(&str, &Value)> = records.iter().filter_map(|r| Some((r["server"]["name"].as_str().filter(|n| !n.is_empty())?, r))).collect();
    sorted.sort_by_key(|(name, r)| (*name, Reverse((r["_meta"][OFFICIAL]["isLatest"] == true, version_key(r["server"]["version"].as_str().unwrap_or(""))))));
    sorted.dedup_by_key(|(name, _)| *name);
    sorted.into_iter().filter_map(|(_, r)| entry(r)).collect()
}

async fn registry(who: Admin, Query(q): Query<Search>) -> Result<Json<Value>> {
    let (settings, cache, started) = (who.app.shared::<Settings>(), who.app.shared::<Cache>(), Instant::now());
    if settings.registry.is_empty() { return Err(ApiError::new(409, "La recherche dans le registre public est désactivée sur ce site.")); }
    let q: String = q.q.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(100).collect::<String>().to_lowercase();
    if let Some((_, known)) = cache.0.lock().unwrap_or_else(|e| e.into_inner()).get(&q).filter(|(at, _)| at.elapsed() < KEEP) {
        let mut out = known.clone();
        (out["cached"], out["ms"]) = (true.into(), 0.into());
        return Ok(Json(out));
    }
    let down = |why: String| ApiError::new(503, format!("Le registre public n'est pas joignable : {why}. Vous pouvez ajouter un connecteur avec son adresse."));
    let http = reqwest::Client::builder().timeout(Duration::from_secs(10)).redirect(reqwest::redirect::Policy::none()).user_agent("DocAgent").build()
        .map_err(|_| down("la connexion n'a pas pu être préparée".into()))?;
    let (mut records, mut cursor, mut complete) = (Vec::new(), String::new(), false);
    for _ in 0..PAGES {
        let mut query = vec![("limit", "100"), ("version", "latest")];
        if !q.is_empty() { query.push(("search", &q)); }
        if !cursor.is_empty() { query.push(("cursor", &cursor)); }
        let mut data = page(&http, &settings.registry, &query).await.map_err(down)?;
        if let Value::Array(servers) = data["servers"].take() { records.extend(servers); }
        cursor = data["metadata"]["nextCursor"].as_str().unwrap_or("").into();
        complete = cursor.is_empty();
        if complete { break; }
    }
    let out = json!({"entries": entries(&records), "seen": records.len(), "complete": complete, "cached": false, "ms": started.elapsed().as_millis() as u64});
    let mut cache = cache.0.lock().unwrap_or_else(|e| e.into_inner());
    cache.retain(|_, (at, _)| at.elapsed() < KEEP);
    if cache.len() < 200 { cache.insert(q, (Instant::now(), out.clone())); }
    Ok(Json(out))
}
