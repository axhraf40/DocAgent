//! Site complet devant un faux assistant, qui joue une réponse écrite d'avance selon la question.
#![allow(dead_code)]
use std::{sync::{Arc, Mutex, atomic::{AtomicI64, Ordering}}, time::Duration};

use axum::{Json, Router, body::Body, extract::{Path, State}, http::{Request, StatusCode}, response::{IntoResponse, Response}, routing::{get, post}};
use docagent_site::{App, accounts::User, build, config::Config};
use futures::StreamExt;
use serde_json::{Value, json};
use tower::ServiceExt;

pub const PAGE_TEXT: &str = "Diagnostic du diabète de type 2 😀.\nLe diabète est défini par une glycémie à jeun supérieure ou égale à 1,26 g/l à deux reprises.\nUne dose de 1 200 mg par jour est possible.";

#[derive(Default)]
pub struct Fake { pub asked: Mutex<Vec<Value>>, pub open: AtomicI64, pub calls: AtomicI64, pub documents: Mutex<Vec<Value>> }

pub fn document(id: &str, label: &str, corpus: &str, done: i64) -> Value {
    json!({"id": id, "name": format!("{id}.pdf"), "status": if done == 6 { "pret" } else { "en_cours" }, "pages": 6, "pages_done": done, "pages_read": done, "useful_pages": 6, "tables": 1, "figures": 0,
           "message": "", "language": "français", "label": label, "origin": "HAS", "size": 10, "corpus": corpus, "title": label})
}

async fn page(Path((id, n)): Path<(String, i64)>) -> Response {
    let title = match n { 2 => "Tableau 1. Seuils de glycémie pour le diagnostic", 3 => "Classes thérapeutiques selon le débit rénal", _ => "" };
    let elements = if title.is_empty() { json!([]) } else { json!([{"kind": "tableau", "title": title, "content": "| Mesure | Seuil |\n|---|---|\n| Glycémie à jeun | 1,26 g/l |\n| Glycémie 2 h | 2 g/l |"}]) };
    if id == "disparu" { return StatusCode::NOT_FOUND.into_response(); }
    Json(json!({"doc_id": id, "page": n, "text": PAGE_TEXT, "reading": {"summary": "Résumé", "text": "", "elements": elements}})).into_response()
}

pub fn sources(doc: &str) -> Value { json!({"sources": [{"n": 1, "doc_id": doc, "doc_name": "Guide diabète", "page": 2, "image_path": "/secret/2.jpg", "summary": "Seuils", "kinds": ["tableau"]}]}) }

async fn ask(State(fake): State<Arc<Fake>>, Json(body): Json<Value>) -> Response {
    let question = body["question"].as_str().unwrap_or("").to_string();
    fake.asked.lock().unwrap().push(body);
    if question.contains("refus") { return (StatusCode::SERVICE_UNAVAILABLE, Json(json!({"detail": "Assistant occupé."}))).into_response(); }
    let event = |kind: &str, data: Value| json!({"type": kind, "data": data});
    let mut events = vec![event("plan", json!({"queries": ["seuil glycémie"], "scope": "document"})), event("search", json!({"round": 1, "query": "seuil glycémie", "pages": 4})),
                          event("review", json!({"kept": 1, "enough": true, "missing": ""})), event("sources", sources("doc1"))];
    let done = event("done", json!({"seconds": 2.5, "calls": 4, "models": ["google/gemma-4-31b-it:free"]}));
    if question.contains("lente") {
        events.extend([event("token", json!({"text": "Début de réponse [S"})), event("token", json!({"text": "1]. Suite"})), Value::Null]);
    } else if question.contains("muette") {
        events = vec![Value::Null];
    } else if question.contains("panne") {
        events = vec![event("error", json!({"message": "Tous les modèles gratuits sont occupés."})), done];
    } else if question.contains("coupée") {
        events.push(event("token", json!({"text": "Début"})));
    } else if question.contains("introuvable") {
        events.extend([event("token", json!({"text": "Je n'ai pas trouvé la réponse."})), done]);
    } else {
        events.extend([event("token", json!({"text": "Le seuil est de 1,2"})), event("token", json!({"text": " g/l [S1"})), event("token", json!({"text": "]."}))]);
        if question.contains("corrigée") {
            events.extend([event("verify", json!({"ok": false, "problem": "La page dit 1,26 g/l."})), event("revise", json!({})), event("token", json!({"text": "👉 Le seuil est de 1,26 g/l [S1, S9]."}))]);
        } else { events.push(event("verify", json!({"ok": if question.contains("sans contrôle") { Value::Null } else { json!(true) }, "problem": ""}))); }
        events.push(done);
    }
    struct Open(Arc<Fake>);
    impl Drop for Open { fn drop(&mut self) { self.0.open.fetch_sub(1, Ordering::SeqCst); } }
    fake.open.fetch_add(1, Ordering::SeqCst);
    let open = Open(fake);
    let lines = async_stream::stream! {
        let _open = open;
        for e in events {
            // Null : la réponse reste en cours jusqu'à ce que le site ferme la connexion.
            if e.is_null() { loop { tokio::time::sleep(Duration::from_millis(20)).await; yield Ok::<_, std::io::Error>("\n".to_string()); } }
            yield Ok(format!("{e}\n"));
        }
    };
    Body::from_stream(lines).into_response()
}

pub struct Site { pub app: App, pub fake: Arc<Fake>, pub folder: tempfile::TempDir }

pub async fn site() -> Site { site_in(tempfile::tempdir().unwrap()).await }

pub async fn site_in(folder: tempfile::TempDir) -> Site {
    let fake = Arc::new(Fake::default());
    *fake.documents.lock().unwrap() = vec![document("doc1", "Guide diabète", "", 6), document("doc2", "Fiche tension", "has-2016-hta-fiche-memo", 6)];
    let router = Router::new().route("/ask", post(ask)).route("/documents/{id}/pages/{n}", get(page))
        .route("/documents", get(|State(f): State<Arc<Fake>>| async move { Json(json!({"documents": *f.documents.lock().unwrap(), "missing_corpus": 0})) }))
        .route("/models", get(|State(f): State<Arc<Fake>>| async move { Json(json!({"ready": true, "models": ["google/gemma-4-31b-it:free", "nvidia:nvidia/nemotron-3.5-super-vl-120b-a12b"],
            "calls": f.calls.load(Ordering::SeqCst), "failures": {"google/gemma-4-31b-it:free": 12}})) }))
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let app = App::new(Config { host: "127.0.0.1".into(), port: 0, data_dir: folder.path().into(), allowed_hosts: vec!["localhost".into()], google_client_id: String::new(), https: false,
                                worker_command: None, worker_url: url, worker_key: "clé".chars().map(|_| 'x').collect() }).unwrap();
    Site { app, fake, folder }
}

impl Site {
    /// Compte et cookie de session. Le premier créé est l'administrateur.
    pub fn account(&self, name: &str) -> (User, String) {
        let user = self.app.accounts.google(&format!("{name}@example.org"), name).unwrap();
        let cookie = format!("docagent_session={}", self.app.accounts.open_session(&user, "").unwrap());
        (user, cookie)
    }

    pub async fn send(&self, cookie: &str, method: &str, path: &str, body: Value) -> Response {
        let request = Request::builder().method(method).uri(format!("/api/v1{path}")).header("host", "localhost").header("origin", "http://localhost")
            .header("cookie", cookie).header("content-type", "application/json").body(if body.is_null() { Body::empty() } else { Body::from(body.to_string()) }).unwrap();
        build(self.app.clone()).oneshot(request).await.unwrap()
    }

    pub async fn call(&self, cookie: &str, method: &str, path: &str, body: Value) -> (u16, Value) {
        let r = self.send(cookie, method, path, body).await;
        let status = r.status().as_u16();
        let bytes = axum::body::to_bytes(r.into_body(), 10_000_000).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    pub async fn get(&self, cookie: &str, path: &str) -> Value {
        let (status, body) = self.call(cookie, "GET", path, Value::Null).await;
        assert_eq!(status, 200, "{path} : {body}");
        body
    }

    /// Pose une question et rend tous les événements.
    pub async fn ask(&self, cookie: &str, ws: i64, mut body: Value) -> Vec<(String, Value)> {
        if body["chat_id"].is_null() { body["new_chat"] = true.into(); }
        let r = self.send(cookie, "POST", &format!("/rag/chat/{ws}/stream"), body).await;
        assert_eq!(r.status(), 200);
        let bytes = axum::body::to_bytes(r.into_body(), 10_000_000).await.unwrap();
        events(std::str::from_utf8(&bytes).unwrap())
    }

    /// Lit une réponse jusqu'à ce qu'elle contienne ce texte, sans la fermer.
    pub async fn ask_until(&self, cookie: &str, body: Value, text: &str) -> (axum::body::BodyDataStream, String) {
        let r = self.send(cookie, "POST", "/rag/chat/1/stream", body).await;
        assert_eq!(r.status(), 200);
        let (mut stream, mut read) = (r.into_body().into_data_stream(), String::new());
        while !read.contains(text) { read += std::str::from_utf8(&stream.next().await.expect("fin du flux").unwrap()).unwrap(); }
        (stream, read)
    }

    pub async fn until(&self, what: &str, test: impl Fn(&Site) -> bool) {
        for _ in 0..200 { if test(self) { return; } tokio::time::sleep(Duration::from_millis(20)).await; }
        panic!("jamais arrivé : {what}");
    }

    pub fn statuses(&self) -> Vec<String> { self.app.db.all("SELECT json_extract(details, '$.status') FROM turns ORDER BY id", [], |r| r.get(0)).unwrap() }
}

/// Lit le flux comme stream.ts : lignes « event:  » puis « data:  ».
pub fn events(text: &str) -> Vec<(String, Value)> {
    let (mut name, mut out) = (String::new(), vec![]);
    for line in text.split('\n') {
        if let Some(n) = line.strip_prefix("event: ") { name = n.trim().into(); }
        else if let Some(d) = line.strip_prefix("data: ") { out.push((name.clone(), serde_json::from_str(d).unwrap())); }
    }
    out
}

pub fn named<'a>(events: &'a [(String, Value)], name: &str) -> Vec<&'a Value> { events.iter().filter(|(n, _)| n == name).map(|(_, d)| d).collect() }

/// answer.slice(start, end) de JavaScript.
pub fn slice(text: &str, start: &Value, end: &Value) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    String::from_utf16(&units[start.as_u64().unwrap() as usize..end.as_u64().unwrap() as usize]).unwrap()
}
