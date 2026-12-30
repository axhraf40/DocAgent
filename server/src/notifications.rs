//! Notifications : la cloche, son flux en direct et App::notify, que les autres modules appellent.
use std::time::{Duration, Instant};

use axum::{Json, Router, body::Body as Bytes, extract::{Path, Query}, http::{StatusCode, header}, response::{IntoResponse, Response}, routing::{delete, get, post}};
use rusqlite::{OptionalExtension, Row, params};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;

use crate::{App, accounts::{User, read_user}, caller::{Anyone, HOME, Member}, db::{iso, now, parsed}, error::{ApiError, Result}, me::{Body, read_preferences}, text::clip};

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS notifications (id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  workspace_id INTEGER REFERENCES workspaces (id) ON DELETE CASCADE, kind TEXT NOT NULL, level TEXT NOT NULL, title TEXT NOT NULL,
  body TEXT, link TEXT, data TEXT NOT NULL, key TEXT NOT NULL, count INTEGER NOT NULL DEFAULT 1, created_at REAL NOT NULL, read_at REAL);
CREATE INDEX IF NOT EXISTS notifications_by_user ON notifications (user_id, id);
";

const KEEPALIVE: Duration = Duration::from_secs(20);
const KEEP_DAYS: f64 = 90.0;

/// Genre de notification, montré dans les réglages.
pub struct Kind {
    pub kind: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub who: &'static str,
    level: &'static str,
    /// titre quand plusieurs nouvelles sont regroupées, après leur nombre
    many: &'static str,
    /// une même clé n'est annoncée qu'une fois, même après lecture
    once: bool,
}

pub const KINDS: &[Kind] = &[
    Kind { kind: "budget", label: "Limite gratuite du jour", description: "Les appels gratuits du jour arrivent à leur limite. Une limite atteinte est toujours signalée.",
           who: "vous, quand votre question est concernée.", level: "warning", many: "", once: true },
    Kind { kind: "ingest.done", label: "Documents prêts", description: "Les documents que vous avez ajoutés sont lus. Une seule notification par espace.",
           who: "la personne qui les a ajoutés.", level: "success", many: "documents sont prêts", once: false },
    Kind { kind: "ingest.failed", label: "Documents en échec", description: "Un document n'a pas pu être lu.",
           who: "la personne qui l'a ajouté ; les propriétaires de l'espace pour un document venu d'un connecteur.", level: "error", many: "documents n'ont pas pu être lus", once: false },
    Kind { kind: "connector.failed", label: "Erreurs de synchronisation", description: "Un dossier ou un site relié n'a pas pu être synchronisé.",
           who: "les propriétaires de l'espace.", level: "error", many: "", once: false },
    Kind { kind: "mcp.changed", label: "Outils connectés modifiés", description: "Un outil extérieur a changé ou disparu. Il est suspendu jusqu'à sa vérification.",
           who: "les propriétaires de l'espace.", level: "warning", many: "", once: false },
    Kind { kind: "catalog.review", label: "Propositions au catalogue", description: "Une compétence proposée au catalogue attend une décision.",
           who: "l'administrateur.", level: "info", many: "", once: true },
    Kind { kind: "catalog.decision", label: "Décisions du catalogue", description: "Une compétence que vous avez proposée est publiée ou refusée.",
           who: "la personne qui l'a proposée.", level: "info", many: "", once: true },
    Kind { kind: "research.done", label: "Recherches terminées", description: "Une recherche approfondie laissée en arrière-plan est terminée ou a échoué.",
           who: "la personne qui l'a demandée.", level: "success", many: "", once: false },
    Kind { kind: "catalog.update", label: "Mises à jour des compétences", description: "Une compétence installée dans votre espace a une nouvelle version ou a été retirée.",
           who: "les propriétaires de l'espace.", level: "info", many: "", once: true },
];

pub fn routes() -> Router<App> {
    Router::new().route("/notifications", get(list)).route("/notifications/counts", get(counts)).route("/notifications/stream", get(stream))
        .route("/notifications/seen", post(seen)).route("/notifications/read", post(mark_read)).route("/notifications/{id}", delete(remove))
}

/// Une nouvelle notification. `kind` est l'un des genres de KINDS.
#[derive(Default)]
pub struct Notice<'a> {
    pub kind: &'a str,
    pub title: String,
    pub body: String,
    pub workspace_id: Option<i64>,
    /// adresse ouverte par un clic, par exemple /w/1/documents
    pub link: String,
    /// {"level": "info" | "success" | "warning" | "error"} remplace le niveau habituel du genre
    pub data: Value,
    /// deux notifications de même clé n'en font qu'une
    pub key: String,
}

fn read(r: &Row) -> rusqlite::Result<Value> {
    Ok(json!({"id": r.get::<_, i64>("id")?, "kind": r.get::<_, String>("kind")?, "level": r.get::<_, String>("level")?, "title": r.get::<_, String>("title")?,
              "body": r.get::<_, Option<String>>("body")?, "link": r.get::<_, Option<String>>("link")?, "workspace_id": r.get::<_, Option<i64>>("workspace_id")?,
              "data": parsed(&r.get::<_, String>("data")?), "count": r.get::<_, i64>("count")?, "created_at": iso(r.get("created_at")?),
              "read": r.get::<_, Option<f64>>("read_at")?.is_some()}))
}

fn event(name: &str, data: &Value) -> String { format!("event: {name}\ndata: {data}\n\n") }

impl App {
    /// Prévient ces utilisateurs, selon leurs préférences. Ne fait jamais échouer l'action qui l'appelle.
    pub fn notify(&self, users: &[i64], notice: Notice) -> Result<()> {
        let mut told = std::collections::HashSet::new();
        for id in users.iter().filter(|id| told.insert(**id)) {
            match self.tell(*id, &notice) {
                Ok(Some(n)) => { let _ = self.live.send((*id, event("notification", &n))); }
                Ok(None) => {}
                Err(e) => tracing::warn!("notification {} non envoyée : {}", notice.kind, e.message()),
            }
        }
        Ok(())
    }

    fn tell(&self, user_id: i64, notice: &Notice) -> Result<Option<Value>> {
        let kind = KINDS.iter().find(|k| k.kind == notice.kind).ok_or_else(|| ApiError::bad("genre inconnu"))?;
        let Some(user) = self.db.one("SELECT * FROM users WHERE id = ? AND provider <> 'guest'", [user_id], read_user)? else { return Ok(None) };
        if let Some(ws) = notice.workspace_id && self.role(&user, ws)?.is_none() { return Ok(None); }
        let level = notice.data["level"].as_str().filter(|l| ["info", "success", "warning", "error"].contains(l)).unwrap_or(kind.level);
        let always = kind.kind == "budget" && level == "error";
        if !always && read_preferences(self, user_id)?["notify"][kind.kind] == false { return Ok(None); }
        let at = now();
        self.db.transaction(|t| {
            t.execute("DELETE FROM notifications WHERE user_id = ?1 AND (read_at IS NOT NULL AND created_at < ?2 OR created_at < ?3)",
                      params![user_id, at - KEEP_DAYS * 86400.0, at - 3.0 * KEEP_DAYS * 86400.0])?;
            let (mut count, mut title) = (1, clip(&notice.title, 300));
            if !notice.key.is_empty() {
                let same = "user_id = ? AND kind = ? AND key = ?";
                if kind.once {
                    if t.query_row(&format!("SELECT 1 FROM notifications WHERE {same}"), params![user_id, kind.kind, notice.key], |_| Ok(())).optional()?.is_some() { return Ok(None); }
                } else if let Some(before) = t.query_row(&format!("DELETE FROM notifications WHERE {same} AND read_at IS NULL RETURNING count"), params![user_id, kind.kind, notice.key], |r| r.get::<_, i64>(0)).optional()? {
                    // La nouvelle remplace celle qui n'est pas encore lue, et remonte en tête de liste.
                    count = before + 1;
                    if !kind.many.is_empty() { title = format!("{count} {}", kind.many); }
                }
            }
            let optional = |text: &str, limit| Some(clip(text, limit)).filter(|x| !x.is_empty());
            let data = if notice.data.is_object() { notice.data.to_string() } else { "{}".into() };
            Ok(Some(t.query_row("INSERT INTO notifications (user_id, workspace_id, kind, level, title, body, link, data, key, count, created_at) \
                                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING *",
                                params![user_id, notice.workspace_id, kind.kind, level, title, optional(&notice.body, 1000), optional(&notice.link, 500), data, notice.key, count, at], read)?))
        })
    }
}

/// Condition SQL : les notifications de cette personne, dans les espaces qu'elle peut encore ouvrir. ?1 = son numéro, ?2 = administrateur.
fn visible() -> String {
    format!("user_id = ?1 AND (workspace_id IS NULL OR workspace_id = {HOME} OR ?2 OR workspace_id IN (SELECT workspace_id FROM members WHERE user_id = ?1))")
}

fn count(app: &App, user: &User, admin: bool) -> Result<Value> {
    let sql = format!("SELECT COUNT(*), COUNT(CASE WHEN created_at > COALESCE((SELECT bell_seen_at FROM preferences WHERE user_id = ?1), 0) THEN 1 END) \
                       FROM notifications WHERE {} AND read_at IS NULL", visible());
    let (unread, unseen) = app.db.one(&sql, params![user.id, admin], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?.unwrap_or_default();
    Ok(json!({"unread": unread, "unseen": unseen}))
}

async fn counts(who: Member) -> Result<Json<Value>> { Ok(Json(count(&who.app, &who.user, who.admin)?)) }

#[derive(Deserialize)]
struct ListQuery { #[serde(default)] unread: bool, before: Option<i64>, limit: Option<i64> }

async fn list(who: Member, Query(q): Query<ListQuery>) -> Result<Json<Value>> {
    let limit = q.limit.unwrap_or(30).clamp(1, 100);
    let sql = format!("SELECT * FROM notifications WHERE {} AND (?3 = 0 OR read_at IS NULL) AND id < ?4 ORDER BY id DESC LIMIT ?5", visible());
    let mut items = who.app.db.all(&sql, params![who.user.id, who.admin, q.unread, q.before.unwrap_or(i64::MAX), limit + 1], read)?;
    let more = items.len() as i64 > limit;
    items.truncate(limit as usize);
    let mut out = count(&who.app, &who.user, who.admin)?;
    out["items"] = items.into();
    out["more"] = more.into();
    Ok(Json(out))
}

/// La cloche a été ouverte : plus rien n'est nouveau.
async fn seen(who: Member) -> Result<Json<Value>> {
    who.app.db.run("INSERT INTO preferences (user_id, bell_seen_at) VALUES (?1, ?2) ON CONFLICT (user_id) DO UPDATE SET bell_seen_at = ?2", params![who.user.id, now()])?;
    counts(who).await
}

fn yes() -> bool { true }
#[derive(Deserialize)]
struct ReadIn { ids: Option<Vec<i64>>, workspace_id: Option<i64>, #[serde(default = "yes")] read: bool }

async fn mark_read(who: Member, Body(b): Body<ReadIn>) -> Result<Json<Value>> {
    if b.ids.as_ref().is_some_and(|ids| ids.len() > 500) { return Err(ApiError::new(422, "Trop de notifications à la fois.")); }
    let sql = format!("UPDATE notifications SET read_at = CASE WHEN ?3 THEN ?4 END WHERE {} AND (read_at IS NULL) = ?3 \
                       AND (?5 IS NULL OR id IN (SELECT value FROM json_each(?5))) AND (?6 IS NULL OR workspace_id = ?6)", visible());
    let changed = who.app.db.run(&sql, params![who.user.id, who.admin, b.read, now(), b.ids.map(|ids| json!(ids).to_string()), b.workspace_id])?;
    let mut out = count(&who.app, &who.user, who.admin)?;
    out["changed"] = changed.into();
    Ok(Json(out))
}

async fn remove(who: Member, Path(id): Path<i64>) -> Result<StatusCode> {
    match who.app.db.run(&format!("DELETE FROM notifications WHERE {} AND id = ?3", visible()), params![who.user.id, who.admin, id])? {
        0 => Err(ApiError::missing("Notification introuvable.")),
        _ => Ok(StatusCode::NO_CONTENT),
    }
}

/// Flux SSE : « hello » avec les nombres, puis « notification » et « counts ». Il s'arrête quand la session se ferme,
/// et toutes les cinq minutes pour un jeton : la reconnexion vérifie qu'il est encore valable.
async fn stream(who: Member) -> Response {
    let end = who.by_token().then(|| Instant::now() + Duration::from_secs(300));
    let Member(Anyone { app, user, admin, session, .. }) = who;
    let mut live = app.live.subscribe();
    let body = async_stream::stream! {
        let counts = |name: &str| -> Result<String> {
            let mut c = count(&app, &user, admin)?;
            c["live"] = true.into();
            Ok(event(name, &c))
        };
        let mut name = "hello";
        let mut tick = tokio::time::interval(KEEPALIVE);
        tick.reset();
        loop {
            match counts(name) { Ok(text) => yield Ok::<_, std::convert::Infallible>(text), Err(_) => return }
            name = "counts";
            // Attend une nouvelle de cette personne, ou l'heure du prochain signe de vie.
            loop {
                tokio::select! {
                    got = live.recv() => match got {
                        Ok((to, text)) if to == user.id => { yield Ok(text); break; }
                        Ok(_) => {}
                        Err(RecvError::Lagged(_)) => break, // des messages ont été perdus : les nombres les remplacent
                        Err(RecvError::Closed) => return,
                    },
                    _ = tick.tick() => {
                        let open = match end { Some(end) => Instant::now() < end, None => app.accounts.session_open(&session).unwrap_or(false) };
                        if !open { return; }
                        break;
                    }
                }
            }
        }
    };
    ([(header::CONTENT_TYPE, "text/event-stream"), (header::CACHE_CONTROL, "no-cache"), (header::HeaderName::from_static("x-accel-buffering"), "no")], Bytes::from_stream(body)).into_response()
}
