//! Site de test : vraie base temporaire, faux assistant, navigateur qui garde ses cookies. Aucun réseau.
#![allow(dead_code)]
use std::{collections::HashMap, sync::{Arc, Mutex}};

use axum::{Json, Router, body::Body, extract::{Path, State}, http::{Request, StatusCode, header}, response::{IntoResponse, Response}, routing::{delete, get}};
use docagent_site::{App, accounts::User, build, caller::SESSION_COOKIE, config::Config};
use serde_json::{Value, json};
use tower::ServiceExt;

pub const HTTP: &str = "http://localhost:3000";
pub const EMAIL: &str = "lea@example.com";
pub const PASSWORD: &str = "correct-horse";
pub const CLIENT_ID: &str = "123-abc.apps.googleusercontent.com";

/// Faux assistant : une liste de documents, et la suppression, qui peut être mise en panne.
#[derive(Default)]
pub struct Library { pub documents: Vec<(String, String)>, pub broken: bool }

async fn library(State(s): State<Arc<Mutex<Library>>>) -> Json<Value> {
    let documents: Vec<Value> = s.lock().unwrap().documents.iter().map(|(id, status)| json!({"id": id, "name": format!("{id}.pdf"), "status": status, "pages": 1, "pages_done": 1,
        "pages_read": 1, "useful_pages": 1, "tables": 0, "figures": 0, "message": "", "language": "fr", "label": id, "origin": "", "size": 10, "corpus": ""})).collect();
    Json(json!({"documents": documents}))
}

async fn forget(State(s): State<Arc<Mutex<Library>>>, Path(id): Path<String>) -> Response {
    let mut s = s.lock().unwrap();
    if s.broken { return StatusCode::INTERNAL_SERVER_ERROR.into_response(); }
    s.documents.retain(|(d, _)| *d != id);
    Json(json!({})).into_response()
}

pub struct Site { pub app: App, pub library: Arc<Mutex<Library>>, router: Router, https: bool, _data: tempfile::TempDir }

pub async fn listen(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    url
}

pub async fn site_with(google: &str, https: bool) -> Site {
    let library_state: Arc<Mutex<Library>> = Default::default();
    let worker = Router::new().route("/documents", get(library)).route("/documents/{id}", delete(forget))
        .route("/models", get(|| async { Json(json!({"ready": true, "models": ["libre/un:free"], "calls": 0, "failures": {}})) })).with_state(library_state.clone());
    let data = tempfile::tempdir().unwrap();
    let app = App::new(Config {
        host: "127.0.0.1".into(), port: 3000, data_dir: data.path().into(), allowed_hosts: vec!["localhost".into()], google_client_id: google.into(),
        https, worker_command: None, worker_url: listen(worker).await, worker_key: "cle".into() }).unwrap();
    Site { router: build(app.clone()), app, library: library_state, https, _data: data }
}
pub async fn site() -> Site { site_with("", false).await }

impl Site {
    pub fn browser(&self) -> Browser { Browser { router: self.router.clone(), jar: HashMap::new(), agent: "Firefox".into(), bearer: None, https: self.https } }

    /// Compte sans mot de passe, pour ne pas payer le calcul à chaque test. Le premier créé est l'administrateur.
    pub fn user(&self, email: &str) -> User { self.app.accounts.google(email, email.split('@').next().unwrap()).unwrap() }

    pub fn signed_in(&self, user: &User) -> Browser {
        let mut b = self.browser();
        b.jar.insert(SESSION_COOKIE.into(), self.app.accounts.open_session(user, "Firefox").unwrap());
        b
    }

    pub fn set_documents(&self, all: &[(&str, &str)]) { self.library.lock().unwrap().documents = all.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(); }

    pub fn put_document(&self, ws: i64, doc: &str, by: i64, access: &str) {
        self.app.db.run("INSERT INTO workspace_documents (workspace_id, doc_id, uploaded_by, access, created_at, updated_at) VALUES (?, ?, ?, ?, 1, 1)", (ws, doc, by, access)).unwrap();
    }
}

#[derive(Clone)]
pub struct Browser { router: Router, pub jar: HashMap<String, String>, pub agent: String, pub bearer: Option<String>, https: bool }

pub struct Answer { pub status: u16, pub headers: axum::http::HeaderMap, pub text: String }
impl Answer {
    pub fn json(&self) -> Value { serde_json::from_str(&self.text).unwrap_or(Value::Null) }
    pub fn location(&self) -> &str { self.headers.get(header::LOCATION).map_or("", |v| v.to_str().unwrap()) }
    pub fn cookie(&self, name: &str) -> String {
        self.headers.get_all(header::SET_COOKIE).iter().map(|v| v.to_str().unwrap()).find(|c| c.starts_with(&format!("{name}="))).unwrap_or("").into()
    }
    /// Message d'erreur montré dans la page de connexion.
    pub fn alert(&self) -> &str { self.text.split("role=\"alert\">").nth(1).and_then(|t| t.split('<').next()).unwrap_or("") }
}

impl Browser {
    pub fn origin(&self) -> &str { if self.https { "https://localhost" } else { HTTP } }

    /// Envoie la requête telle quelle, avec les cookies, et rend la réponse sans lire son corps.
    pub async fn raw(&mut self, method: &str, path: &str, headers: &[(&str, &str)], body: Body) -> Response {
        let mut r = Request::builder().method(method).uri(path);
        if !headers.iter().any(|(k, _)| *k == "host") { r = r.header("host", self.origin().split("//").nth(1).unwrap()); }
        r = r.header("user-agent", &self.agent);
        if let Some(token) = &self.bearer { r = r.header("authorization", format!("Bearer {token}")); }
        if !self.jar.is_empty() { r = r.header("cookie", self.jar.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ")); }
        for (k, v) in headers { r = r.header(*k, *v); }
        let response = self.router.clone().oneshot(r.body(body).unwrap()).await.unwrap();
        for c in response.headers().get_all(header::SET_COOKIE) {
            let (name, rest) = c.to_str().unwrap().split_once('=').unwrap();
            let value = rest.split(';').next().unwrap();
            if value.is_empty() { self.jar.remove(name); } else { self.jar.insert(name.into(), value.into()); }
        }
        response
    }

    pub async fn send(&mut self, method: &str, path: &str, headers: &[(&str, &str)], body: impl Into<Body>) -> Answer {
        let (parts, body) = self.raw(method, path, headers, body.into()).await.into_parts();
        let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
        Answer { status: parts.status.as_u16(), headers: parts.headers, text: String::from_utf8_lossy(&bytes).into() }
    }

    pub async fn get(&mut self, path: &str) -> Answer { self.send("GET", path, &[], "").await }

    /// Requête de l'interface vers /api/v1, avec l'origine du site.
    pub async fn api(&mut self, method: &str, path: &str, body: Value) -> Answer {
        let origin = self.origin().to_string();
        let body = if body.is_null() { String::new() } else { body.to_string() };
        self.send(method, &format!("/api/v1{path}"), &[("origin", &origin), ("content-type", "application/json")], body).await
    }

    pub async fn form(&mut self, path: &str, fields: &[(&str, &str)]) -> Answer {
        let origin = self.origin().to_string();
        let body = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(fields).finish();
        self.send("POST", path, &[("origin", &origin), ("content-type", "application/x-www-form-urlencoded")], body).await
    }

    pub async fn sign_up(&mut self, email: &str) -> Answer { self.form("/signup", &[("name", "Léa"), ("email", email), ("password", PASSWORD)]).await }
    pub async fn sign_in(&mut self, email: &str, password: &str) -> Answer { self.form("/login", &[("email", email), ("password", password)]).await }
}
