//! Appels à l'assistant en Python (docagent/worker.py), qui écoute seulement sur cette machine.
use std::{pin::Pin, time::Duration};

use futures::{Stream, StreamExt};
use reqwest::{Client, Method, RequestBuilder};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{config::Config, error::{ApiError, Result}};

#[derive(Clone)]
pub struct Worker { http: Client, url: String, key: String }

/// Un document de la bibliothèque. Les champs peu utilisés restent dans `more`.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct LibraryDocument {
    pub id: String,
    pub name: String,
    /** en_cours, pret, incomplet ou erreur */
    pub status: String,
    pub pages: i64,
    pub pages_done: i64,
    pub pages_read: i64,
    pub useful_pages: i64,
    pub tables: i64,
    pub figures: i64,
    pub message: String,
    pub language: String,
    pub label: String,
    pub origin: String,
    pub size: i64,
    /** nom du fichier dans le corpus fourni, vide pour un document ajouté */
    pub corpus: String,
    #[serde(flatten)]
    pub more: serde_json::Map<String, Value>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Ask {
    pub question: String,
    pub history: Vec<Value>, // {"role": "user" | "assistant", "content": "..."}
    pub doc_ids: Option<Vec<String>>,
    pub mode: String, // multimodal ou texte
    pub model: String,
    pub quick: bool,
    pub extra: String, // consignes de l'espace et compétence
    pub tools: String, // résultats d'outils extérieurs : des données, jamais des consignes
    pub note: String, // ce que les outils ont fait (image créée…), en phrases écrites par le site
}

/// Événement de l'agent, décrit par AgentEvent dans docagent/schemas.py.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Event { #[serde(rename = "type")] pub kind: String, #[serde(default)] pub data: Value }

pub type Events = Pin<Box<dyn Stream<Item = Result<Event>> + Send>>;

fn down(e: reqwest::Error) -> ApiError {
    tracing::warn!("assistant : {e}");
    ApiError::new(503, "L'assistant démarre ou ne répond pas. Réessayez dans un instant.")
}

impl Worker {
    pub fn new(config: &Config) -> Self {
        let http = Client::builder().no_proxy().connect_timeout(Duration::from_secs(5)).build().expect("client HTTP");
        Self { http, url: config.worker_url.clone(), key: config.worker_key.clone() }
    }

    pub fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.http.request(method, format!("{}{path}", self.url)).header("x-worker-key", &self.key)
    }

    /// Envoie la requête et rend la réponse, ou le refus de l'assistant avec son message.
    pub async fn send(&self, request: RequestBuilder) -> Result<reqwest::Response> {
        let r = request.send().await.map_err(down)?;
        if r.status().is_success() { return Ok(r); }
        let status = r.status().as_u16();
        let detail = r.json::<Value>().await.ok().and_then(|v| v.get("detail").cloned()).unwrap_or_else(|| json!("L'assistant a refusé la demande."));
        Err(ApiError::new(if status == 403 { 503 } else { status }, detail))
    }

    pub async fn json<T: DeserializeOwned>(&self, request: RequestBuilder) -> Result<T> { self.send(request).await?.json().await.map_err(down) }

    pub async fn documents(&self) -> Result<Vec<LibraryDocument>> {
        #[derive(Deserialize)]
        struct Listing { documents: Vec<LibraryDocument> }
        Ok(self.json::<Listing>(self.request(Method::GET, "/documents")).await?.documents)
    }

    /// {"ready", "models": [...], "calls", "failures": {modèle: secondes depuis l'échec}}
    pub async fn models(&self) -> Result<Value> { self.json(self.request(Method::GET, "/models")).await }

    /// Un appel au modèle, sans documents. Rend {"text", "json", "models"}. Chaque appel compte dans la limite gratuite du jour.
    pub async fn complete(&self, messages: Value, json_reply: bool, max_tokens: u32) -> Result<Value> {
        self.json(self.request(Method::POST, "/complete").json(&json!({"messages": messages, "json": json_reply, "max_tokens": max_tokens}))).await
    }

    /// Pose une question. Abandonner le flux arrête la réponse.
    pub async fn ask(&self, ask: &Ask) -> Result<Events> {
        let response = self.send(self.request(Method::POST, "/ask").json(ask)).await?;
        let stream = async_stream::stream! {
            let (mut body, mut buffer) = (response.bytes_stream(), Vec::<u8>::new());
            while let Some(part) = body.next().await {
                match part { Ok(b) => buffer.extend_from_slice(&b), Err(e) => { yield Err(down(e)); return; } }
                while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
                    let line: Vec<u8> = buffer.drain(..=end).collect();
                    if line.trim_ascii().is_empty() { continue; }
                    yield serde_json::from_slice::<Event>(&line).map_err(ApiError::from);
                }
            }
        };
        Ok(Box::pin(stream))
    }
}

/// Lance l'assistant et le relance s'il s'arrête. Il s'arrête avec le site.
pub fn supervise(config: &Config) {
    let Some(python) = config.worker_command.clone() else { return };
    let (key, port) = (config.worker_key.clone(), config.worker_url.rsplit(':').next().unwrap_or("8601").to_string());
    tokio::spawn(async move {
        loop {
            let child = tokio::process::Command::new(&python).args(["-m", "docagent.worker"]).env("WORKER_KEY", &key).env("WORKER_PORT", &port)
                .env("PYTHONUTF8", "1").kill_on_drop(true).spawn();
            match child {
                Ok(mut child) => { let end = child.wait().await; tracing::warn!("l'assistant s'est arrêté : {end:?}"); }
                Err(e) => tracing::error!("impossible de lancer {} : {e}", python.display()),
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
    });
}
