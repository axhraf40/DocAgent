//! Site de test, avec un faux assistant qui compte ses appels.
#![allow(dead_code)]
use std::sync::{Arc, Mutex, atomic::{AtomicUsize, Ordering}};

use axum::{Json, Router, body::Body, http::Request, routing::post};
use docagent_site::{App, build, config::Config, db::now};
use rusqlite::params;
use serde_json::{Value, json};
use tower::ServiceExt;

pub struct Site { pub app: App, router: Router, pub calls: Arc<AtomicUsize>, pub reply: Arc<Mutex<Value>>, _dir: tempfile::TempDir }
#[derive(Clone)]
pub struct Person { pub id: i64, session: String }

impl Site {
    pub async fn new() -> Self {
        let (calls, reply) = (Arc::new(AtomicUsize::new(0)), Arc::new(Mutex::new(Value::Null)));
        let (c, r) = (calls.clone(), reply.clone());
        let worker = Router::new().route("/complete", post(move || async move { c.fetch_add(1, Ordering::SeqCst); Json(json!({"text": "", "json": *r.lock().unwrap(), "models": ["faux"]})) }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, worker).await.unwrap() });
        let dir = tempfile::tempdir().unwrap();
        let app = App::new(Config { host: "127.0.0.1".into(), port: 0, data_dir: dir.path().into(), allowed_hosts: vec!["localhost".into()], google_client_id: String::new(), https: false,
                                    worker_command: None, worker_url: format!("http://{address}"), worker_key: "cle-de-test".into() }).unwrap();
        Site { router: build(app.clone()), app, calls, reply, _dir: dir }
    }

    /// Le premier compte créé est l'administrateur.
    pub fn person(&self, name: &str) -> Person {
        let id = self.app.db.insert("INSERT INTO users (name, email, provider, created_at) VALUES (?1, ?1 || '@exemple.fr', 'local', 0)", [name]).unwrap();
        let user = self.app.db.one("SELECT * FROM users WHERE id = ?", [id], docagent_site::accounts::read_user).unwrap().unwrap();
        Person { id, session: self.app.accounts.open_session(&user, "").unwrap() }
    }

    pub fn space(&self, members: &[(&Person, &str)]) -> i64 {
        let ws = self.app.db.insert("INSERT INTO workspaces (name, created_at, updated_at) VALUES ('Espace', 0, 0)", []).unwrap();
        for (p, role) in members { self.app.db.run("INSERT INTO members VALUES (?, ?, ?, 0)", params![ws, p.id, role]).unwrap(); }
        ws
    }

    pub fn chat(&self, p: &Person, ws: i64) -> i64 {
        let id = self.app.db.insert("INSERT INTO conversations (user_id, title, updated_at) VALUES (?, 'Titre', 0)", [p.id]).unwrap();
        self.app.db.run("INSERT INTO conversation_info (conversation_id, workspace_id, created_at) VALUES (?, ?, 0)", [id, ws]).unwrap();
        id
    }
    pub fn turn(&self, chat: i64, question: &str) -> i64 {
        self.app.db.insert("INSERT INTO turns (conversation_id, created_at, mode, question, answer, details) VALUES (?, ?, 'multimodal', ?, 'Réponse [S1].', '{}')", params![chat, now(), question]).unwrap()
    }

    pub async fn raw(&self, who: Option<&Person>, method: &str, path: &str, kind: &str, body: Vec<u8>) -> (u16, Vec<u8>) {
        let mut request = Request::builder().method(method).uri(format!("/api/v1{path}")).header("host", "localhost").header("sec-fetch-site", "same-origin").header("content-type", kind);
        if let Some(p) = who { request = request.header("cookie", format!("docagent_session={}", p.session)); }
        let response = self.router.clone().oneshot(request.body(Body::from(body)).unwrap()).await.unwrap();
        (response.status().as_u16(), axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap().to_vec())
    }
    pub async fn call(&self, who: &Person, method: &str, path: &str, body: Value) -> (u16, Value) {
        let body = if body.is_null() { vec![] } else { body.to_string().into_bytes() };
        let (status, bytes) = self.raw(Some(who), method, path, "application/json", body).await;
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }
    pub async fn get(&self, who: &Person, path: &str) -> (u16, Value) { self.call(who, "GET", path, Value::Null).await }
    pub async fn upload(&self, who: &Person, ws: i64, name: &str, data: &[u8]) -> (u16, Value) {
        let mut body = format!("--limite\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: application/octet-stream\r\n\r\n").into_bytes();
        body.extend_from_slice(data);
        body.extend_from_slice(b"\r\n--limite--\r\n");
        let (status, bytes) = self.raw(Some(who), "POST", &format!("/workspaces/{ws}/skills/import"), "multipart/form-data; boundary=limite", body).await;
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }
}

pub fn skill(name: &str, scope: &str) -> Value {
    json!({"name": name, "description": "Range les effets indésirables par fréquence. À utiliser quand on demande un tri des effets.", "body": "1. Classe par fréquence.\n2. N'invente aucun chiffre.", "scope": scope, "source": "manual"})
}
