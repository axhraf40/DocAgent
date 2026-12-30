//! Faux assistant et faux navigateur pour les tests de documents.rs, compare.rs et research.rs. Aucun appel à un vrai modèle.
#![allow(dead_code)]
use std::{collections::VecDeque, path::PathBuf, sync::{Arc, Mutex}, time::Duration};

use axum::{Json, Router, body::{Body, Bytes}, extract::{Path, Query, Request, State}, http::{HeaderMap, StatusCode}, middleware::{self, Next}, response::{IntoResponse, Response}, routing::{get, post}};
use docagent_site::{App, accounts::User, build, config::Config};
use futures::StreamExt;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

pub const KEY: &str = "cle-de-test-0123456789";

#[derive(Default)]
pub struct Fake {
    pub documents: Vec<Value>,
    /// Requêtes reçues : « POST /ask », et corps des questions.
    pub log: Vec<String>,
    pub asked: Vec<Value>,
    pub completed: Vec<Value>,
    /// Réponses de /complete, dans l'ordre. Une chaîne qui commence par « ! » est une panne.
    pub replies: VecDeque<Value>,
    /// Questions dont la première réponse échoue.
    pub broken: Vec<String>,
}
type Shared = Arc<Mutex<Fake>>;

/// Document de la bibliothèque, tel que le décrit docagent/worker.py.
pub fn document(id: &str, name: &str, status: &str, pages: i64, done: i64, read: i64) -> Value {
    json!({"id": id, "name": name, "status": status, "pages": pages, "pages_done": done, "pages_read": read, "useful_pages": pages, "tables": 1, "figures": 2, "message": "",
           "language": "français", "label": name.rsplit_once('.').unwrap().0, "origin": "", "size": 10, "corpus": "", "title": "", "publisher": "", "date": "", "url": "", "note": "", "reference_from": ""})
}

fn missing(what: &str) -> Response { (StatusCode::NOT_FOUND, Json(json!({"detail": format!("{what} introuvable.")}))).into_response() }

async fn add(State(s): State<Shared>, Query(q): Query<std::collections::HashMap<String, String>>, data: Bytes) -> Response {
    if data.starts_with(b"abime") { return (StatusCode::BAD_REQUEST, Json(json!({"detail": "Ce fichier est endommagé ou illisible."}))).into_response(); }
    let id = hex::encode(Sha256::digest(&data))[..16].to_string();
    let mut s = s.lock().unwrap();
    if !s.documents.iter().any(|d| d["id"] == id.as_str()) { s.documents.push(document(&id, &q["name"], "en_cours", 0, 0, 0)); }
    Json(s.documents.iter().find(|d| d["id"] == id.as_str()).unwrap().clone()).into_response()
}

fn page_of(n: i64) -> Value {
    json!({"doc_id": "x", "doc_name": "x", "page": n, "text": format!("Texte de la page {n}."), "visual_text": if n == 1 { "**Seuils** (tableau)\n\n| a | b |" } else { "" },
           "reading": if n == 1 { json!({"summary": "Résumé", "text": "", "elements": []}) } else { Value::Null }})
}

fn source(n: i64, doc: &str, page: i64) -> Value { json!({"n": n, "doc_id": doc, "doc_name": "Guide", "page": page, "image_path": "/secret/disque.jpg", "summary": "", "kinds": []}) }

/// « lente » attend sans fin après la première recherche, « vide » ne trouve rien, « autre » cite une page de plus.
async fn ask(State(s): State<Shared>, Json(body): Json<Value>) -> Response {
    let question = body["question"].as_str().unwrap_or("").to_string();
    let doc = body["doc_ids"][0].as_str().unwrap_or("").to_string();
    let fails = {
        let mut s = s.lock().unwrap();
        s.asked.push(body.clone());
        let at = s.broken.iter().position(|q| *q == question);
        at.map(|i| s.broken.remove(i)).is_some()
    };
    let event = |kind: &str, data: Value| Bytes::from(format!("{}\n", json!({"type": kind, "data": data})));
    let stream = async_stream::stream! {
        if fails { yield event("error", json!({"message": "Limite gratuite atteinte."})); yield event("done", json!({"seconds": 1.0, "calls": 1, "models": []})); return; }
        yield Bytes::from("\n"); // signe de vie
        yield event("plan", json!({"queries": [question], "scope": "document"}));
        yield event("search", json!({"round": 1, "query": question, "pages": 2}));
        if question.contains("lente") { std::future::pending::<()>().await; }
        yield event("review", json!({"kept": 1, "enough": true, "missing": ""}));
        let sources = if question.contains("vide") { json!([]) } else if question.contains("autre") { json!([source(1, &doc, 7), source(2, &doc, 3)]) } else { json!([source(1, &doc, 3)]) };
        yield event("sources", json!({"sources": sources}));
        yield event("token", json!({"text": "Réponse à "}));
        yield event("token", json!({"text": format!("« {question} » {}", if question.contains("autre") { "[S1, S2]." } else { "[S1]." })}));
        yield event("done", json!({"seconds": 1.5, "calls": 3, "models": ["modele-gratuit"]}));
    };
    Body::from_stream(stream.map(Ok::<_, std::io::Error>)).into_response()
}

async fn complete(State(s): State<Shared>, Json(body): Json<Value>) -> Response {
    let mut s = s.lock().unwrap();
    s.completed.push(body.clone());
    let reply = s.replies.pop_front().unwrap_or(json!("Rapport [S1]."));
    match reply.as_str() {
        Some(t) if t.starts_with('!') => (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"detail": &t[1..]}))).into_response(),
        _ => Json(json!({"text": reply.as_str().unwrap_or(""), "json": if body["json"] == true { reply.clone() } else { Value::Null }, "models": ["modele-gratuit"], "calls": 1})).into_response(),
    }
}

async fn resume(State(s): State<Shared>, Path(id): Path<String>) -> Json<Value> {
    s.lock().unwrap().documents.iter_mut().filter(|d| d["id"] == id.as_str()).for_each(|d| d["status"] = "en_cours".into());
    Json(json!({}))
}

async fn remove(State(s): State<Shared>, Path(id): Path<String>) -> Json<Value> {
    s.lock().unwrap().documents.retain(|d| d["id"] != id.as_str());
    Json(json!({}))
}

async fn reference(State(s): State<Shared>, Path(id): Path<String>, Json(body): Json<Value>) -> Response {
    if body["url"].as_str().is_some_and(|u| !u.is_empty() && !u.starts_with("http")) { return (StatusCode::BAD_REQUEST, Json(json!({"detail": "Le lien doit commencer par http:// ou https://"}))).into_response(); }
    for d in s.lock().unwrap().documents.iter_mut().filter(|d| d["id"] == id.as_str()) {
        for name in ["title", "publisher", "date", "url"] { d[name] = body[name].clone(); }
        if body["title"] != "" { d["label"] = body["title"].clone(); }
    }
    Json(json!({})).into_response()
}

async fn guard(State(s): State<Shared>, headers: HeaderMap, request: Request, next: Next) -> Response {
    if headers.get("x-worker-key").is_none_or(|k| k != KEY) { return StatusCode::FORBIDDEN.into_response(); }
    s.lock().unwrap().log.push(format!("{} {}", request.method(), request.uri().path()));
    next.run(request).await
}

fn worker(state: Shared) -> Router {
    Router::new()
        .route("/models", get(|| async { Json(json!({"ready": true, "models": ["modele-gratuit"], "calls": 0, "failures": {}})) }))
        .route("/documents", get(|State(s): State<Shared>| async move { Json(json!({"documents": s.lock().unwrap().documents, "missing_corpus": 0})) }).post(add))
        .route("/documents/{id}", axum::routing::delete(remove)).route("/documents/{id}/resume", post(resume)).route("/documents/{id}/reference", axum::routing::put(reference))
        .route("/documents/{id}/file", get(|| async { ([("content-type", "application/pdf")], "%PDF-") }))
        .route("/documents/{id}/pages", get(|| async { Json(json!({"pages": [page_of(1), page_of(2)]})) }))
        .route("/documents/{id}/pages/{n}", get(|Path((_, n)): Path<(String, i64)>| async move { if n <= 2 { Json(page_of(n)).into_response() } else { missing("Page") } }))
        .route("/documents/{id}/pages/{n}/image", get(|| async { ([("content-type", "image/jpeg")], vec![0xffu8, 0xd8]) }))
        .route("/corpus", post(|State(s): State<Shared>| async move {
            let mut d = document("c0", "fiche-has.pdf", "pret", 4, 4, 4);
            (d["corpus"], d["reference_from"]) = ("fiche-has".into(), "corpus".into());
            let mut s = s.lock().unwrap();
            if !s.documents.iter().any(|d| d["id"] == "c0") { s.documents.push(d); }
            Json(json!({}))
        }))
        .route("/ask", post(ask)).route("/complete", post(complete))
        .layer(middleware::from_fn_with_state(state.clone(), guard)).with_state(state)
}

pub struct Site { pub app: App, pub router: Router, pub fake: Shared, _folder: tempfile::TempDir }

/// Un navigateur : le cookie de session d'une personne, ou rien pour un visiteur.
#[derive(Clone)]
pub struct Browser { pub user: User, cookie: String }

pub async fn site() -> Site {
    let fake: Shared = Default::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let worker_url = format!("http://{}", listener.local_addr().unwrap());
    let service = worker(fake.clone());
    tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
    let folder = tempfile::tempdir().unwrap();
    let app = App::new(Config { host: "127.0.0.1".into(), port: 0, data_dir: PathBuf::from(folder.path()), allowed_hosts: vec!["localhost".into()], google_client_id: String::new(), https: false,
                                worker_command: None, worker_url, worker_key: KEY.into() }).unwrap();
    // Tables de l'historique, créées par chat.rs dans le site complet.
    app.db.connect().unwrap().execute_batch("
        CREATE TABLE IF NOT EXISTS conversations (id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INTEGER NOT NULL, title TEXT NOT NULL, updated_at REAL NOT NULL);
        CREATE TABLE IF NOT EXISTS turns (id INTEGER PRIMARY KEY, conversation_id INTEGER NOT NULL, created_at REAL NOT NULL, mode TEXT NOT NULL, question TEXT NOT NULL, answer TEXT NOT NULL, details TEXT NOT NULL);").unwrap();
    Site { router: build(app.clone()), app, fake, _folder: folder }
}

impl Site {
    /// Le premier compte créé est l'administrateur.
    pub fn account(&self, name: &str) -> Browser {
        let user = self.app.accounts.google(&format!("{name}@exemple.org"), name).unwrap();
        let cookie = format!("docagent_session={}", self.app.accounts.open_session(&user, "").unwrap());
        Browser { user, cookie }
    }
    pub fn visitor(&self) -> Browser { Browser { user: User::guest(), cookie: String::new() } }

    pub fn space(&self, owner: &Browser, members: &[(&Browser, &str)]) -> i64 {
        let ws = self.app.db.insert("INSERT INTO workspaces (name, created_by, created_at, updated_at) VALUES ('Privé', ?, 0, 0)", [owner.user.id]).unwrap();
        for (who, role) in std::iter::once(&(owner, "owner")).chain(members) {
            self.app.db.run("INSERT INTO members VALUES (?, ?, ?, 0)", rusqlite::params![ws, who.user.id, role]).unwrap();
        }
        ws
    }

    pub fn chat(&self, who: &Browser) -> i64 { self.app.db.insert("INSERT INTO conversations (user_id, title, updated_at) VALUES (?, 'Question', 1)", [who.user.id]).unwrap() }

    pub async fn send(&self, who: &Browser, method: &str, path: &str, kind: &str, body: impl Into<Body>) -> Response {
        let request = axum::http::Request::builder().method(method).uri(format!("/api/v1{path}")).header("host", "localhost").header("sec-fetch-site", "same-origin")
            .header("cookie", &who.cookie).header("content-type", kind).body(body.into()).unwrap();
        self.router.clone().oneshot(request).await.unwrap()
    }

    /// Code de réponse et contenu JSON.
    pub async fn call(&self, who: &Browser, method: &str, path: &str, body: Value) -> (u16, Value) {
        let r = self.send(who, method, path, "application/json", if body.is_null() { String::new() } else { body.to_string() }).await;
        let status = r.status().as_u16();
        (status, serde_json::from_slice(&axum::body::to_bytes(r.into_body(), 1 << 24).await.unwrap()).unwrap_or(Value::Null))
    }
    pub async fn get(&self, who: &Browser, path: &str) -> (u16, Value) { self.call(who, "GET", path, Value::Null).await }
    pub async fn post(&self, who: &Browser, path: &str) -> (u16, Value) { self.call(who, "POST", path, Value::Null).await }

    pub async fn upload(&self, who: &Browser, ws: i64, name: &str, data: &[u8], access: &str) -> (u16, Value) {
        let head = format!("--limite\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: application/pdf\r\n\r\n");
        let tail = format!("\r\n--limite\r\nContent-Disposition: form-data; name=\"access\"\r\n\r\n{access}\r\n--limite--\r\n");
        let r = self.send(who, "POST", &format!("/documents/upload/{ws}"), "multipart/form-data; boundary=limite", [head.as_bytes(), data, tail.as_bytes()].concat()).await;
        let status = r.status().as_u16();
        (status, serde_json::from_slice(&axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap()).unwrap_or(Value::Null))
    }
}

/// Lit un flux d'événements au fur et à mesure.
pub struct Events { body: axum::body::BodyDataStream, text: String, pub seen: Vec<(String, Value)> }

impl Events {
    pub fn new(response: Response) -> Self {
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["content-type"], "text/event-stream");
        Events { body: response.into_body().into_data_stream(), text: String::new(), seen: vec![] }
    }

    /// Événement suivant, ou None à la fin du flux. Lu comme le fait frontend/src/v2/stream.ts.
    pub async fn next(&mut self) -> Option<(String, Value)> {
        loop {
            if let Some(end) = self.text.find("\n\n") {
                let block: String = self.text.drain(..end + 2).collect();
                let field = |name: &str| block.lines().find_map(|l| l.strip_prefix(name).map(String::from));
                let Some(name) = field("event: ") else { continue }; // signe de vie
                let event = (name.trim().to_string(), serde_json::from_str(&field("data: ").unwrap()).unwrap());
                self.seen.push(event.clone());
                return Some(event);
            }
            let part = tokio::time::timeout(Duration::from_secs(20), self.body.next()).await.expect("aucun événement en 20 secondes")?;
            self.text += std::str::from_utf8(&part.unwrap()).unwrap();
        }
    }

    /// Avance jusqu'à un événement qui convient.
    pub async fn until(&mut self, name: &str, ok: impl Fn(&Value) -> bool) -> Value {
        while let Some((n, data)) = self.next().await { if n == name && ok(&data) { return data; } }
        panic!("événement {name} absent : {:#?}", self.seen);
    }

    pub async fn rest(&mut self) -> &[(String, Value)] { while self.next().await.is_some() {} &self.seen }
}
