//! Connexion à un serveur MCP avec le compte d'une personne (OAuth 2.1, norme MCP) : le site découvre la page de connexion,
//! y envoie la personne, puis échange le code reçu contre des jetons, gardés chiffrés et renouvelés avant leur fin.
//! Toutes les adresses viennent de tiers : elles sont contrôlées comme celle du serveur, et aucune redirection n'est suivie.
use std::{collections::HashMap, sync::{Arc, Mutex}, time::{Duration, Instant}};

use axum::{Json, extract::{Path, Query}, http::HeaderMap, response::Redirect};
use base64::{Engine, prelude::{BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD}};
use futures::StreamExt;
use reqwest::{Client, header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, WWW_AUTHENTICATE}, redirect::Policy};
use rusqlite::{Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::{Host, Url, form_urlencoded};

use super::{NewServer, Server, Settings, address, check_new, client, create_with, refused, resync, server, vault};
use crate::{App, accounts::random_token, caller::{Anyone, HOME, Member, Role}, db::now, error::Result, security};

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS mcp_accounts (server_id INTEGER PRIMARY KEY REFERENCES mcp_servers (id) ON DELETE CASCADE,
  user_id INTEGER NOT NULL, secrets BLOB NOT NULL, expired INTEGER NOT NULL DEFAULT 0, updated_at REAL NOT NULL);
";

pub const RECONNECT: &str = "La connexion au compte a expiré ou a été retirée. Reconnectez-vous.";
const FLOW_TIME: Duration = Duration::from_secs(600);
const FLOWS_PER_USER: usize = 5;
const MAX_BYTES: usize = 256 * 1024;
const MAX_TOKEN: usize = 16_000;
/// Un jeton est renouvelé un peu avant sa fin, en secondes.
const MARGIN: f64 = 60.0;

/// Tout ce qu'il faut pour utiliser et renouveler un compte. Chiffré d'un seul bloc ; pas de Debug, pour ne jamais finir dans un journal.
#[derive(Clone, Serialize, Deserialize)]
pub struct Account {
    /// adresse du serveur MCP : les jetons ne partent que vers ce site
    url: String,
    resource: String, issuer: String, token_url: String, client_id: String, client_secret: Option<String>,
    /// façon de présenter l'identifiant du site : none, client_secret_post ou client_secret_basic
    method: String,
    /// serveur local autorisé par l'administrateur
    local: bool,
    access: String, refresh: Option<String>, expires_at: Option<f64>,
}

impl Account {
    pub fn header(&self) -> (String, String) { ("Authorization".into(), format!("Bearer {}", self.access)) }
}

// Échanges avec des adresses de tiers

struct Got { status: u16, challenges: Vec<String>, body: Value }

/// Contrôle une adresse reçue d'un tiers : publique et en https, ou locale si l'administrateur l'a autorisé pour ce serveur.
async fn checked(url: &str, local: bool) -> Result<client::Address, String> {
    let address = client::check(url, local).await.map_err(|e| format!("Ce service donne une adresse de connexion que le site refuse. {}", e.message()))?;
    if address.url.scheme() != "https" && !address.local { return Err("Ce service donne une adresse de connexion qui n'est pas chiffrée : le site la refuse.".into()); }
    Ok(address)
}

async fn send(app: &App, to: client::Address, body: Option<(&str, String)>, auth: Option<String>) -> Result<Got, String> {
    let timeout = app.shared::<Settings>().timeout.min(Duration::from_secs(15));
    let mut http = Client::builder().no_proxy().redirect(Policy::none()).connect_timeout(Duration::from_secs(10)).timeout(timeout).user_agent("DocAgent");
    if let Some(Host::Domain(name)) = to.url.host() { http = http.resolve_to_addrs(name, &to.ips); }
    let http = http.build().map_err(|_| "La connexion n'a pas pu être préparée.")?;
    let mut request = match body { Some((kind, body)) => http.post(to.url).header(CONTENT_TYPE, kind).body(body), None => http.get(to.url) };
    request = request.header(ACCEPT, "application/json, text/event-stream;q=0.5");
    if let Some(auth) = auth { request = request.header(AUTHORIZATION, auth); }
    let response = request.send().await.map_err(|_| "Le service de connexion ne répond pas.")?;
    let challenges = response.headers().get_all(WWW_AUTHENTICATE).iter().filter_map(|v| v.to_str().ok().map(String::from)).collect();
    let (status, json) = (response.status().as_u16(), response.headers().get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|v| v.to_lowercase().contains("json")));
    let (mut parts, mut bytes) = (response.bytes_stream(), Vec::new());
    while json && let Some(part) = parts.next().await {
        bytes.extend_from_slice(&part.map_err(|_| "La réponse du service de connexion a été interrompue.")?);
        if bytes.len() > MAX_BYTES { return Err("La réponse du service de connexion est trop longue.".into()); }
    }
    Ok(Got { status, challenges, body: serde_json::from_slice(&bytes).unwrap_or(Value::Null) })
}

/// Premier document JSON trouvé parmi ces adresses et accepté par `good`. Une adresse refusée arrête la recherche.
async fn document(app: &App, urls: Vec<String>, local: bool, good: impl Fn(&Value) -> bool) -> Result<Option<Value>, String> {
    for url in urls {
        let address = checked(&url, local).await?;
        if let Ok(got) = send(app, address, None, None).await && got.status == 200 && good(&got.body) { return Ok(Some(got.body)); }
    }
    Ok(None)
}

// Découverte

fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> { v[key].as_str().filter(|t| !t.is_empty() && t.len() <= 2000) }
fn has(v: &Value, key: &str, word: &str) -> bool { v[key].as_array().is_some_and(|a| a.iter().any(|x| x == word)) }
fn same(a: &str, b: &str) -> bool { a.trim_end_matches('/') == b.trim_end_matches('/') }

/// Valeur d'un paramètre de WWW-Authenticate, entre guillemets ou non.
fn parameter(challenge: &str, name: &str) -> Option<String> {
    let lower = challenge.to_ascii_lowercase();
    let at = lower.match_indices(&format!("{name}=")).map(|(i, _)| i).find(|i| *i > 0 && matches!(lower.as_bytes()[i - 1], b' ' | b',' | b'\t'))?;
    let rest = &challenge[at + name.len() + 1..];
    let value = match rest.strip_prefix('"') { Some(quoted) => quoted.split('"').next(), None => rest.split([',', ' ']).next() };
    value.filter(|v| !v.is_empty() && v.len() <= 2000).map(String::from)
}

/// Le serveur que ce document protège doit être celui de la demande, ou un de ses dossiers parents.
fn covers(resource: &str, server: &Url) -> bool {
    Url::parse(resource).is_ok_and(|r| {
        let folder = r.path().trim_end_matches('/');
        r.origin() == server.origin() && server.path().strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

struct Service { resource: String, scope: String, about: Value }

/// Trouve le service de connexion d'un serveur MCP.
async fn discover(app: &App, server: &client::Address) -> Result<Service, String> {
    let (url, local) = (&server.url, server.local);
    let hello = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "DocAgent", "version": env!("CARGO_PKG_VERSION")}}});
    let first = send(app, checked(url.as_str(), local).await?, Some(("application/json", hello.to_string())), None).await?;
    let asked = |name: &str| first.challenges.iter().find_map(|c| parameter(c, name));

    let (site, path) = (url.origin().ascii_serialization(), url.path().trim_end_matches('/'));
    let mut places: Vec<String> = asked("resource_metadata").into_iter().collect();
    places.push(format!("{site}/.well-known/oauth-protected-resource{path}"));
    if !path.is_empty() { places.push(format!("{site}/.well-known/oauth-protected-resource")); }
    let protected = document(app, places, local, |d| text(d, "resource").is_some()).await?.unwrap_or_default();
    let resource = text(&protected, "resource").unwrap_or(url.as_str());
    if !covers(resource, url) { return Err("Les informations de connexion de ce service concernent un autre serveur.".into()); }

    // Les anciens serveurs ne donnent pas ce document : ils sont alors leur propre service de connexion.
    let issuer = protected["authorization_servers"][0].as_str().unwrap_or(&site);
    let parsed = Url::parse(issuer).map_err(|_| "Ce service donne une adresse de connexion qui n'est pas valide.")?;
    let (base, path) = (parsed.origin().ascii_serialization(), parsed.path().trim_end_matches('/'));
    let mut places = vec![format!("{base}/.well-known/oauth-authorization-server{path}"), format!("{base}/.well-known/openid-configuration{path}")];
    if !path.is_empty() { places.push(format!("{base}{path}/.well-known/openid-configuration")); }
    // L'émetteur annoncé doit être celui demandé : sinon un service pourrait se faire passer pour un autre.
    let about = document(app, places, local, |d| text(d, "issuer").is_some_and(|i| same(i, issuer))).await?
        .ok_or("Ce serveur ne propose pas de connexion avec un compte. S'il demande une clé, saisissez-la.")?;
    if !has(&about, "code_challenge_methods_supported", "S256") { return Err("La connexion de ce service n'est pas assez protégée : le site la refuse.".into()); }

    let mut scope = asked("scope").unwrap_or_else(|| protected["scopes_supported"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(" "));
    if scope.len() > 4000 || !scope.bytes().all(|b| (b' '..=b'~').contains(&b)) { scope.clear(); }
    // Demande aussi de quoi renouveler la connexion, quand le service le prévoit.
    if !scope.is_empty() && has(&about, "scopes_supported", "offline_access") && !scope.split(' ').any(|s| s == "offline_access") { scope.push_str(" offline_access"); }
    Ok(Service { resource: resource.into(), scope, about })
}

/// (identifiant, secret, façon de les présenter) : donnés par la personne, ou créés sur le moment par le service.
async fn identity(app: &App, about: &Value, own: Option<(String, Option<String>)>, scope: &str, back: &str, local: bool) -> Result<(String, Option<String>, String)> {
    if let Some((id, secret)) = own {
        let method = match &secret { None => "none", Some(_) if has(about, "token_endpoint_auth_methods_supported", "client_secret_post") => "client_secret_post", Some(_) => "client_secret_basic" };
        return Ok((id, secret, method.into()));
    }
    let Some(url) = text(about, "registration_endpoint") else {
        return Err(refused(json!({"code": "client_needed", "message": format!("Ce service demande un identifiant, à créer chez lui avec cette adresse de retour : {back}")})));
    };
    let mut body = json!({"client_name": "DocAgent", "redirect_uris": [back], "grant_types": ["authorization_code", "refresh_token"], "response_types": ["code"], "token_endpoint_auth_method": "none"});
    if !scope.is_empty() { body["scope"] = scope.into(); }
    let got = send(app, checked(url, local).await.map_err(refused)?, Some(("application/json", body.to_string())), None).await.map_err(refused)?;
    let id = text(&got.body, "client_id").filter(|_| matches!(got.status, 200 | 201)).ok_or_else(|| refused("Ce service a refusé d'enregistrer le site."))?;
    let secret = text(&got.body, "client_secret").map(String::from);
    let method = match (&secret, text(&got.body, "token_endpoint_auth_method")) { (None, _) => "none", (_, Some(m @ ("none" | "client_secret_post"))) => m, _ => "client_secret_basic" };
    Ok((id.into(), secret, method.into()))
}

// Départ vers la page de connexion

/// Une connexion commencée, en attente du retour de la personne.
struct Flow { user: i64, ws: i64, server_id: Option<i64>, name: String, min_role: String, allow_local: bool, back: String, verifier: String, needs_iss: bool, account: Account, at: Instant }

#[derive(Default)]
struct Flows(Mutex<HashMap<String, Flow>>);

impl Flows {
    fn add(&self, state: String, flow: Flow) {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|_, f| f.at.elapsed() < FLOW_TIME);
        let mut mine: Vec<(Instant, String)> = all.iter().filter(|(_, f)| f.user == flow.user).map(|(k, f)| (f.at, k.clone())).collect();
        mine.sort();
        for (_, old) in mine.iter().rev().skip(FLOWS_PER_USER - 1) { all.remove(old); }
        all.insert(state, flow);
    }
    fn take(&self, state: &str) -> Option<Flow> { self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(state).filter(|f| f.at.elapsed() < FLOW_TIME) }
}

#[derive(Deserialize)]
pub struct StartIn {
    #[serde(default)] name: String, #[serde(default)] url: String, min_role: Option<String>, #[serde(default)] allow_local: bool,
    server_id: Option<i64>, client_id: Option<String>, client_secret: Option<String>,
}

pub async fn start(who: Member, headers: HeaderMap, Path(ws): Path<i64>, Json(body): Json<StartIn>) -> Result<Json<Value>> {
    who.require(ws, Role::Owner)?;
    let app = &who.app;
    let (name, min_role, url, allow_local, admin) = match body.server_id {
        // Reconnexion : l'adresse et les réglages enregistrés restent, avec l'autorisation déjà donnée par l'administrateur.
        Some(id) => { let s = server(app, ws, id)?; (s.name, s.min_role, s.url, s.allow_local, true) }
        None => { let (name, role) = check_new(app, ws, &body.name, body.min_role.as_deref().unwrap_or("editor"))?; (name, role, body.url, body.allow_local, who.admin) }
    };
    let given = |value: &Option<String>| value.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(String::from);
    let mut own = given(&body.client_id).map(|id| (id, given(&body.client_secret)));
    if own.iter().any(|(id, secret)| id.len() > 2000 || secret.as_ref().is_some_and(|s| s.len() > 4000)) { return Err(refused("Cet identifiant est trop long.")); }

    let to = address(admin, &url, allow_local).await?;
    if to.url.scheme() != "https" && !to.local { return Err(refused("Cette adresse n'est pas chiffrée. Utilisez https://.")); }
    let back = format!("{}/mcp/callback", security::site(app, &headers));
    let work = async {
        let Service { resource, scope, about } = discover(app, &to).await.map_err(refused)?;
        let issuer = text(&about, "issuer").unwrap_or("").to_string();
        let endpoint = async |key: &str| match text(&about, key) { Some(url) => checked(url, to.local).await, None => Err("Les informations de connexion de ce service sont incomplètes.".into()) };
        let mut login = endpoint("authorization_endpoint").await.map_err(refused)?.url;
        let token_url = endpoint("token_endpoint").await.map_err(refused)?.url;
        // Un identifiant saisi lors d'une connexion précédente au même service sert de nouveau.
        if own.is_none() && text(&about, "registration_endpoint").is_none() && let Some(id) = body.server_id && let Ok(Some(old)) = read(app, id) && old.account.issuer == issuer {
            own = Some((old.account.client_id, old.account.client_secret));
        }
        let (client_id, client_secret, method) = identity(app, &about, own, &scope, &back, to.local).await?;
        let (state, verifier) = (random_token(), format!("{}{}", random_token(), random_token()));
        {
            let mut q = login.query_pairs_mut();
            q.append_pair("response_type", "code").append_pair("client_id", &client_id).append_pair("redirect_uri", &back).append_pair("state", &state)
                .append_pair("code_challenge", &BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier))).append_pair("code_challenge_method", "S256").append_pair("resource", &resource);
            if !scope.is_empty() { q.append_pair("scope", &scope); }
        }
        let account = Account { url: to.url.to_string(), resource, issuer, token_url: token_url.into(), client_id, client_secret, method, local: to.local, access: String::new(), refresh: None, expires_at: None };
        let needs_iss = about["authorization_response_iss_parameter_supported"] == true;
        app.shared::<Flows>().add(state, Flow { user: who.user.id, ws, server_id: body.server_id, name, min_role, allow_local, back, verifier, needs_iss, account, at: Instant::now() });
        Ok(Json(json!({"authorize_url": login.as_str()})))
    };
    tokio::time::timeout(Duration::from_secs(60), work).await.map_err(|_| refused("Le service de connexion n'a pas répondu à temps."))?
}

// Retour de la page de connexion

#[derive(Deserialize)]
pub struct Back { #[serde(default)] state: String, code: Option<String>, iss: Option<String>, error: Option<String> }

/// Le résultat est un mot choisi ici, que l'interface traduit en phrase : aucun texte du service n'est affiché.
pub async fn callback(who: Anyone, Query(q): Query<Back>) -> Redirect {
    let app = who.app.clone();
    let (ws, result) = match app.shared::<Flows>().take(&q.state) {
        None => (HOME, "expiree"),
        Some(flow) if who.user.is_guest() || flow.user != who.user.id => (HOME, "personne"),
        Some(flow) => (flow.ws, finish(Member(who), flow, q).await.err().unwrap_or("ok")),
    };
    Redirect::to(&format!("/w/{ws}/tools?connexion={result}"))
}

async fn finish(who: Member, flow: Flow, q: Back) -> Result<(), &'static str> {
    let Flow { ws, mut account, .. } = flow;
    let app = &who.app;
    who.require(ws, Role::Owner).map_err(|_| "droit")?;
    if q.iss.as_ref().map_or(flow.needs_iss, |iss| *iss != account.issuer) { return Err("echec"); }
    if let Some(error) = q.error { return Err(if error == "access_denied" { "refus" } else { "echec" }); }
    let code = q.code.filter(|c| !c.is_empty()).ok_or("echec")?;
    exchange(app, &mut account, &[("grant_type", "authorization_code"), ("code", &code), ("redirect_uri", &flow.back), ("code_verifier", &flow.verifier)]).await.map_err(|_| "echec")?;
    let Some(id) = flow.server_id else {
        let new = NewServer { name: &flow.name, url: &account.url, auth: Some(account.header()), min_role: &flow.min_role, allow_local: flow.allow_local, connector_id: None };
        return create_with(&who, ws, new, Some(&account)).await.map(|_| ()).map_err(|e| if e.status == 409 { "nom" } else { "serveur" });
    };
    let s = server(app, ws, id).ok().filter(|s| s.url == account.url).ok_or("expiree")?;
    app.db.transaction(|t| {
        t.execute("UPDATE mcp_servers SET auth_header = NULL, auth_value = NULL WHERE id = ?", [id])?;
        save(app, t, id, who.user.id, &account)
    }).map_err(|_| "echec")?;
    let s = Server { auth_header: None, auth_value: None, ..s };
    resync(app, &s).await.map(|_| ()).map_err(|_| "serveur")
}

// Jetons

enum Failure { Refused, Other }

/// Demande des jetons et les range dans `account`. Le corps d'un refus n'est ni montré ni noté : il peut contenir un secret.
async fn exchange(app: &App, account: &mut Account, fields: &[(&str, &str)]) -> Result<(), Failure> {
    let (body, auth) = {
        let (mut form, secret, mut auth) = (form_urlencoded::Serializer::new(String::new()), account.client_secret.as_deref().unwrap_or(""), None);
        form.extend_pairs(fields).append_pair("resource", &account.resource);
        if account.method == "client_secret_basic" {
            let encoded = |v: &str| form_urlencoded::byte_serialize(v.as_bytes()).collect::<String>();
            auth = Some(format!("Basic {}", BASE64_STANDARD.encode(format!("{}:{}", encoded(&account.client_id), encoded(secret)))));
        } else {
            form.append_pair("client_id", &account.client_id);
            if account.method == "client_secret_post" { form.append_pair("client_secret", secret); }
        }
        (form.finish(), auth)
    };
    let to = checked(&account.token_url, account.local).await.map_err(|_| Failure::Other)?;
    let got = send(app, to, Some(("application/x-www-form-urlencoded", body)), auth).await.map_err(|_| Failure::Other)?;
    if matches!(got.status, 400..=499) && !matches!(got.status, 408 | 429) { return Err(Failure::Refused); }
    let token = |key: &str| got.body[key].as_str().filter(|t| !t.is_empty() && t.len() <= MAX_TOKEN && t.bytes().all(|b| b.is_ascii_graphic())).map(String::from);
    let bearer = got.body["token_type"].as_str().is_none_or(|t| t.eq_ignore_ascii_case("bearer"));
    let access = token("access_token").filter(|_| got.status == 200 && bearer).ok_or(Failure::Other)?;
    let life = got.body["expires_in"].as_f64().or_else(|| got.body["expires_in"].as_str()?.parse().ok()).filter(|s| s.is_finite() && *s >= 0.0);
    // Sans nouveau jeton de renouvellement, l'ancien reste valable.
    (account.access, account.refresh, account.expires_at) = (access, token("refresh_token").or(account.refresh.take()), life.map(|s| now() + s));
    Ok(())
}

struct Row { expired: bool, sealed: Vec<u8>, account: Account }

fn read(app: &App, id: i64) -> Result<Option<Row>> {
    let found = app.db.one("SELECT expired, secrets FROM mcp_accounts WHERE server_id = ?", [id], |r| Ok((r.get(0)?, r.get::<_, Vec<u8>>(1)?)))?;
    let Some((expired, sealed)) = found else { return Ok(None) };
    let account = vault::open(app, &sealed)?.and_then(|t| serde_json::from_str(&t).ok()).ok_or_else(|| refused(RECONNECT))?;
    Ok(Some(Row { expired, sealed, account }))
}

pub fn save(app: &App, t: &Transaction, id: i64, user: i64, account: &Account) -> Result<()> {
    t.execute("INSERT OR REPLACE INTO mcp_accounts (server_id, user_id, secrets, updated_at) VALUES (?, ?, ?, ?)", params![id, user, vault::seal(app, &serde_json::to_string(account)?)?, now()])?;
    Ok(())
}

pub fn forget(t: &Transaction, id: i64) -> Result<()> { t.execute("DELETE FROM mcp_accounts WHERE server_id = ?", [id])?; Ok(()) }

/// Ce que l'interface montre du compte : qui l'a connecté, et s'il faut se reconnecter. Rien d'autre.
pub fn shown(app: &App, id: i64) -> Result<Value> {
    let found = app.db.one("SELECT user_id, expired FROM mcp_accounts WHERE server_id = ?", [id], |r| Ok(json!({"user_id": r.get::<_, i64>(0)?, "expired": r.get::<_, bool>(1)?})))?;
    Ok(found.unwrap_or_default())
}

/// Le serveur ne veut plus de ce compte : il faut se reconnecter, sauf si quelqu'un vient de le faire.
fn expire(app: &App, id: i64, sealed: &[u8]) -> Result<()> {
    app.db.run("UPDATE mcp_accounts SET expired = 1 WHERE server_id = ? AND secrets = ?", params![id, sealed])?;
    Ok(())
}

/// Jeton à utiliser maintenant, renouvelé si sa fin approche. None : ce serveur n'utilise pas de compte.
pub async fn token(app: &App, s: &Server) -> Result<Option<(String, String)>> {
    let Some(row) = read(app, s.id)? else { return Ok(None) };
    let same_site = matches!((Url::parse(&row.account.url), Url::parse(&s.url)), (Ok(a), Ok(b)) if a.origin() == b.origin());
    if row.expired || !same_site { return Err(refused(RECONNECT)); }
    let margin = if row.account.refresh.is_some() { MARGIN } else { 0.0 };
    if row.account.expires_at.is_none_or(|end| end > now() + margin) { return Ok(Some(row.account.header())); }
    renew(app, s.id, row.account.header()).await.map(Some)
}

/// Un renouvellement à la fois par serveur.
#[derive(Default)]
struct Locks(Mutex<HashMap<i64, Arc<tokio::sync::Mutex<()>>>>);

/// Renouvelle le jeton `used`, ou rend le nouveau si une autre demande vient de le faire : un jeton de renouvellement ne sert souvent qu'une fois.
pub async fn renew(app: &App, id: i64, used: (String, String)) -> Result<(String, String)> {
    let app = app.clone();
    // Tâche à part : si la page se ferme pendant l'échange, les nouveaux jetons sont quand même enregistrés.
    tokio::spawn(async move {
        let lock = app.shared::<Locks>().0.lock().unwrap_or_else(|e| e.into_inner()).entry(id).or_default().clone();
        let _one = lock.lock().await;
        let Some(Row { expired: false, sealed, mut account, .. }) = read(&app, id)? else { return Err(refused(RECONNECT)) };
        if account.header() != used { return Ok(account.header()); }
        let result = match account.refresh.clone() { Some(refresh) => exchange(&app, &mut account, &[("grant_type", "refresh_token"), ("refresh_token", &refresh)]).await, None => Err(Failure::Refused) };
        match result {
            Ok(()) => {}
            Err(Failure::Refused) => { expire(&app, id, &sealed)?; return Err(refused(RECONNECT)); }
            Err(Failure::Other) => return Err(refused("La connexion au compte n'a pas pu être renouvelée. Réessayez plus tard.")),
        }
        // Rien n'est écrit si la personne s'est reconnectée ou a retiré le compte pendant l'échange.
        let saved = app.db.run("UPDATE mcp_accounts SET secrets = ?, updated_at = ? WHERE server_id = ? AND secrets = ?", params![vault::seal(&app, &serde_json::to_string(&account)?)?, now(), id, sealed])?;
        if saved == 0 { return read(&app, id)?.map(|r| r.account.header()).ok_or_else(|| refused(RECONNECT)); }
        Ok(account.header())
    }).await?
}

/// Le serveur a refusé un jeton qui venait d'être renouvelé.
pub fn denied(app: &App, id: i64, used: &(String, String)) -> Result<()> {
    if let Some(row) = read(app, id)? && row.account.header() == *used { expire(app, id, &row.sealed)?; }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenge_parameters_and_resources() {
        let c = r#"Bearer error="invalid_token", resource_metadata="https://a.fr/.well-known/x", scope="lire ecrire""#;
        assert_eq!(parameter(c, "resource_metadata").as_deref(), Some("https://a.fr/.well-known/x"));
        assert_eq!(parameter(c, "scope").as_deref(), Some("lire ecrire"));
        assert_eq!(parameter("Bearer realm=\"x\", scope=lire", "scope").as_deref(), Some("lire"));
        assert_eq!(parameter("Bearer my_scope=\"x\"", "scope"), None);
        let url = Url::parse("https://a.fr/mcp/v1").unwrap();
        for (resource, ok) in [("https://a.fr", true), ("https://a.fr/mcp", true), ("https://a.fr/mcp/v1/", true), ("https://a.fr/mc", false), ("https://b.fr/mcp", false), ("http://a.fr/mcp", false), ("x", false)] {
            assert_eq!(covers(resource, &url), ok, "{resource}");
        }
    }
}
