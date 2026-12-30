//! Conversations et réponses en direct. Mêmes tables et même JSON que docagent/history.py : les anciennes conversations restent lisibles.
use std::{collections::{HashMap, HashSet}, convert::Infallible, sync::LazyLock, time::Instant};

use axum::{Json, Router, body::Body, extract::{Path, Query}, http::HeaderValue, response::{IntoResponse, Response, Sse, sse::{Event as Sent, KeepAlive}}, routing::{delete, get, patch, post}};
use futures::StreamExt;
use regex::Regex;
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{broadcast, mpsc::unbounded_channel};
use tokio_stream::wrappers::UnboundedReceiverStream;

use crate::{App, caller::{Anyone, DocRef, Member, Role}, db::{iso, now, parsed}, error::{ApiError, Result}, mcp, provenance, research, skills,
            text::{clip, plain}, usage, worker::{Ask, Event}};

const MAX_QUESTION: usize = 4000;
const MAX_EXTRA: usize = 12_000;
const MIN_NATIVE_TEXT: usize = 800; // en dessous, la page n'a pas de couche texte (docagent/ingestion.py)

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS conversations (id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INTEGER NOT NULL, title TEXT NOT NULL, updated_at REAL NOT NULL);
CREATE INDEX IF NOT EXISTS conversations_by_user ON conversations (user_id, updated_at);
CREATE TABLE IF NOT EXISTS turns (id INTEGER PRIMARY KEY, conversation_id INTEGER NOT NULL REFERENCES conversations (id) ON DELETE CASCADE,
  created_at REAL NOT NULL, mode TEXT NOT NULL, question TEXT NOT NULL, answer TEXT NOT NULL, details TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS turns_by_conversation ON turns (conversation_id);
CREATE TABLE IF NOT EXISTS transfers (old_user INTEGER PRIMARY KEY, new_user INTEGER NOT NULL);
-- Ajouts du nouveau site, à part pour ne pas toucher aux anciennes tables. Sans ligne ici, une conversation est dans l'espace 1.
CREATE TABLE IF NOT EXISTS conversation_info (conversation_id INTEGER PRIMARY KEY REFERENCES conversations (id) ON DELETE CASCADE,
  workspace_id INTEGER NOT NULL, created_at REAL NOT NULL, renamed INTEGER NOT NULL DEFAULT 0, hidden INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS source_ratings (turn_id INTEGER NOT NULL REFERENCES turns (id) ON DELETE CASCADE, source TEXT NOT NULL,
  rating TEXT NOT NULL, PRIMARY KEY (turn_id, source));
CREATE TRIGGER IF NOT EXISTS conversations_of_workspace AFTER DELETE ON workspaces BEGIN
  DELETE FROM conversations WHERE id IN (SELECT conversation_id FROM conversation_info WHERE workspace_id = OLD.id); END;
-- Au démarrage, aucune réponse n'est en cours : une conversation vide ne sert plus.
DELETE FROM conversations WHERE id NOT IN (SELECT conversation_id FROM turns);
";

pub fn routes() -> Router<App> {
    Router::new().route("/models", get(models)).route("/rag/chat/{ws}/chats", get(list))
        .route("/rag/chat/{ws}/chats/{chat}", patch(rename).merge(delete(remove))).route("/rag/chat/{ws}/history", get(history).delete(clear))
        .route("/rag/chat/{ws}/rate", post(rate)).route("/rag/chat/{ws}/stream", post(stream))
}

/// Un échange terminé, à ajouter à une conversation. Mêmes champs que Turn dans docagent/ui/jobs.py.
#[derive(Clone, Debug, Default)]
pub struct Turn {
    pub question: String,
    pub answer: String,
    pub mode: String, // multimodal ou texte
    pub status: String, // termine, arrete ou erreur
    pub sources: Vec<Value>, // Source de docagent/schemas.py
    pub steps: Vec<Value>, // AgentEvent
    pub model: String,
    pub models: Vec<String>,
    pub seconds: f64,
    pub calls: i64,
    /// Ce que l'interface relit : message_id, error, doc_ids, agent_steps (étapes affichées), research, usage.
    pub extra: Value,
}

// ---------- modèles ----------

/// « google/gemma-4-31b-it:free » devient « Gemma 4 31B ».
pub fn model_name(model: &str) -> String {
    static SIZE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+b$").unwrap());
    static ACTIVE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^a\d+b$").unwrap());
    let last = model.trim_start_matches("nvidia:").trim_start_matches("gemini:").rsplit('/').next().unwrap_or(model);
    let words: Vec<&str> = last.split(':').next().unwrap_or(last).split('-').collect();
    let sized = words.iter().any(|w| ["nano", "mini", "small", "medium", "large", "super", "ultra"].contains(w));
    let kept: Vec<String> = words.into_iter().filter(|w| !["it", "instruct", "reasoning"].contains(w) && !ACTIVE.is_match(w) && !(SIZE.is_match(w) && sized))
        .map(|w| if SIZE.is_match(w) || ["vl", "gpt", "oss"].contains(&w) { w.to_uppercase() } else { let mut c = w.chars(); c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect()) }).collect();
    if kept.is_empty() { model.into() } else { kept.join(" ") }
}

async fn models(who: Anyone) -> Result<Json<Value>> {
    let found = who.app.worker.models().await?;
    let list: Vec<Value> = found["models"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|id| {
        let service = if id.starts_with("nvidia:") { "NVIDIA" } else if id.starts_with("gemini:") { "Google" } else { "OpenRouter" };
        json!({"id": id, "label": format!("{} ({service})", model_name(id)), "failed_seconds": found["failures"][id].as_i64()})
    }).collect();
    Ok(Json(json!({"ready": found["ready"], "models": list})))
}

/// Modèle choisi pour l'espace par son propriétaire, vide pour l'ordre habituel.
pub fn workspace_model(app: &App, ws: i64) -> Result<String> {
    let settings: String = app.db.one("SELECT settings FROM workspaces WHERE id = ?", [ws], |r| r.get(0))?.unwrap_or_default();
    Ok(parsed(&settings)["chat_model"].as_str().unwrap_or("").to_string())
}

// ---------- conversations ----------

const CHAT: &str = "SELECT c.id, c.title, c.updated_at, COALESCE(i.workspace_id, 1) AS ws, COALESCE(i.renamed, 0) AS renamed, \
    COALESCE(i.created_at, (SELECT MIN(created_at) FROM turns WHERE conversation_id = c.id), c.updated_at) AS created_at \
    FROM conversations c LEFT JOIN conversation_info i ON i.conversation_id = c.id";

fn read_chat(r: &rusqlite::Row) -> rusqlite::Result<Value> {
    Ok(json!({"id": r.get::<_, i64>("id")?, "workspace_id": r.get::<_, i64>("ws")?, "title": r.get::<_, String>("title")?,
              "title_source": if r.get::<_, bool>("renamed")? { "user" } else { "auto" },
              "created_at": iso(r.get("created_at")?), "updated_at": iso(r.get("updated_at")?)}))
}

/// Conversation de cette personne dans cet espace, au format Chat de l'interface. 404 pour celle d'un autre.
pub fn chat(app: &App, user_id: i64, ws: i64, id: i64) -> Result<Value> {
    app.db.one(&format!("{CHAT} WHERE c.id = ? AND c.user_id = ? AND ws = ?"), params![id, user_id, ws], read_chat)?.ok_or_else(|| ApiError::missing("Conversation introuvable."))
}

/// Crée une conversation vide et rend son numéro. Elle disparaît au redémarrage si aucun échange n'y est enregistré.
pub fn new_chat(app: &App, user_id: i64, ws: i64, title: &str) -> Result<i64> {
    let at = now();
    app.db.transaction(|t| {
        t.execute("INSERT INTO conversations (user_id, title, updated_at) VALUES (?, ?, ?)", params![user_id, clip(title, 80), at])?;
        let id = t.last_insert_rowid();
        t.execute("INSERT INTO conversation_info (conversation_id, workspace_id, created_at) VALUES (?, ?, ?)", params![id, ws, at])?;
        Ok(id)
    })
}

/// Donne à un compte les conversations commencées sans compte, et rend la dernière. Une réponse en cours suivra.
pub fn transfer(app: &App, old_user: i64, new_user: i64) -> Result<Option<i64>> {
    app.db.transaction(|t| {
        t.execute("INSERT OR REPLACE INTO transfers VALUES (?, ?)", [old_user, new_user])?;
        t.execute("UPDATE conversations SET user_id = ? WHERE user_id = ?", [new_user, old_user])?;
        Ok(t.query_row("SELECT id FROM conversations WHERE user_id = ? ORDER BY updated_at DESC LIMIT 1", [new_user], |r| r.get(0)).optional()?)
    })
}

/// Ajoute l'échange à la conversation et rend le numéro de l'échange. None si elle a été supprimée entre-temps,
/// ou si l'échange n'est pas gardé : arrêté avant le premier mot.
pub fn save_turn(app: &App, user_id: i64, chat_id: i64, turn: &Turn) -> Result<Option<i64>> {
    if turn.status == "arrete" && turn.answer.is_empty() { return Ok(None); }
    let step = |kind: &str, key: &str| turn.steps.iter().rev().find(|s| s["type"] == kind).map(|s| s["data"][key].clone());
    let last_check = turn.steps.iter().rev().find(|s| s["type"] == "verify" || s["type"] == "revise");
    let problem = last_check.filter(|s| s["data"]["ok"] == false).map_or(json!(""), |s| s["data"]["problem"].clone());
    let details = json!({
        "doc_ids": turn.extra["doc_ids"], "status": turn.status, "error": turn.extra["error"].as_str().unwrap_or(""), "scope": step("plan", "scope").unwrap_or(json!("document")),
        "problem": problem, "seconds": turn.seconds, "calls": turn.calls, "model": turn.model, "models": turn.models,
        "sources": turn.sources, "steps": turn.steps, "extra": turn.extra});
    let at = now();
    app.db.transaction(|t| {
        // Le visiteur s'est peut-être connecté pendant la réponse.
        let user: i64 = t.query_row("SELECT new_user FROM transfers WHERE old_user = ?", [user_id], |r| r.get(0)).optional()?.unwrap_or(user_id);
        if t.execute("UPDATE conversations SET updated_at = ? WHERE id = ? AND user_id = ?", params![at, chat_id, user])? == 0 { return Ok(None); }
        t.execute("UPDATE conversation_info SET hidden = 0 WHERE conversation_id = ?", [chat_id])?;
        t.execute("INSERT INTO turns (conversation_id, created_at, mode, question, answer, details) VALUES (?, ?, ?, ?, ?, ?)",
                  params![chat_id, at, if turn.mode.is_empty() { "multimodal" } else { &turn.mode }, turn.question, turn.answer, details.to_string()])?;
        Ok(Some(t.last_insert_rowid()))
    })
}

#[derive(Deserialize)]
struct Search { q: Option<String> }

/// Les plus récentes d'abord. Avec ?q=, tous les mots cherchés doivent se trouver dans un même échange.
async fn list(who: Anyone, Path(ws): Path<i64>, Query(search): Query<Search>) -> Result<Json<Value>> {
    who.require(ws, Role::Viewer)?;
    let mut sql = format!("{CHAT} WHERE c.user_id = ? AND ws = ? AND COALESCE(i.hidden, 0) = 0");
    let mut args: Vec<rusqlite::types::Value> = vec![who.user.id.into(), ws.into()];
    let words: Vec<String> = plain(search.q.as_deref().unwrap_or("")).split_whitespace().take(10).map(String::from).collect();
    if !words.is_empty() {
        let each = vec!["instr(plain(c.title || ' ' || s.question || ' ' || s.answer), ?) > 0"; words.len()].join(" AND ");
        sql += &format!(" AND EXISTS (SELECT 1 FROM turns s WHERE s.conversation_id = c.id AND {each})");
        args.extend(words.into_iter().map(Into::into));
    }
    let chats = who.app.db.all(&format!("{sql} ORDER BY c.updated_at DESC, c.id DESC"), rusqlite::params_from_iter(args), read_chat)?;
    Ok(Json(json!({"workspace_id": ws, "chats": chats})))
}

#[derive(Deserialize)]
struct Title { title: String }

async fn rename(who: Member, Path((ws, id)): Path<(i64, i64)>, Json(body): Json<Title>) -> Result<Json<Value>> {
    who.require(ws, Role::Viewer)?;
    chat(&who.app, who.user.id, ws, id)?;
    let title = clip(&body.title, 200);
    if title.is_empty() { return Err(ApiError::bad("Le titre ne peut pas être vide.")); }
    who.app.db.transaction(|t| {
        t.execute("UPDATE conversations SET title = ? WHERE id = ? AND user_id = ?", params![title, id, who.user.id])?;
        t.execute("INSERT INTO conversation_info (conversation_id, workspace_id, created_at, renamed) \
                   SELECT ?1, 1, COALESCE(MIN(created_at), ?2), 1 FROM turns WHERE conversation_id = ?1 \
                   ON CONFLICT (conversation_id) DO UPDATE SET renamed = 1", params![id, now()])?;
        Ok(())
    })?;
    Ok(Json(chat(&who.app, who.user.id, ws, id)?))
}

/// Prévient les réponses en cours que leur conversation vient d'être supprimée.
struct Deleted(broadcast::Sender<i64>);
impl Default for Deleted { fn default() -> Self { Deleted(broadcast::channel(64).0) } }

async fn remove(who: Member, Path((ws, id)): Path<(i64, i64)>) -> Result<Json<Value>> {
    who.require(ws, Role::Viewer)?;
    chat(&who.app, who.user.id, ws, id)?;
    who.app.db.run("DELETE FROM conversations WHERE id = ? AND user_id = ?", [id, who.user.id])?;
    let _ = who.app.shared::<Deleted>().0.send(id);
    Ok(Json(json!({"status": "deleted", "chat_id": id})))
}

async fn clear(who: Member, Path(ws): Path<i64>) -> Result<Json<Value>> {
    who.require(ws, Role::Viewer)?;
    let ids = who.app.db.all("DELETE FROM conversations WHERE user_id = ?1 AND id IN (SELECT c.id FROM conversations c LEFT JOIN conversation_info i \
                              ON i.conversation_id = c.id WHERE COALESCE(i.workspace_id, 1) = ?2) RETURNING id", [who.user.id, ws], |r| r.get::<_, i64>(0))?;
    for id in ids { let _ = who.app.shared::<Deleted>().0.send(id); }
    Ok(Json(json!({"status": "cleared", "workspace_id": ws})))
}

// ---------- citations et pages sources ----------

/// L'interface reconnaît une citation à ses quatre caractères : la source 1 s'appelle S001.
fn source_id(n: i64) -> String { format!("S{n:03}") }

static CITATION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\s*S\s?\d+(?:\s*[,;]\s*S?\s?\d+)*\s*\]").unwrap());

/// Remplace les citations de l'agent, [S1] ou [S1, S2], par celles de l'interface, [S001][S002].
pub fn with_citations(text: &str) -> String {
    CITATION.replace_all(text, |c: &regex::Captures| {
        c[0].split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).map(|n| format!("[{}]", source_id(n))).collect::<String>()
    }).into_owned()
}

/// Même chose pour un texte qui arrive par morceaux : le début d'une citation attend sa fin.
#[derive(Default)]
struct Citations { held: String }

impl Citations {
    fn push(&mut self, piece: &str) -> String {
        static OPEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\s*(?:S[S\d\s,;]{0,40})?$").unwrap());
        self.held.push_str(piece);
        let cut = OPEN.find(&self.held).map_or(self.held.len(), |m| m.start());
        let rest = self.held.split_off(cut);
        with_citations(&std::mem::replace(&mut self.held, rest))
    }
    fn end(&mut self) -> String { with_citations(&std::mem::take(&mut self.held)) }
}

type Pages = HashMap<(String, i64), String>;

fn page_of(source: &Value) -> (String, i64) { (source["doc_id"].as_str().unwrap_or("").into(), source["page"].as_i64().unwrap_or(0)) }

/// Contenu d'une page tel que l'assistant l'a lu, ou None s'il ne l'a plus.
pub async fn page_record(app: &App, doc_id: &str, page: i64) -> Option<Value> {
    if doc_id.is_empty() || !doc_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') { return None; }
    app.worker.json(app.worker.request(reqwest::Method::GET, &format!("/documents/{doc_id}/pages/{page}"))).await.ok()
}

/// Texte de la page, puis ses tableaux et ses figures en Markdown.
fn page_text(record: &Value) -> String {
    let (native, reading) = (record["text"].as_str().unwrap_or("").trim(), &record["reading"]);
    let text = if native.chars().count() >= MIN_NATIVE_TEXT { native } else { reading["text"].as_str().map(str::trim).filter(|t| !t.is_empty()).unwrap_or(native) };
    let mut parts = vec![text.to_string()];
    for e in reading["elements"].as_array().into_iter().flatten() {
        let (kind, title) = (e["kind"].as_str().unwrap_or(""), e["title"].as_str().unwrap_or(""));
        parts.push(format!("**{}**\n\n{}", if title.is_empty() { kind } else { title }, e["content"].as_str().unwrap_or("")));
    }
    parts.retain(|p| !p.trim().is_empty());
    parts.join("\n\n").chars().take(30_000).collect()
}

/// Lit une seule fois chaque page citée, quelques-unes à la fois, si cette personne peut encore l'ouvrir.
async fn read_pages(app: &App, docs: &[DocRef], sources: impl Iterator<Item = &Value>) -> Pages {
    let wanted: HashSet<_> = sources.map(page_of).filter(|(doc, _)| docs.iter().any(|d| d.doc_id == *doc)).collect();
    futures::stream::iter(wanted).map(|(doc, page)| async move { page_record(app, &doc, page).await.map(|r| ((doc, page), page_text(&r))) })
        .buffer_unordered(8).filter_map(|x| async { x }).collect().await
}

fn chunk(source: &Value, docs: &[DocRef], pages: &Pages) -> Value {
    let (key, name) = (page_of(source), source["doc_name"].as_str().unwrap_or("Document"));
    let id = docs.iter().find(|d| d.doc_id == key.0).map_or(0, |d| d.id);
    let content = pages.get(&key).cloned().unwrap_or_else(|| if id == 0 && !docs.is_empty() { format!("« {name} » n'est plus disponible.") } else { "Le texte de cette page n'est pas disponible pour le moment.".into() });
    json!({"index": source_id(source["n"].as_i64().unwrap_or(0)), "chunk_id": format!("{}:{}", key.0, key.1), "content": content, "document_id": id, "page_no": key.1,
           "heading_path": [], "score": 0, "source_type": "vector", "url": null, "title": name, "kinds": source["kinds"]})
}

/// Sources de l'agent au format ChatSourceChunk de l'interface, avec le texte de la page.
pub async fn source_chunks(app: &App, ws: i64, sources: &[Value]) -> Result<Vec<Value>> {
    let docs = app.all_documents(ws).await?;
    let pages = read_pages(app, &docs, sources.iter()).await;
    Ok(sources.iter().map(|s| chunk(s, &docs, &pages)).collect())
}

// ---------- étapes affichées ----------

fn plural(n: i64, one: &str, many: &str) -> String { format!("{n} {}", if n > 1 { many } else { one }) }

/// Étape à afficher pour un événement de l'agent : (genre connu de l'interface, phrase).
fn step_of(event: &Value) -> Option<(&'static str, String)> {
    let (data, text) = (&event["data"], |v: &Value| v.as_str().unwrap_or("").to_string());
    Some(match event["type"].as_str()? {
        "plan" => {
            let queries: Vec<String> = data["queries"].as_array().into_iter().flatten().map(|q| format!("« {} »", text(q))).collect();
            if data["scope"] == "outil" { ("retrieving", "Demande traitée par un outil connecté : aucune recherche dans les documents".into()) } else if queries.is_empty() { ("retrieving", "Question sans rapport avec les documents : aucune recherche".into()) } else { ("retrieving", format!("Recherche de {}", queries.join(", "))) }
        }
        "search" => ("retrieving", format!("Lecture de {} pour « {} »", plural(data["pages"].as_i64().unwrap_or(0), "page trouvée", "pages trouvées"), text(&data["query"]))),
        "review" => {
            let (kept, missing) = (plural(data["kept"].as_i64().unwrap_or(0), "page retenue", "pages retenues"), text(&data["missing"]));
            ("review", if data["enough"] == false && !missing.is_empty() { format!("{kept}. Il manque : {missing}") } else { kept })
        }
        "sources" if data["sources"].as_array().is_some_and(|s| !s.is_empty()) => ("generating", "Rédaction de la réponse".into()),
        "verify" if data["ok"] == false => ("verify", format!("Réponse comparée aux pages, point à corriger : {}", text(&data["problem"]))),
        "verify" if data["ok"].is_null() => ("unverified", "Réponse non vérifiée : aucun autre modèle n'a répondu à temps".into()),
        "verify" => ("verify", match data["checker"].as_str().filter(|m| !m.is_empty()) {
            Some(model) => format!("Réponse comparée aux pages par {} : conforme", model_name(model)),
            None => "Réponse comparée aux pages : conforme".into(),
        }),
        "revise" => ("generating", "Réponse réécrite après la vérification".into()),
        _ => return None,
    })
}

/// Étapes d'un échange de l'ancien site, qui n'enregistrait que les événements de l'agent.
fn steps_from(events: &[Value], answered: bool) -> Vec<Value> {
    let mut out: Vec<Value> = events.iter().filter_map(step_of).map(|(step, detail)| json!({"step": step, "detail": detail})).collect();
    if answered {
        let before = events.iter().position(|e| e["type"] == "verify").unwrap_or(out.len()).min(out.len());
        out.insert(before, json!({"step": "generating", "detail": "Rédaction de la réponse"}));
    }
    out
}

// ---------- relecture ----------

/// Un échange lu dans la base.
pub struct Saved { pub id: i64, pub chat_id: i64, pub workspace_id: i64, pub created_at: f64, pub mode: String, pub question: String, pub answer: String, pub details: Value }

const SAVED: &str = "SELECT t.id, t.conversation_id, COALESCE(i.workspace_id, 1), t.created_at, t.mode, t.question, t.answer, t.details FROM turns t \
    JOIN conversations c ON c.id = t.conversation_id LEFT JOIN conversation_info i ON i.conversation_id = c.id";

fn read_saved(r: &rusqlite::Row) -> rusqlite::Result<Saved> {
    Ok(Saved { id: r.get(0)?, chat_id: r.get(1)?, workspace_id: r.get(2)?, created_at: r.get(3)?, mode: r.get(4)?, question: r.get(5)?, answer: r.get(6)?, details: parsed(&r.get::<_, String>(7)?) })
}

impl Saved {
    /// Nom de la réponse dans l'interface, connu dès le début de l'écriture pour les nouveaux échanges.
    pub fn message_id(&self) -> String { self.details["extra"]["message_id"].as_str().map_or_else(|| format!("t{}", self.id), String::from) }
    pub fn sources(&self) -> &[Value] { self.details["sources"].as_array().map_or(&[], Vec::as_slice) }
    fn events(&self) -> &[Value] { self.details["steps"].as_array().map_or(&[], Vec::as_slice) }
}

/// Échanges d'une conversation, dans l'ordre.
pub fn turns(app: &App, user_id: i64, chat_id: i64) -> Result<Vec<Saved>> {
    app.db.all(&format!("{SAVED} WHERE c.id = ? AND c.user_id = ? ORDER BY t.id"), [chat_id, user_id], read_saved)
}

/// Échange dont la réponse porte ce nom, si elle appartient à cette personne.
pub fn find_answer(app: &App, user_id: i64, ws: i64, message_id: &str) -> Result<Saved> {
    let old: Option<i64> = message_id.strip_prefix('t').and_then(|n| n.parse().ok());
    app.db.one(&format!("{SAVED} WHERE c.user_id = ?1 AND COALESCE(i.workspace_id, 1) = ?2 AND (t.id = ?3 AND json_extract(t.details, '$.extra.message_id') IS NULL \
                         OR json_extract(t.details, '$.extra.message_id') = ?4)"), params![user_id, ws, old, message_id], read_saved)?.ok_or_else(|| ApiError::missing("Réponse introuvable."))
}

/// Texte affiché : la réponse, ses citations, et ce que le lecteur doit savoir sur elle.
fn shown_answer(t: &Saved, comparison: bool) -> String {
    let field = |name: &str| t.details[name].as_str().unwrap_or("").to_string();
    let mut text = with_citations(&t.answer);
    if comparison { text = format!("**{}**\n\n{text}", if t.mode == "texte" { "RAG texte seul" } else { "RAG multimodal agentique" }); }
    // Le dernier contrôle n'a pas eu lieu : le lecteur le sait avant de lire la réponse.
    let last = t.details["steps"].as_array().into_iter().flatten().rev().find(|s| s["type"] == "verify" || s["type"] == "revise");
    if last.is_some_and(|s| s["type"] == "verify" && s["data"]["ok"].is_null()) {
        text = format!("> **Réponse non vérifiée.** Aucun autre modèle n'a pu la contrôler. Comparez-la à la page source, surtout pour un tableau ou une figure.\n\n{text}");
    }
    if !field("problem").is_empty() { text += &format!("\n\n> **À contrôler dans la page source :** {}", with_citations(&field("problem"))); }
    match t.details["status"].as_str() {
        Some("arrete") => text += "\n\n*Réponse arrêtée avant la fin.*",
        Some("erreur") => text += &format!("\n\n{}", if field("error").is_empty() { "La réponse a été interrompue.".into() } else { field("error") }),
        _ => {}
    }
    text.trim().to_string()
}

/// Réponse enregistrée, au format PersistedMessage de l'interface.
fn answer_message(t: &Saved, comparison: bool, docs: &[DocRef], pages: &Pages, still_reading: usize) -> Value {
    let (content, details, extra) = (shown_answer(t, comparison), &t.details, &t.details["extra"]);
    let chunks: Vec<Value> = t.sources().iter().map(|s| chunk(s, docs, pages)).collect();
    let mut proof = provenance::trace(&content, &chunks);
    if details["status"] == "erreur" && t.answer.is_empty() {
        let model = details["model"].as_str().filter(|m| !m.is_empty()).map(model_name);
        proof["model_error"] = json!({"message": content, "provider": null, "model": model});
    } else if details["status"] == "termine" {
        let searched: Vec<String> = t.events().iter().filter(|e| e["type"] == "search").filter_map(|e| e["data"]["query"].as_str().map(String::from)).collect();
        if let Some(missing) = provenance::not_found(&content, &chunks, &searched, still_reading) { proof["not_found"] = missing; }
    }
    let mut steps = extra["agent_steps"].as_array().cloned().unwrap_or_else(|| steps_from(t.events(), !t.answer.is_empty() && !chunks.is_empty()));
    if extra["research"].is_object() && !steps.iter().any(|s| s["research"].is_object()) { steps.push(json!({"step": "research", "detail": "Recherche approfondie", "research": extra["research"]})); }
    let seconds = details["seconds"].as_f64().unwrap_or(0.0);
    // Les tokens sont inconnus : à zéro, l'interface masque la ligne qui les compte.
    let usage = if extra["usage"].is_object() { extra["usage"].clone() } else {
        json!({"model": details["models"][0], "provider": null, "billing": "local", "input_tokens": 0, "output_tokens": 0, "latency_ms": (seconds * 1000.0) as i64, "estimated_cost_usd": null})
    };
    json!({"id": 2 * t.id + 1, "message_id": t.message_id(), "role": "assistant", "content": content, "sources": chunks, "related_entities": null, "image_refs": null,
           "agent_steps": steps, "thinking": null, "provenance": proof, "suggestions": null, "usage": usage, "chat_id": t.chat_id, "created_at": iso(t.created_at),
           "mode": t.mode, "status": details["status"], "seconds": seconds, "calls": details["calls"], "model": details["model"], "models": details["models"], "scope": details["scope"]})
}

#[derive(Deserialize)]
struct Which { chat_id: Option<i64> }

async fn history(who: Anyone, Path(ws): Path<i64>, Query(q): Query<Which>) -> Result<Json<Value>> {
    who.require(ws, Role::Viewer)?;
    let (app, user) = (&who.app, who.user.id);
    let Some(id) = (match q.chat_id { Some(id) => Some(id), None => latest(app, user, ws)? }) else { return Ok(Json(json!({"workspace_id": ws, "chat": null, "messages": [], "total": 0}))) };
    let found = chat(app, user, ws, id)?;
    let turns = turns(app, user, id)?;
    // Sans l'assistant, qui démarre peut-être, la conversation reste lisible sans le texte des pages.
    let docs = who.documents(ws).await.unwrap_or_default();
    let (pages, still_reading) = tokio::join!(read_pages(app, &docs, turns.iter().flat_map(Saved::sources)), being_read(app, &docs));
    let comparison = turns.iter().any(|t| t.mode == "texte");
    let mut messages: Vec<Value> = vec![];
    for (i, t) in turns.iter().enumerate() {
        // Les deux réponses d'une comparaison suivent la même question.
        if !comparison || i == 0 || turns[i - 1].question != t.question || turns[i - 1].mode == t.mode {
            messages.push(json!({"id": 2 * t.id, "message_id": format!("q{}", t.id), "role": "user", "content": t.question, "sources": null, "image_refs": null, "agent_steps": null,
                                 "thinking": null, "provenance": null, "suggestions": null, "usage": null, "chat_id": id, "created_at": iso(t.created_at)}));
        }
        messages.push(answer_message(t, comparison, &docs, &pages, still_reading));
    }
    Ok(Json(json!({"workspace_id": ws, "chat": found, "total": messages.len(), "messages": messages})))
}

fn latest(app: &App, user_id: i64, ws: i64) -> Result<Option<i64>> {
    app.db.one("SELECT c.id FROM conversations c LEFT JOIN conversation_info i ON i.conversation_id = c.id WHERE c.user_id = ? AND COALESCE(i.workspace_id, 1) = ? \
                AND COALESCE(i.hidden, 0) = 0 ORDER BY c.updated_at DESC, c.id DESC LIMIT 1", [user_id, ws], |r| r.get(0))
}

async fn being_read(app: &App, docs: &[DocRef]) -> usize {
    let library = app.worker.documents().await.unwrap_or_default();
    library.iter().filter(|l| l.status == "en_cours" && docs.iter().any(|d| d.doc_id == l.id)).count()
}

#[derive(Deserialize)]
struct Rating { message_id: String, source_index: String, rating: String }

async fn rate(who: Anyone, Path(ws): Path<i64>, Json(body): Json<Rating>) -> Result<Json<Value>> {
    who.require(ws, Role::Viewer)?;
    let turn = find_answer(&who.app, who.user.id, ws, &body.message_id)?;
    if !["relevant", "partial", "not_relevant"].contains(&body.rating.as_str()) { return Err(ApiError::bad("Avis inconnu.")); }
    if !turn.sources().iter().any(|s| source_id(s["n"].as_i64().unwrap_or(0)) == body.source_index) { return Err(ApiError::missing("Source introuvable.")); }
    who.app.db.run("INSERT INTO source_ratings VALUES (?1, ?2, ?3) ON CONFLICT DO UPDATE SET rating = ?3", params![turn.id, body.source_index, body.rating])?;
    let ratings: HashMap<String, String> = who.app.db.all("SELECT source, rating FROM source_ratings WHERE turn_id = ?", [turn.id], |r| Ok((r.get(0)?, r.get(1)?)))?.into_iter().collect();
    Ok(Json(json!({"success": true, "message_id": body.message_id, "ratings": ratings})))
}

// ---------- réponse en direct ----------

/// Demande de l'interface. Son champ « history » est ignoré : l'historique vient toujours de la base.
#[derive(Deserialize)]
struct Demand {
    message: String,
    chat_id: Option<i64>,
    #[serde(default)]
    new_chat: bool,
    mode: Option<String>,
    enable_thinking: Option<bool>,
    model: Option<String>,
    document_ids: Option<Vec<i64>>,
}

async fn stream(mut who: Anyone, Path(ws): Path<i64>, Json(body): Json<Demand>) -> Result<Response> {
    who.require(ws, Role::Viewer)?;
    let question = body.message.trim().to_string();
    if question.is_empty() { return Err(ApiError::bad("Écrivez une question.")); }
    if question.chars().count() > MAX_QUESTION { return Err(ApiError::bad(format!("La question est trop longue ({MAX_QUESTION} caractères au plus)."))); }
    let research = body.mode.as_deref() == Some("research");
    if research && who.user.is_guest() { return Err(ApiError::new(401, "Connectez-vous pour lancer une recherche approfondie.")); }
    if let Some(id) = body.chat_id { chat(&who.app, who.user.id, ws, id)?; }

    let docs = who.documents(ws).await?;
    if docs.is_empty() { return Err(ApiError::bad("Ajoutez d'abord un document à cet espace.")); }
    let chosen = body.document_ids.clone().filter(|ids| !ids.is_empty());
    let scope: Vec<String> = match &chosen {
        Some(ids) => ids.iter().map(|id| docs.iter().find(|d| d.id == *id).map(|d| d.doc_id.clone()).ok_or_else(|| ApiError::missing("Document introuvable."))).collect::<Result<_>>()?,
        None => docs.iter().map(|d| d.doc_id.clone()).collect(),
    };

    let token = who.guest_token.clone();
    let guest = who.user.is_guest();
    if guest {
        who.user = who.app.accounts.use_guest_question(&token)?.ok_or_else(|| ApiError::new(401, json!({"code": "guest_limit",
            "message": format!("Vous avez posé vos {} questions sans compte. Connectez-vous pour continuer.", crate::accounts::GUEST_QUESTIONS)})))?;
    }
    let app = who.app.clone();
    let started = async {
        let known = match body.chat_id { None if !body.new_chat => latest(&app, who.user.id, ws)?, id => id };
        let (chat_id, created) = match known { Some(id) => (id, false), None => (new_chat(&app, who.user.id, ws, &question)?, true) };
        let mut info = chat(&app, who.user.id, ws, chat_id)?;
        info["created"] = created.into();
        let model = body.model.clone().filter(|m| !m.is_empty() && m.len() <= 200).map_or_else(|| workspace_model(&app, ws), Ok)?;
        if research { return start_research(who, ws, chat_id, info, question, model).await; }

        let ask = Ask { question: question.clone(), doc_ids: Some(scope), mode: "multimodal".into(), model, quick: !body.enable_thinking.unwrap_or(false), ..Default::default() };
        let message_id = crate::accounts::random_token();
        info["message_id"] = message_id.clone().into();
        let deleted = app.shared::<Deleted>().0.subscribe();
        let (out, events) = unbounded_channel();
        let chosen_docs = ask.doc_ids.clone().filter(|_| chosen.is_some());
        let job = Job { who, docs, ws, chat_id, created, message_id, question, guest_token: guest.then(|| token.clone()), chosen_docs, started: Instant::now() };
        tokio::spawn(job.run(ask, info, out, deleted));
        Ok(sse(UnboundedReceiverStream::new(events)))
    }.await;
    if started.is_err() && guest { app.accounts.return_guest_question(&token)?; }
    started
}

/// Réponse SSE. Un signe de vie toutes les 15 secondes révèle aussi une page fermée.
fn sse(events: impl futures::Stream<Item = (String, Value)> + Send + 'static) -> Response {
    let events = events.map(|(name, data)| Ok::<_, Infallible>(Sent::default().event(name).data(data.to_string())));
    let mut response = Sse::new(events).keep_alive(KeepAlive::default()).into_response();
    response.headers_mut().insert("x-accel-buffering", HeaderValue::from_static("no"));
    response
}

/// La recherche approfondie écrit ses propres événements ; l'événement « chat » passe devant.
async fn start_research(who: Anyone, ws: i64, chat_id: i64, info: Value, question: String, model: String) -> Result<Response> {
    let (app, created) = (who.app.clone(), info["created"] == true);
    match research::start(who, ws, chat_id, question, model).await {
        Ok(response) => {
            let (parts, body) = response.into_parts();
            let first = futures::stream::once(async move { Ok::<_, axum::Error>(bytes::Bytes::from(format!("event: chat\ndata: {info}\n\n"))) });
            Ok(Response::from_parts(parts, Body::from_stream(first.chain(body.into_data_stream()))))
        }
        Err(e) => { if created { app.db.run("DELETE FROM conversations WHERE id = ?", [chat_id])?; } Err(e) }
    }
}

struct Job {
    who: Anyone, docs: Vec<DocRef>, ws: i64, chat_id: i64, created: bool, message_id: String, question: String,
    guest_token: Option<String>, chosen_docs: Option<Vec<String>>, started: Instant,
}

/// Ce qui a été reçu de l'agent jusqu'ici.
#[derive(Default)]
struct Progress { text: String, citations: Citations, sources: Vec<Value>, pages: Pages, events: Vec<Value>, steps: Vec<Value>, error: Option<String>, done: bool, seconds: f64, calls: i64, models: Vec<String> }

impl Job {
    async fn run(self, ask: Ask, info: Value, out: mcp::Emit, mut deleted: broadcast::Receiver<i64>) {
        let mut p = Progress::default();
        let model = ask.model.clone();
        let removed = async { loop { match deleted.recv().await { Ok(id) if id == self.chat_id => return, Err(broadcast::error::RecvError::Closed) => std::future::pending().await, _ => {} } } };
        // Abandonner `answer` ferme la connexion à l'assistant, qui s'arrête à l'étape suivante.
        let (finished, gone) = tokio::select! {
            _ = self.answer(&mut p, ask, info, &out) => (true, false),
            _ = out.closed() => (false, false),
            _ = removed => (false, true),
        };
        if let Err(e) = self.finish(p, model, finished, gone, &out).await {
            let _ = out.send(("error".into(), json!({"message": e.message()})));
        }
    }

    /// Une étape, montrée tout de suite et gardée avec la réponse.
    fn step(&self, p: &mut Progress, step: &str, detail: String, out: &mcp::Emit) {
        p.steps.push(json!({"step": step, "detail": detail, "at": self.started.elapsed().as_millis() as i64}));
        let _ = out.send(("status".into(), json!({"step": step, "detail": detail})));
    }

    /// Consignes de l'espace, compétence, résultats des outils connectés. Rend aussi la question sans « /nom ».
    async fn instructions(&self, p: &mut Progress, out: &mcp::Emit) -> (String, String, String) {
        let (app, mut parts, mut question, mut method) = (&self.who.app, vec![], self.question.clone(), String::new());
        let prompt: Option<String> = app.db.one("SELECT system_prompt FROM workspaces WHERE id = ?", [self.ws], |r| r.get(0)).ok().flatten().flatten();
        if let Some(text) = prompt.filter(|t| !t.trim().is_empty()) { parts.push(format!("Consignes de l'espace :\n{}", text.trim())); }
        // Une compétence ou un outil en panne n'empêche pas de répondre.
        match skills::select(app, &self.who, self.ws, &self.question) {
            Ok((active, rest)) => {
                if !rest.trim().is_empty() { question = rest.trim().into(); }
                if let Some(skill) = active {
                    let detail = format!("Compétence suivie : {}", skill.name);
                    p.steps.push(json!({"step": "skill", "detail": detail, "skill": skill.name, "at": self.started.elapsed().as_millis() as i64}));
                    let _ = out.send(("status".into(), json!({"step": "skill", "detail": detail, "skill": skill.name})));
                    parts.push(format!("Compétence « {} » :\n{}", skill.name, skill.instructions));
                    method = skill.method;
                }
            }
            Err(e) => tracing::warn!("compétence ignorée : {}", e.message()),
        }
        let (tools, mut calls) = unbounded_channel();
        let gathered = {
            let gather = mcp::gather(app, &self.who.user, self.ws, &question, &method, &tools);
            tokio::pin!(gather);
            loop {
                tokio::select! {
                    biased;
                    Some((name, data)) = calls.recv() => self.relay(p, name, data, out),
                    result = &mut gather => break result,
                }
            }
        };
        while let Ok((name, data)) = calls.try_recv() { self.relay(p, name, data, out); }
        let found = gathered.unwrap_or_else(|e| { tracing::warn!("outils ignorés : {}", e.message()); String::new() });
        let clip = |text: String| text.chars().take(MAX_EXTRA).collect();
        (clip(parts.join("\n\n")), clip(found), question)
    }

    /// Événement d'un outil : un appel terminé rejoint l'étape qui l'a annoncé, comme dans addCall (stream.ts).
    fn relay(&self, p: &mut Progress, name: String, data: Value, out: &mcp::Emit) {
        let at = self.started.elapsed().as_millis() as i64;
        if name == "status" {
            let mut step = data.clone();
            step["at"] = at.into();
            p.steps.push(step);
        } else if name == "tool_call" {
            match p.steps.last_mut().filter(|s| s["call"].is_null() && ["retrieving", "tool", "skill"].contains(&s["step"].as_str().unwrap_or(""))) {
                Some(step) => step["call"] = data.clone(),
                None => p.steps.push(json!({"step": "tool", "detail": data["label"].as_str().or(data["name"].as_str()).unwrap_or("Outil"), "at": at, "call": data})),
            }
        }
        let _ = out.send((name, data));
    }

    async fn answer(&self, p: &mut Progress, mut ask: Ask, info: Value, out: &mcp::Emit) {
        let _ = out.send(("chat".into(), info));
        self.step(p, "analyzing", "Lecture de la question".into(), out);
        let past = turns(&self.who.app, self.who.user.id, self.chat_id).unwrap_or_default();
        let useful: Vec<&Saved> = past.iter().filter(|t| t.mode == "multimodal" && t.details["status"] == "termine" && !t.answer.is_empty()).collect();
        for t in &useful[useful.len().saturating_sub(3)..] {
            ask.history.push(json!({"role": "user", "content": t.question}));
            ask.history.push(json!({"role": "assistant", "content": t.answer}));
        }
        (ask.extra, ask.tools, ask.question) = self.instructions(p, out).await;
        ask.note = p.steps.iter().filter_map(|s| s["call"]["note"].as_str()).collect::<Vec<_>>().join(" ");
        let mut events = match self.who.app.worker.ask(&ask).await { Ok(events) => events, Err(e) => { p.error = Some(e.message()); return; } };
        while let Some(event) = events.next().await {
            match event { Ok(event) => self.receive(p, event, out).await, Err(_) => break }
        }
        let rest = p.citations.end();
        if !rest.is_empty() { let _ = out.send(("token".into(), json!({"text": rest}))); }
        if !p.done && p.error.is_none() { p.error = Some("La réponse a été interrompue. Reposez la question.".into()); }
    }

    async fn receive(&self, p: &mut Progress, event: Event, out: &mcp::Emit) {
        let mut event = json!({"type": event.kind, "data": event.data});
        let data = event["data"].clone();
        match event["type"].as_str().unwrap_or("") {
            "token" => {
                let piece = data["text"].as_str().unwrap_or("");
                p.text.push_str(piece);
                let shown = p.citations.push(piece);
                if !shown.is_empty() { let _ = out.send(("token".into(), json!({"text": shown}))); }
                return;
            }
            "sources" => {
                p.sources = data["sources"].as_array().cloned().unwrap_or_default();
                p.pages = read_pages(&self.who.app, &self.docs, p.sources.iter()).await;
                let chunks: Vec<Value> = p.sources.iter().map(|s| chunk(s, &self.docs, &p.pages)).collect();
                let _ = out.send(("sources".into(), json!({"sources": chunks})));
            }
            "error" => { p.error = Some(data["message"].as_str().unwrap_or("Erreur inconnue.").into()); return; }
            "done" => {
                (p.done, p.seconds, p.calls) = (true, data["seconds"].as_f64().unwrap_or(0.0), data["calls"].as_i64().unwrap_or(0));
                p.models = data["models"].as_array().into_iter().flatten().filter_map(|m| m.as_str().map(String::from)).collect();
                return;
            }
            "revise" => {
                p.text.clear();
                p.citations = Citations::default();
                let _ = out.send(("token_rollback".into(), json!({})));
            }
            _ => {}
        }
        if let Some((step, detail)) = step_of(&event) { self.step(p, step, detail, out); }
        if event["type"] != "sources" {
            event["at"] = (self.started.elapsed().as_millis() as i64).into();
            p.events.push(event);
        }
    }

    async fn finish(self, mut p: Progress, model: String, finished: bool, gone: bool, out: &mcp::Emit) -> Result<()> {
        let app = &self.who.app;
        if p.seconds == 0.0 { p.seconds = (self.started.elapsed().as_secs_f64() * 10.0).round() / 10.0; }
        if !p.done {
            // Sans l'événement final, on compte les appels dont le résultat est arrivé.
            let seen = |kind: &str| p.events.iter().filter(|e| e["type"] == kind).count() as i64;
            p.calls = seen("plan") + seen("review") + seen("verify") + seen("revise") + i64::from(!p.text.is_empty() && !p.sources.is_empty() && seen("revise") == 0);
        }
        let failed = p.error.is_some();
        // Un compteur en panne ne doit pas faire perdre la réponse.
        if failed && let Some(token) = &self.guest_token { let _ = app.accounts.return_guest_question(token); }
        let _ = usage::record(app, self.who.user.id, self.ws, p.calls, &p.models, p.seconds);
        let lost = || ApiError::missing("Cette conversation a été supprimée pendant la réponse.");
        if gone { return Err(lost()); }
        let status = if failed { "erreur" } else if finished { "termine" } else { "arrete" };
        let turn = Turn {
            question: self.question.clone(), answer: p.text.trim().into(), mode: "multimodal".into(), status: status.into(), sources: p.sources, steps: p.events, model, models: p.models,
            seconds: p.seconds, calls: p.calls,
            extra: json!({"message_id": self.message_id, "error": p.error, "doc_ids": self.chosen_docs, "agent_steps": p.steps}),
        };
        let Some(id) = save_turn(app, self.who.user.id, self.chat_id, &turn)? else {
            // Arrêtée avant le premier mot : la conversation neuve reste prête pour « Réessayer », hors de la liste.
            if self.created { app.db.run("UPDATE conversation_info SET hidden = 1 WHERE conversation_id = ?", [self.chat_id])?; }
            return if finished { Err(lost()) } else { Ok(()) };
        };
        if !finished { return Ok(()); }
        let saved = app.db.one(&format!("{SAVED} WHERE t.id = ?"), [id], read_saved)?.ok_or_else(lost)?;
        let comparison = turns(app, self.who.user.id, self.chat_id)?.iter().any(|t| t.mode == "texte");
        let message = answer_message(&saved, comparison, &self.docs, &p.pages, being_read(app, &self.docs).await);
        let _ = out.send(("complete".into(), json!({"answer": message["content"], "sources": message["sources"], "image_refs": [], "related_entities": [], "thinking": null,
            "provenance": message["provenance"], "usage": message["usage"], "message_id": message["message_id"], "seconds": message["seconds"], "calls": message["calls"],
            "models": message["models"], "status": message["status"]})));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn citations_cut_between_two_pieces_stay_whole() {
        let mut c = Citations::default();
        let shown: Vec<String> = ["Dose [", "S", "1", ", S", "12", "] puis [note] et [S", "3]"].iter().map(|p| c.push(p)).collect();
        assert_eq!(shown, ["Dose ", "", "", "", "", "[S001][S012] puis [note] et ", "[S003]"]);
        assert_eq!(c.push("fin [S4"), "fin ");
        assert_eq!(c.end(), "[S4");
    }

    #[test]
    fn model_names() {
        assert_eq!(model_name("google/gemma-4-31b-it:free"), "Gemma 4 31B");
        assert_eq!(model_name("nvidia:nvidia/nemotron-3.5-super-vl-120b-a12b"), "Nemotron 3.5 Super VL");
        assert_eq!(model_name("gemini:gemini-3.5-flash-lite"), "Gemini 3.5 Flash Lite");
    }
}
