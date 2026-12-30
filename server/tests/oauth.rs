//! Connexion à un serveur MCP avec un compte, face à un faux service OAuth local.
mod mcp_fake;

use std::{collections::HashMap, sync::{Arc, Mutex}, time::Duration};

use axum::{Json, Router, extract::{Form, State}, http::{HeaderMap, StatusCode, header}, response::{IntoResponse, Response}, routing::{get, post}};
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use mcp_fake::{Fake, Person, Site, serve, tool};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;

/// Ce que le faux service sait et a reçu. Chaque jeton porte un numéro ; seul `valid` est accepté par le serveur MCP.
#[derive(Default)]
struct Inner { base: String, challenge: String, count: usize, valid: usize, life: i64, revoked: bool, broken: bool, no_register: bool, evil: Value, evil_resource: Value, forms: Vec<HashMap<String, String>>, basic: Vec<String>, clients: Vec<Value>, keys: Vec<String> }

#[derive(Clone, Default)]
struct Service(Arc<Mutex<Inner>>);

impl Service {
    async fn start() -> (Service, String) {
        let service = Service::default();
        let base = serve(Router::new().route("/mcp", post(mcp)).route("/.well-known/oauth-protected-resource/mcp", get(resource)).route("/.well-known/oauth-authorization-server", get(about))
            .route("/register", post(register)).route("/token", post(token)).with_state(service.clone())).await;
        service.set(|s| { s.base = base.clone(); s.life = 3600; });
        (service, format!("{base}/mcp"))
    }
    fn set(&self, change: impl FnOnce(&mut Inner)) { change(&mut self.0.lock().unwrap()) }
    fn refreshes(&self) -> usize { self.0.lock().unwrap().forms.iter().filter(|f| f["grant_type"] == "refresh_token").count() }
}

async fn resource(State(s): State<Service>) -> Json<Value> {
    let s = s.0.lock().unwrap();
    let mut out = json!({"resource": format!("{}/mcp", s.base), "authorization_servers": [s.base], "scopes_supported": ["lire"]});
    for (k, v) in s.evil_resource.as_object().into_iter().flatten() { out[k] = v.clone(); }
    Json(out)
}

async fn about(State(s): State<Service>) -> Json<Value> {
    let s = s.0.lock().unwrap();
    let mut out = json!({"issuer": s.base, "authorization_endpoint": format!("{}/authorize?theme=clair", s.base), "token_endpoint": format!("{}/token", s.base), "registration_endpoint": format!("{}/register", s.base),
                         "code_challenge_methods_supported": ["S256"], "authorization_response_iss_parameter_supported": true, "scopes_supported": ["lire", "offline_access"]});
    if s.no_register { out.as_object_mut().unwrap().remove("registration_endpoint"); }
    for (k, v) in s.evil.as_object().into_iter().flatten() { out[k] = v.clone(); }
    Json(out)
}

async fn register(State(s): State<Service>, Json(body): Json<Value>) -> Response {
    s.set(|s| s.clients.push(body));
    (StatusCode::CREATED, Json(json!({"client_id": "client-1"}))).into_response()
}

async fn token(State(s): State<Service>, headers: HeaderMap, Form(form): Form<HashMap<String, String>>) -> Response {
    let (good, count, life, broken) = {
        let mut s = s.0.lock().unwrap();
        s.basic.push(headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").into());
        let good = !s.revoked && match form["grant_type"].as_str() {
            "authorization_code" => form["code"] == "code-1" && BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(&form["code_verifier"])) == s.challenge,
            _ => form["refresh_token"] == format!("renouvellement-{}", s.count),
        };
        s.forms.push(form);
        if good && !s.broken { s.count += 1; s.valid = s.count; }
        (good, s.count, s.life, s.broken)
    };
    tokio::time::sleep(Duration::from_millis(50)).await;
    if broken { return (StatusCode::BAD_GATEWAY, "panne jeton-secret").into_response(); }
    if !good { return (StatusCode::BAD_REQUEST, Json(json!({"error": "invalid_grant", "error_description": "secret-du-service"}))).into_response(); }
    Json(json!({"access_token": format!("jeton-{count}"), "refresh_token": format!("renouvellement-{count}"), "token_type": "Bearer", "expires_in": life})).into_response()
}

async fn mcp(State(s): State<Service>, headers: HeaderMap, Json(m): Json<Value>) -> Response {
    let key = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let (base, valid) = { let mut s = s.0.lock().unwrap(); s.keys.push(key.clone()); (s.base.clone(), s.valid > 0 && key == format!("Bearer jeton-{}", s.valid)) };
    if !valid {
        let challenge = format!("Bearer error=\"invalid_token\", resource_metadata=\"{base}/.well-known/oauth-protected-resource/mcp\"");
        return (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, challenge)]).into_response();
    }
    let result = match m["method"].as_str().unwrap_or("") {
        "initialize" => json!({"protocolVersion": "2025-06-18", "capabilities": {}, "serverInfo": {"name": "Faux dessin", "version": "1"}}),
        "tools/list" => json!({"tools": [tool("dessiner", "Dessine.")]}),
        "tools/call" => json!({"content": [{"type": "text", "text": format!("Fait avec {key}")}]}),
        _ => return StatusCode::ACCEPTED.into_response(),
    };
    Json(json!({"jsonrpc": "2.0", "id": m["id"], "result": result})).into_response()
}

const START: &str = "/workspaces/1/mcp/oauth/start";
const SERVERS: &str = "/workspaces/1/mcp/servers";

/// Commence une connexion ; rend les paramètres de l'adresse d'autorisation.
async fn begin(site: &Site, service: &Service, who: &Person, body: Value) -> HashMap<String, String> {
    let (status, out) = site.call(Some(who), "POST", START, body).await;
    assert_eq!(status, 200, "{out}");
    let url = Url::parse(out["authorize_url"].as_str().unwrap()).unwrap();
    assert_eq!(url.path(), "/authorize");
    let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
    service.set(|s| s.challenge = q["code_challenge"].clone());
    q
}

fn back(service: &Service, state: &str) -> String { format!("/mcp/callback?code=code-1&state={state}&iss={}", service.0.lock().unwrap().base) }

async fn connected(site: &Site, service: &Service, admin: &Person, url: &str) -> Value {
    let q = begin(site, service, admin, json!({"name": "dessin", "url": url, "allow_local": true})).await;
    assert_eq!(site.visit(Some(admin), &back(service, &q["state"])).await, (303, "/w/1/tools?connexion=ok".into()));
    site.call(Some(admin), "GET", SERVERS, Value::Null).await.1["servers"][0].clone()
}

#[tokio::test]
async fn a_whole_connection_and_no_token_leaves_the_server() {
    let site = Site::new("").await;
    let admin = site.person("admin").await;
    let (service, url) = Service::start().await;

    // Sans compte, l'ajout dit qu'il faut se connecter.
    let (status, e) = site.call(Some(&admin), "POST", SERVERS, json!({"name": "dessin", "url": url, "allow_local": true})).await;
    assert_eq!((status, &e["detail"]["code"]), (422, &json!("login_required")));

    let q = begin(&site, &service, &admin, json!({"name": "dessin", "url": url, "allow_local": true, "min_role": "viewer"})).await;
    assert_eq!((q["response_type"].as_str(), q["client_id"].as_str(), q["code_challenge_method"].as_str(), q["resource"].as_str(), q["scope"].as_str(), q["theme"].as_str(), q["redirect_uri"].as_str()),
               ("code", "client-1", "S256", url.as_str(), "lire offline_access", "clair", "http://localhost/mcp/callback"));
    assert_eq!(service.0.lock().unwrap().clients[0]["redirect_uris"], json!(["http://localhost/mcp/callback"]));
    let path = back(&service, &q["state"]);
    assert_eq!(site.visit(Some(&admin), &path).await, (303, "/w/1/tools?connexion=ok".into()));
    // Le retour ne sert qu'une fois.
    assert_eq!(site.visit(Some(&admin), &path).await.1, "/w/1/tools?connexion=expiree");

    let (_, list) = site.call(Some(&admin), "GET", SERVERS, Value::Null).await;
    let s = &list["servers"][0];
    assert_eq!((&s["name"], &s["min_role"], &s["has_auth"], &s["account"], &s["tools"][0]["policy"]), (&json!("dessin"), &json!("viewer"), &json!(false), &json!({"user_id": admin.user.id, "expired": false}), &json!("off")));
    let (_, sync) = site.call(Some(&admin), "POST", &format!("{SERVERS}/{}/refresh", s["id"]), json!({})).await;
    for secret in ["jeton-", "renouvellement-", "client-1"] { assert!(!list.to_string().contains(secret) && !sync.to_string().contains(secret), "{secret}"); }
    let stored: Vec<u8> = site.app.db.one("SELECT secrets FROM mcp_accounts", [], |r| r.get(0)).unwrap().unwrap();
    assert!(!stored.windows(6).any(|w| w == b"jeton-"));
    let form = service.0.lock().unwrap().forms[0].clone();
    assert_eq!((form["resource"].as_str(), form["client_id"].as_str(), form["redirect_uri"].as_str()), (url.as_str(), "client-1", "http://localhost/mcp/callback"));

    // Un appel d'outil porte le jeton, caché s'il revient dans le résultat.
    site.call(Some(&admin), "PATCH", &format!("{SERVERS}/{}/tools/{}", s["id"], s["tools"][0]["id"]), json!({"policy": "auto"})).await;
    site.model.0.lock().unwrap().0 = json!({"calls": [{"tool": "dessin__dessiner", "arguments": {"q": "x"}}]});
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let text = docagent_site::mcp::gather(&site.app, &admin.user, 1, "?", "", &tx).await.unwrap();
    assert!(text.contains("Fait avec Bearer [clé cachée]") && !text.contains("jeton-1"), "{text}");

    // Retirer le serveur supprime les jetons.
    assert_eq!(site.call(Some(&admin), "DELETE", &format!("{SERVERS}/{}", s["id"]), Value::Null).await.0, 204);
    assert_eq!(site.app.db.one("SELECT COUNT(*) FROM mcp_accounts", [], |r| r.get::<_, i64>(0)).unwrap(), Some(0));
}

#[tokio::test]
async fn the_return_is_tied_to_the_state_the_person_and_the_service() {
    let site = Site::new("").await;
    let (admin, ana) = (site.person("admin").await, site.person("ana").await);
    let (service, url) = Service::start().await;
    let body = json!({"name": "dessin", "url": url, "allow_local": true});
    assert_eq!(site.call(Some(&ana), "POST", START, body.clone()).await.0, 403);
    assert_eq!(site.call(None, "POST", START, body.clone()).await.0, 401);
    let result = async |who: Option<&Person>, path: String| site.visit(who, &path).await.1.rsplit('=').next().unwrap().to_string();

    begin(&site, &service, &admin, body.clone()).await;
    assert_eq!(result(Some(&admin), back(&service, "faux")).await, "expiree");
    for who in [Some(&ana), None] {
        let q = begin(&site, &service, &admin, body.clone()).await;
        assert_eq!(result(who, back(&service, &q["state"])).await, "personne");
        assert_eq!(result(Some(&admin), back(&service, &q["state"])).await, "expiree");
    }
    for (rest, expected) in [("error=access_denied&iss=BASE", "refus"), ("error=server_error&iss=BASE", "echec"), ("code=code-1", "echec"), ("code=code-1&iss=https://autre.fr", "echec"), ("iss=BASE", "echec"), ("code=faux&iss=BASE", "echec")] {
        let q = begin(&site, &service, &admin, body.clone()).await;
        let rest = rest.replace("BASE", &service.0.lock().unwrap().base);
        assert_eq!(result(Some(&admin), format!("/mcp/callback?state={}&{rest}", q["state"])).await, expected, "{rest}");
    }
    assert_eq!(service.0.lock().unwrap().forms.len(), 1, "seul le mauvais code est parti");
    assert_eq!(site.call(Some(&admin), "GET", SERVERS, Value::Null).await.1["servers"], json!([]));
}

#[tokio::test]
async fn tokens_are_renewed_once_and_a_refusal_asks_to_reconnect() {
    let site = Site::new("").await;
    let admin = site.person("admin").await;
    let (service, url) = Service::start().await;
    service.set(|s| s.life = 30); // déjà dans la marge : renouvelé au prochain usage
    let s = connected(&site, &service, &admin, &url).await;
    let one = format!("{SERVERS}/{}", s["id"]);
    let refresh = format!("{one}/refresh");
    service.set(|s| s.life = 3600);
    let all = futures::future::join_all((0..4).map(|_| site.call(Some(&admin), "POST", &refresh, json!({})))).await;
    assert!(all.iter().all(|r| r.0 == 200), "{all:?}");
    assert_eq!(service.refreshes(), 1);

    // Jeton refusé avant sa fin : un renouvellement, avec le dernier jeton de renouvellement reçu.
    service.set(|s| s.valid = 0);
    assert_eq!(site.call(Some(&admin), "POST", &refresh, json!({})).await.0, 200);
    assert_eq!(service.refreshes(), 2);

    // Panne passagère : rien n'est perdu et aucun détail du service n'est montré.
    service.set(|s| { s.valid = 0; s.broken = true; });
    let (status, e) = site.call(Some(&admin), "POST", &refresh, json!({})).await;
    assert!(status == 422 && e["detail"].as_str().unwrap().contains("plus tard") && !e.to_string().contains("secret"), "{e}");
    service.set(|s| s.broken = false);
    assert_eq!(site.call(Some(&admin), "POST", &refresh, json!({})).await.0, 200);

    // Renouvellement refusé : il faut se reconnecter, ce qui garde les réglages.
    site.call(Some(&admin), "PATCH", &one, json!({"min_role": "viewer"})).await;
    service.set(|s| { s.valid = 0; s.revoked = true; });
    let (status, e) = site.call(Some(&admin), "POST", &refresh, json!({})).await;
    assert!(status == 422 && e["detail"].as_str().unwrap().contains("Reconnectez-vous") && !e.to_string().contains("secret"), "{e}");
    let before = service.refreshes();
    assert_eq!(site.call(Some(&admin), "POST", &refresh, json!({})).await.0, 422);
    assert_eq!(service.refreshes(), before);
    let list = site.call(Some(&admin), "GET", SERVERS, Value::Null).await.1;
    assert_eq!((&list["servers"][0]["account"]["expired"], list["servers"][0]["last_error"].as_str().unwrap().contains("Reconnectez-vous")), (&json!(true), true));
    service.set(|s| s.revoked = false);
    site.call(Some(&admin), "PATCH", &format!("{one}/tools/{}", s["tools"][0]["id"]), json!({"policy": "ask"})).await;
    let q = begin(&site, &service, &admin, json!({"server_id": s["id"]})).await;
    assert_eq!(site.visit(Some(&admin), &back(&service, &q["state"])).await.1, "/w/1/tools?connexion=ok");
    let again = site.call(Some(&admin), "GET", SERVERS, Value::Null).await.1["servers"].clone();
    assert_eq!((again.as_array().unwrap().len(), &again[0]["id"], &again[0]["min_role"], &again[0]["tools"][0]["policy"], &again[0]["account"]["expired"], &again[0]["last_error"]),
               (1, &s["id"], &json!("viewer"), &json!("ask"), &json!(false), &Value::Null));
}

#[tokio::test]
async fn another_site_never_receives_the_tokens() {
    let site = Site::new("").await;
    let admin = site.person("admin").await;
    let (service, url) = Service::start().await;
    let s = connected(&site, &service, &admin, &url).await;
    let (other, other_url) = Fake::start("", vec![tool("chercher", "Cherche.")]).await;
    let (status, moved) = site.call(Some(&admin), "PATCH", &format!("{SERVERS}/{}", s["id"]), json!({"url": other_url, "allow_local": true})).await;
    assert_eq!((status, &moved["account"]), (200, &Value::Null), "{moved}");
    assert!(other.0.lock().unwrap().keys.iter().all(String::is_empty));
    assert_eq!(site.app.db.one("SELECT COUNT(*) FROM mcp_accounts", [], |r| r.get::<_, i64>(0)).unwrap(), Some(0));
}

#[tokio::test]
async fn unsafe_services_are_refused() {
    let site = Site::new("").await;
    let (admin, ana) = (site.person("admin").await, site.person("ana").await);
    let (service, url) = Service::start().await;
    let ws = site.space(&ana, &[]);
    // Une propriétaire ne peut pas viser le réseau local ; l'administrateur doit cocher la case.
    let start = format!("/workspaces/{ws}/mcp/oauth/start");
    assert_eq!(site.call(Some(&ana), "POST", &start, json!({"name": "dessin", "url": url})).await.0, 422);
    assert_eq!(site.call(Some(&ana), "POST", &start, json!({"name": "dessin", "url": url, "allow_local": true})).await.0, 403);
    assert_eq!(service.0.lock().unwrap().keys.len(), 0);

    let body = json!({"name": "dessin", "url": url, "allow_local": true});
    for (evil, word) in [
        (json!({"token_endpoint": "http://169.254.169.254/token"}), "réservée"), (json!({"authorization_endpoint": "javascript:alert(1)"}), "refuse"),
        (json!({"authorization_endpoint": "http://8.8.8.8/authorize"}), "chiffrée"), (json!({"registration_endpoint": "http://8.8.8.8/register"}), "chiffrée"),
        (json!({"issuer": "https://autre.fr"}), "ne propose pas"), (json!({"code_challenge_methods_supported": ["plain"]}), "protégée")] {
        service.set(|s| s.evil = evil.clone());
        let (status, e) = site.call(Some(&admin), "POST", START, body.clone()).await;
        assert!(status == 422 && e["detail"].as_str().unwrap().contains(word), "{evil} {e}");
    }
    service.set(|s| s.evil = Value::Null);
    for (evil, word) in [(json!({"authorization_servers": ["http://169.254.169.254"]}), "réservée"), (json!({"resource": "https://autre.fr/mcp"}), "autre serveur")] {
        service.set(|s| s.evil_resource = evil.clone());
        let (status, e) = site.call(Some(&admin), "POST", START, body.clone()).await;
        assert!(status == 422 && e["detail"].as_str().unwrap().contains(word), "{evil} {e}");
    }
}

#[tokio::test]
async fn a_service_without_registration_uses_the_given_identifier() {
    let site = Site::new("").await;
    let admin = site.person("admin").await;
    let (service, url) = Service::start().await;
    service.set(|s| s.no_register = true);
    let mut body = json!({"name": "dessin", "url": url, "allow_local": true});
    let (status, e) = site.call(Some(&admin), "POST", START, body.clone()).await;
    assert!(status == 422 && e["detail"]["code"] == "client_needed" && e["detail"]["message"].as_str().unwrap().contains("http://localhost/mcp/callback"));
    body["client_id"] = json!("mon-site");
    body["client_secret"] = json!("mon:secret");
    let q = begin(&site, &service, &admin, body).await;
    assert_eq!(q["client_id"], "mon-site");
    assert_eq!(site.visit(Some(&admin), &back(&service, &q["state"])).await.1, "/w/1/tools?connexion=ok");
    assert_eq!(service.0.lock().unwrap().basic[0], "Basic bW9uLXNpdGU6bW9uJTNBc2VjcmV0");
    // La reconnexion réutilise l'identifiant enregistré.
    assert_eq!(begin(&site, &service, &admin, json!({"server_id": 1})).await["client_id"], "mon-site");
}
