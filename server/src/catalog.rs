//! Catalogue des compétences : chacun propose une version figée, l'administrateur la relit avant de la publier,
//! chaque espace l'installe et décide lui-même de ses mises à jour. Les connecteurs sont dans connectors.rs.
use std::time::Duration;

use axum::{Json, Router, extract::{Path, Query}, http::StatusCode, routing::{get, post}};
use rusqlite::{OptionalExtension, Row, params};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{App, caller::{Admin, Anyone, HOME, Member, Role}, db::{iso, now, parsed}, error::{ApiError, Result}, notifications::Notice,
            prompts::{Body, required}, skills::{self, Content, Skill, lint, parse_md}, text::plain};

/// Compétences fournies avec le site, écrites pour ce projet.
const INCLUDED: [&str; 9] = [include_str!("../skills/fiche-de-synthese.md"), include_str!("../skills/tableau-comparatif.md"), include_str!("../skills/plan-de-revision.md"),
                             include_str!("../skills/doses-et-seuils.md"), include_str!("../skills/questions-d-entrainement.md"), include_str!("../skills/explication-simple.md"),
                             // Celles-ci se servent d'un serveur de la page Outils connectés.
                             include_str!("../skills/articles-recents.md"), include_str!("../skills/essais-cliniques.md"), include_str!("../skills/recommandation-et-recherche.md")];
const LISTED: i64 = 500;

// submitted_by vide : compétence fournie avec le site.
pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS catalog_skills (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE, submitted_by INTEGER,
  published_version_id INTEGER, taken_down_at REAL, takedown_reason TEXT, created_at REAL NOT NULL);
CREATE TABLE IF NOT EXISTS catalog_skill_versions (id INTEGER PRIMARY KEY AUTOINCREMENT,
  item_id INTEGER NOT NULL REFERENCES catalog_skills (id) ON DELETE CASCADE, number INTEGER NOT NULL,
  status TEXT NOT NULL, -- pending, published, rejected ou withdrawn
  content TEXT NOT NULL, content_hash TEXT NOT NULL, note TEXT, submitted_by INTEGER, submitted_at REAL NOT NULL,
  reviewed_by INTEGER, reviewed_at REAL, review_note TEXT, UNIQUE (item_id, number));
";

pub fn routes() -> Router<App> {
    Router::new().route("/catalog/skills", get(list)).route("/catalog/skills/{id}", get(show))
        .route("/catalog/skills/{id}/takedown", post(takedown)).route("/catalog/skills/{id}/restore", post(restore))
        .route("/catalog/submissions", get(submissions).post(submit)).route("/catalog/versions/{id}", get(version))
        .route("/catalog/versions/{id}/publish", post(publish)).route("/catalog/versions/{id}/reject", post(reject)).route("/catalog/versions/{id}/withdraw", post(withdraw))
        .route("/workspaces/{ws}/catalog/skills/{id}/install", post(install)).route("/workspaces/{ws}/catalog/installed", get(installed))
        .route("/workspaces/{ws}/skills/{id}/catalog-update", get(preview).post(update))
}

// Données

struct Item { id: i64, name: String, by: Option<i64>, published: Option<i64>, down: bool, reason: Option<String> }
struct Version { id: i64, item: i64, number: i64, status: String, content: Content, hash: String, note: Option<String>, by: Option<i64>, sent: f64, reviewed: Option<f64>, answer: Option<String> }

fn read_item(r: &Row) -> rusqlite::Result<Item> {
    Ok(Item { id: r.get("id")?, name: r.get("name")?, by: r.get("submitted_by")?, published: r.get("published_version_id")?,
              down: r.get::<_, Option<f64>>("taken_down_at")?.is_some(), reason: r.get("takedown_reason")? })
}
fn read_version(r: &Row) -> rusqlite::Result<Version> {
    Ok(Version { id: r.get("id")?, item: r.get("item_id")?, number: r.get("number")?, status: r.get("status")?, hash: r.get("content_hash")?, note: r.get("note")?,
                 content: serde_json::from_value(parsed(&r.get::<_, String>("content")?)).unwrap_or_default(),
                 by: r.get("submitted_by")?, sent: r.get("submitted_at")?, reviewed: r.get("reviewed_at")?, answer: r.get("review_note")? })
}

/// Empreinte du contenu : elle montre qu'une copie a été modifiée ou qu'une version n'est plus celle qui a été relue.
fn hash(content: &Content) -> Result<String> { Ok(hex::encode(Sha256::digest(serde_json::to_string(content)?))) }

impl Item {
    fn listed(&self) -> bool { self.published.is_some() && !self.down }
    fn owned(&self, who: &Anyone) -> bool { who.admin || self.by == Some(who.user.id) }
}

fn item(app: &App, id: i64) -> Result<Item> {
    app.db.one("SELECT * FROM catalog_skills WHERE id = ?", [id], read_item)?.ok_or_else(|| ApiError::missing("Compétence introuvable dans le catalogue."))
}
fn version_row(app: &App, id: i64) -> Result<Version> {
    app.db.one("SELECT * FROM catalog_skill_versions WHERE id = ?", [id], read_version)?.ok_or_else(|| ApiError::missing("Version introuvable."))
}
/// La version publiée, si elle est bien celle qui a été relue.
fn published(app: &App, item: &Item) -> Result<Version> {
    let v = version_row(app, item.published.ok_or_else(|| ApiError::missing("Compétence introuvable dans le catalogue."))?)?;
    genuine(&v)?;
    Ok(v)
}
fn genuine(v: &Version) -> Result<()> {
    if hash(&v.content)? == v.hash { Ok(()) } else { Err(ApiError::new(409, "Le contenu enregistré ne correspond plus à son empreinte.")) }
}

/// Une version en attente ou refusée ne se montre qu'à son auteur et à l'administrateur.
fn sees(who: &Anyone, item: &Item, v: &Version) -> bool { item.owned(who) || v.by == Some(who.user.id) || item.listed() && v.status == "published" }

/// Publie les compétences fournies qui ne sont pas encore dans le catalogue. Celles que l'administrateur a retirées le restent.
fn include(app: &App) -> Result<()> {
    #[derive(Default)]
    struct Done(std::sync::OnceLock<()>);
    let done = app.shared::<Done>();
    if done.0.get().is_some() { return Ok(()); }
    app.db.transaction(|t| {
        // Retirée du site avec Canva. Une compétence du même nom proposée par une personne n'est pas touchée.
        t.execute("UPDATE catalog_skills SET taken_down_at = ?, takedown_reason = 'Canva n''est plus proposé.' WHERE name = 'illustration' AND submitted_by IS NULL AND taken_down_at IS NULL", [now()])?;
        for md in INCLUDED {
            let (content, at) = (parse_md(md)?.0, now());
            if t.execute("INSERT OR IGNORE INTO catalog_skills (name, created_at) VALUES (?, ?)", params![content.name, at])? == 0 { continue; }
            let id = t.last_insert_rowid();
            t.execute("INSERT INTO catalog_skill_versions (item_id, number, status, content, content_hash, note, submitted_at, reviewed_at) VALUES (?1, 1, 'published', ?2, ?3, 'Fournie avec DocAgent', ?4, ?4)",
                      params![id, serde_json::to_string(&content)?, hash(&content)?, at])?;
            t.execute("UPDATE catalog_skills SET published_version_id = ? WHERE id = ?", [t.last_insert_rowid(), id])?;
        }
        Ok(())
    })?;
    let _ = done.0.set(());
    Ok(())
}

fn view(v: &Version, item: &Item) -> Value {
    json!({"id": v.id, "item_id": item.id, "name": item.name, "number": v.number, "status": v.status, "description": v.content.description, "note": v.note,
           "submitted_by": v.by, "submitted_at": iso(v.sent), "reviewed_at": v.reviewed.map(iso), "review_note": v.answer, "content_hash": v.hash,
           "is_published": item.published == Some(v.id), "taken_down": item.down})
}
fn full_view(v: &Version, item: &Item) -> Result<Value> {
    let mut out = view(v, item);
    (out["snapshot"], out["skill_md"], out["file_names"]) = (json!(v.content), json!(v.content.to_md()?), json!(v.content.file_names()));
    Ok(out)
}

/// Différences entre deux contenus, fichier par fichier. Sans ancien contenu, tout est nouveau.
fn changes(old: Option<&Content>, new: &Content) -> Result<Vec<Value>> {
    let files = |c: &Content| -> Result<std::collections::BTreeMap<String, String>> {
        let mut out = c.files.clone().unwrap_or_default();
        out.insert("SKILL.md".into(), c.to_md()?);
        Ok(out)
    };
    let (old, new) = (old.map(files).transpose()?.unwrap_or_default(), files(new)?);
    let mut paths: Vec<&String> = old.keys().chain(new.keys()).collect();
    paths.sort_by_key(|p| (*p != "SKILL.md", *p));
    paths.dedup();
    Ok(paths.into_iter().filter(|p| old.get(*p) != new.get(*p)).map(|path| {
        let (a, b) = (old.get(path).map_or("", String::as_str), new.get(path).map_or("", String::as_str));
        let text = similar::TextDiff::configure().timeout(Duration::from_millis(200)).diff_lines(a, b)
            .unified_diff().missing_newline_hint(false).header(&format!("a/{path}"), &format!("b/{path}")).to_string();
        let mut lines: Vec<&str> = text.lines().take(400).collect();
        if text.lines().count() > 400 { lines.push("… la suite n'est pas affichée"); }
        let change = if !old.contains_key(path) { "added" } else if !new.contains_key(path) { "removed" } else { "changed" };
        json!({"path": path, "change": change, "diff": lines.join("\n")})
    }).collect())
}

// Compétences installées

/// Copies installées visibles ici. Dans l'espace commun, une personne inscrite installe pour elle-même : on ajoute les siennes.
fn copies(who: &Anyone, ws: i64) -> Result<Vec<Skill>> {
    who.app.db.all("SELECT * FROM skills WHERE catalog_item_id IS NOT NULL AND (workspace_id = ?1 OR (?1 = ?2 AND workspace_id IS NULL AND user_id = ?3)) \
                    ORDER BY workspace_id IS NOT NULL, name", [ws, HOME, who.user.id], skills::read_skill)
}

fn state(copy: &Skill, item: &Item) -> Result<Value> {
    Ok(json!({"skill_id": copy.id, "skill_name": copy.content.name, "enabled": copy.enabled, "version_id": copy.version_id,
              "update_available": item.listed() && item.published != copy.version_id, "modified": Some(hash(&copy.content)?) != copy.hash,
              "taken_down": item.down, "takedown_reason": if item.down { item.reason.clone() } else { None }}))
}

/// Nombre d'espaces où la compétence est installée ; une copie personnelle compte pour un.
fn installs(app: &App, item: i64) -> Result<i64> {
    Ok(app.db.one("SELECT COUNT(DISTINCT COALESCE(workspace_id, -user_id)) FROM skills WHERE catalog_item_id = ?", [item], |r| r.get(0))?.unwrap_or(0))
}

/// La copie demandée et sa fiche dans le catalogue.
fn copy(who: &Anyone, ws: i64, id: i64) -> Result<(Skill, Item)> {
    let skill = skills::find(who, ws, id)?;
    let from = skill.item_id.ok_or_else(|| ApiError::missing("Cette compétence ne vient pas du catalogue."))?;
    let item = item(&who.app, from)?;
    Ok((skill, item))
}

// Notifications

fn admins(app: &App) -> Vec<i64> { app.accounts.administrator().ok().flatten().into_iter().collect() }

fn owners(app: &App, copy: &Skill) -> Vec<i64> {
    let Some(ws) = copy.workspace_id else { return vec![copy.user_id] };
    let found = app.db.all("SELECT user_id FROM members WHERE workspace_id = ? AND role = 'owner'", [ws], |r| r.get(0)).unwrap_or_default();
    if found.is_empty() { admins(app) } else { found }
}

/// Prévient les responsables de chaque copie installée.
fn tell_owners(app: &App, item: &Item, copies: &[Skill], title: String, body: String, level: &str, key: &str) {
    for c in copies {
        let ws = c.workspace_id.unwrap_or(HOME);
        let _ = app.notify(&owners(app, c), Notice { kind: "catalog.update", title: title.clone(), body: body.clone(), workspace_id: Some(ws), link: format!("/w/{ws}/skills?edit={}", c.id),
                                                     data: json!({"item_id": item.id, "skill_id": c.id, "level": level}), key: format!("{key}:{}", c.id) });
    }
}

fn tell_author(app: &App, item: &Item, v: &Version, accepted: bool, note: Option<&str>) {
    let Some(author) = v.by else { return };
    let title = if accepted { format!("{} v{} est publiée", item.name, v.number) } else { format!("{} v{} n'a pas été acceptée", item.name, v.number) };
    let _ = app.notify(&[author], Notice { kind: "catalog.decision", title, body: note.unwrap_or("").into(), workspace_id: None, link: "/w/~/marketplace?tab=mine".into(),
        data: json!({"item_id": item.id, "version_id": v.id, "published": accepted, "level": if accepted { "success" } else { "warning" }}), key: format!("catalog.decision:{}", v.id) });
}

// Consulter

#[derive(Deserialize)]
struct Search { q: Option<String>, workspace_id: Option<i64> }

async fn list(who: Member, Query(s): Query<Search>) -> Result<Json<Value>> {
    let app = &who.app;
    include(app)?;
    let here = match s.workspace_id { Some(ws) => { who.require(ws, Role::Viewer)?; Some(copies(&who, ws)?) } None => None };
    let needle = plain(s.q.as_deref().unwrap_or("").trim());
    let rows = app.db.all("SELECT * FROM catalog_skills WHERE published_version_id IS NOT NULL AND taken_down_at IS NULL ORDER BY name LIMIT ?", [LISTED], read_item)?;
    let mut items = vec![];
    for item in rows {
        let Some(v) = item.published.map(|v| version_row(app, v)).transpose()? else { continue };
        if !plain(&item.name).contains(&needle) && !plain(&v.content.description).contains(&needle) { continue; }
        let mut out = view(&v, &item);
        (out["id"], out["version_id"], out["published_at"]) = (json!(item.id), json!(v.id), json!(v.reviewed.map(iso)));
        (out["file_names"], out["installs"], out["mine"]) = (json!(v.content.file_names()), json!(installs(app, item.id)?), json!(item.by == Some(who.user.id)));
        if let Some(here) = &here {
            out["installed"] = Value::Null;
            if let Some(c) = here.iter().find(|c| c.item_id == Some(item.id)) {
                out["installed"] = state(c, &item)?;
                out["installed"]["can_edit"] = json!(skills::can_edit(&who, s.workspace_id.unwrap_or(HOME), c)?);
            }
        }
        items.push(out);
    }
    Ok(Json(json!({"items": items, "is_admin": who.admin})))
}

async fn show(who: Member, Path(id): Path<i64>) -> Result<Json<Value>> {
    let item = item(&who.app, id)?;
    if !item.listed() && !item.owned(&who) { return Err(ApiError::missing("Compétence introuvable dans le catalogue.")); }
    let versions = who.app.db.all("SELECT * FROM catalog_skill_versions WHERE item_id = ? ORDER BY number DESC", [id], read_version)?;
    let current = versions.iter().find(|v| Some(v.id) == item.published).map(|v| full_view(v, &item)).transpose()?;
    Ok(Json(json!({"id": item.id, "name": item.name, "submitted_by": item.by, "listed": item.listed(), "mine": item.by == Some(who.user.id), "taken_down": item.down,
                   "takedown_reason": if item.owned(&who) { item.reason.clone() } else { None }, "published": current,
                   "versions": versions.iter().filter(|v| sees(&who, &item, v)).map(|v| view(v, &item)).collect::<Vec<_>>(), "installs": installs(&who.app, id)?})))
}

// Proposer et relire

#[derive(Deserialize)]
struct Submission { workspace_id: i64, skill_id: i64, note: Option<String> }

/// Texte facultatif, limité.
fn optional(text: Option<&str>, limit: usize) -> Result<Option<String>> {
    text.map(str::trim).filter(|t| !t.is_empty()).map(|t| required(t, limit, "")).transpose()
}

async fn submit(who: Member, Body(body): Body<Submission>) -> Result<(StatusCode, Json<Value>)> {
    let app = &who.app;
    include(app)?;
    who.require(body.workspace_id, Role::Editor)?;
    let skill = skills::find(&who, body.workspace_id, body.skill_id)?;
    if !skills::can_edit(&who, body.workspace_id, &skill)? { return Err(ApiError::forbidden("Vous ne pouvez proposer que les compétences que vous pouvez modifier.")); }
    let note = optional(body.note.as_deref(), 4000)?;
    let checks = lint(&skill.content).pass("La compétence a des problèmes à corriger avant l'envoi.")?;
    let (digest, name, at) = (hash(&skill.content)?, &skill.content.name, now());
    let conflict = |text: String| Err(ApiError::new(409, text));
    // Une nouvelle version remplace celle qui attendait encore : l'administrateur n'en relit qu'une.
    let (id, replaced) = app.db.transaction(|t| {
        let known = t.query_row("SELECT * FROM catalog_skills WHERE name = ?", [name], read_item).optional()?;
        let item_id = match &known {
            Some(item) if !item.owned(&who) => return conflict(format!("Le nom « {name} » est déjà pris dans le catalogue. Renommez votre compétence pour la proposer.")),
            Some(item) if item.down && !who.admin => return conflict(format!("« {name} » a été retirée du catalogue. Adressez-vous à l'administrateur.")),
            Some(item) => item.id,
            None => { t.execute("INSERT INTO catalog_skills (name, submitted_by, created_at) VALUES (?, ?, ?)", params![name, who.user.id, at])?; t.last_insert_rowid() }
        };
        let versions = t.prepare("SELECT * FROM catalog_skill_versions WHERE item_id = ?")?.query_map([item_id], read_version)?.collect::<rusqlite::Result<Vec<_>>>()?;
        for v in versions.iter().filter(|v| v.hash == digest) {
            if known.as_ref().is_some_and(|i| i.published == Some(v.id)) { return conflict(format!("Rien n'a changé depuis la version {} déjà publiée.", v.number)); }
            if v.status == "pending" { return conflict(format!("La version {}, identique, attend déjà une relecture.", v.number)); }
        }
        t.execute("UPDATE catalog_skill_versions SET status = 'withdrawn', review_note = 'Remplacée par un envoi plus récent', reviewed_at = ? WHERE item_id = ? AND status = 'pending'", params![at, item_id])?;
        let number = versions.iter().map(|v| v.number).max().unwrap_or(0) + 1;
        t.execute("INSERT INTO catalog_skill_versions (item_id, number, status, content, content_hash, note, submitted_by, submitted_at) VALUES (?, ?, 'pending', ?, ?, ?, ?, ?)",
                  params![item_id, number, serde_json::to_string(&skill.content)?, digest, note, who.user.id, at])?;
        Ok((t.last_insert_rowid(), item_id))
    })?;
    let (v, item) = (version_row(app, id)?, item(app, replaced)?);
    let _ = app.notify(&admins(app), Notice { kind: "catalog.review", title: format!("{} v{} attend une relecture", item.name, v.number), body: note.unwrap_or_default(), workspace_id: None,
        link: "/w/~/marketplace?tab=review".into(), data: json!({"item_id": item.id, "version_id": v.id, "level": "info"}), key: format!("catalog.review:{}", v.id) });
    let mut out = view(&v, &item);
    out["warnings"] = json!(checks.warnings);
    Ok((StatusCode::CREATED, Json(out)))
}

#[derive(Deserialize)]
struct Queue { scope: Option<String>, status: Option<String> }

async fn submissions(who: Member, Query(q): Query<Queue>) -> Result<Json<Value>> {
    let author = match q.scope.as_deref().unwrap_or("mine") {
        "mine" => Some(who.user.id),
        "all" if who.admin => None,
        "all" => return Err(ApiError::forbidden("Seul l'administrateur relit les propositions.")),
        _ => return Err(ApiError::new(422, "Choisissez vos propositions ou toutes les propositions.")),
    };
    // Les compétences fournies avec le site n'ont pas d'auteur : elles ne sont pas des propositions.
    let versions = who.app.db.all("SELECT * FROM catalog_skill_versions WHERE submitted_by IS NOT NULL AND (?1 IS NULL OR submitted_by = ?1) AND (?2 = '' OR status = ?2) \
                                   ORDER BY submitted_at DESC, id DESC LIMIT ?3", params![author, q.status.unwrap_or_default(), LISTED], read_version)?;
    let rows = versions.iter().map(|v| Ok(view(v, &item(&who.app, v.item)?))).collect::<Result<Vec<_>>>()?;
    Ok(Json(json!({"submissions": rows})))
}

fn seen_version(who: &Anyone, id: i64) -> Result<(Version, Item)> {
    let v = version_row(&who.app, id)?;
    let item = item(&who.app, v.item)?;
    if sees(who, &item, &v) { Ok((v, item)) } else { Err(ApiError::missing("Version introuvable.")) }
}

async fn version(who: Member, Path(id): Path<i64>) -> Result<Json<Value>> {
    let (v, item) = seen_version(&who, id)?;
    let mut out = full_view(&v, &item)?;
    let current = item.published.filter(|p| *p != v.id).map(|p| version_row(&who.app, p)).transpose()?;
    (out["checks"], out["hash_ok"], out["compared_to"]) = (json!(lint(&v.content)), json!(genuine(&v).is_ok()), json!(current.as_ref().map(|c| c.number)));
    out["changes"] = if item.published == Some(v.id) { json!([]) } else { json!(changes(current.as_ref().map(|c| &c.content), &v.content)?) };
    Ok(Json(out))
}

/// Change l'état d'une version en attente. Deux décisions simultanées : la seconde est refusée.
fn decide(who: &Anyone, v: &Version, status: &str, note: Option<&str>) -> Result<()> {
    who.app.db.transaction(|t| {
        let changed = t.execute("UPDATE catalog_skill_versions SET status = ?, review_note = ?, reviewed_by = ?, reviewed_at = ? WHERE id = ? AND status = 'pending'",
                                params![status, note, who.user.id, now(), v.id])?;
        if changed == 0 { return Err(ApiError::new(409, "Cette version n'attend plus de décision.")); }
        if status == "published" { t.execute("UPDATE catalog_skills SET published_version_id = ? WHERE id = ?", [v.id, v.item])?; }
        Ok(())
    })
}

#[derive(Deserialize)]
struct Note { note: Option<String> }
#[derive(Deserialize)]
struct Reason { reason: String }

async fn publish(who: Admin, Path(id): Path<i64>, Body(body): Body<Note>) -> Result<Json<Value>> {
    let app = &who.app;
    let (v, before) = seen_version(&who, id)?;
    if v.status != "pending" { return Err(ApiError::new(409, "Cette version n'attend plus de décision.")); }
    if before.down { return Err(ApiError::new(409, "Cette compétence a été retirée du catalogue. Rétablissez-la d'abord.")); }
    genuine(&v)?;
    lint(&v.content).pass("Cette version ne passe pas les vérifications et ne peut pas être publiée.")?;
    let note = optional(body.note.as_deref(), 2000)?;
    decide(&who, &v, "published", note.as_deref())?;
    let item = item(app, v.item)?;
    tell_author(app, &item, &v, true, note.as_deref());
    let older = app.db.all("SELECT * FROM skills WHERE catalog_item_id = ? AND catalog_version_id <> ?", [item.id, v.id], skills::read_skill)?;
    tell_owners(app, &item, &older, format!("{} v{} est disponible", item.name, v.number), "Vous avez une version plus ancienne. Relisez les changements avant de mettre à jour.".into(),
                "info", &format!("catalog.update:{}", v.id));
    Ok(Json(view(&version_row(app, id)?, &item)))
}

async fn reject(who: Admin, Path(id): Path<i64>, Body(body): Body<Reason>) -> Result<Json<Value>> {
    let (v, item) = seen_version(&who, id)?;
    let reason = required(&body.reason, 1000, "Expliquez le refus, pour que l'auteur puisse corriger.")?;
    decide(&who, &v, "rejected", Some(&reason))?;
    tell_author(&who.app, &item, &v, false, Some(&reason));
    Ok(Json(view(&version_row(&who.app, id)?, &item)))
}

async fn withdraw(who: Member, Path(id): Path<i64>) -> Result<Json<Value>> {
    let (v, item) = seen_version(&who, id)?;
    if !who.admin && v.by != Some(who.user.id) { return Err(ApiError::forbidden("Seul l'auteur peut retirer cette proposition.")); }
    decide(&who, &v, "withdrawn", Some("Proposition retirée"))?;
    Ok(Json(view(&version_row(&who.app, id)?, &item)))
}

async fn takedown(who: Admin, Path(id): Path<i64>, Body(body): Body<Reason>) -> Result<Json<Value>> {
    let (app, item) = (&who.app, item(&who.app, id)?);
    let reason = required(&body.reason, 1000, "Expliquez le retrait : les espaces qui l'ont installée verront la raison.")?;
    let at = now();
    app.db.run("UPDATE catalog_skills SET taken_down_at = ?, takedown_reason = ? WHERE id = ?", params![at, reason, id])?;
    let copies = app.db.all("SELECT * FROM skills WHERE catalog_item_id = ?", [id], skills::read_skill)?;
    tell_owners(app, &item, &copies, format!("{} a été retirée du catalogue", item.name), format!("Raison : {reason}\nVotre copie marche encore. Vous pouvez la désactiver."),
                "warning", &format!("catalog.takedown:{id}:{at}"));
    Ok(Json(json!({"id": id, "taken_down": true, "takedown_reason": reason})))
}

async fn restore(who: Admin, Path(id): Path<i64>) -> Result<Json<Value>> {
    item(&who.app, id)?;
    who.app.db.run("UPDATE catalog_skills SET taken_down_at = NULL, takedown_reason = NULL WHERE id = ?", [id])?;
    Ok(Json(json!({"id": id, "taken_down": false})))
}

// Installer et mettre à jour

fn with_state(who: &Anyone, ws: i64, id: i64, item: &Item, number: i64) -> Result<Json<Value>> {
    let copy = skills::find(who, ws, id)?;
    let (mut out, mut state) = (skills::view(&copy, true, false), state(&copy, item)?);
    state["version"] = json!(number);
    out["catalog"] = state;
    Ok(Json(out))
}

/// Dans l'espace commun, une personne inscrite installe la compétence pour elle seule ; l'administrateur l'installe pour tous.
async fn install(who: Member, Path((ws, id)): Path<(i64, i64)>) -> Result<(StatusCode, Json<Value>)> {
    who.require(ws, Role::Editor)?;
    let item = item(&who.app, id)?;
    if !item.listed() {
        return Err(if item.owned(&who) { ApiError::new(409, "Seule une compétence publiée peut être installée.") } else { ApiError::missing("Compétence introuvable dans le catalogue.") });
    }
    let v = published(&who.app, &item)?;
    if let Some(copy) = copies(&who, ws)?.iter().find(|c| c.item_id == Some(id)) {
        return Err(ApiError::new(409, json!({"message": format!("« {} » est déjà installée ici.", item.name), "skill_id": copy.id})));
    }
    let space = skills::can_share(&who, ws)?.then_some(ws);
    let new = skills::insert(&who.app, who.user.id, space, &v.content, true, "catalog", Some((id, v.id, &v.hash)))?;
    Ok((StatusCode::CREATED, with_state(&who, ws, new, &item, v.number)?))
}

/// Connecteurs du catalogue installés dans l'espace (table de mcp.rs).
fn connectors(app: &App, ws: i64) -> Result<Vec<Value>> {
    app.db.all("SELECT id, name, connector_id FROM mcp_servers WHERE workspace_id = ? AND connector_id IS NOT NULL ORDER BY name", [ws],
               |r| Ok(json!({"server_id": r.get::<_, i64>(0)?, "name": r.get::<_, String>(1)?, "item_id": r.get::<_, i64>(2)?})))
}

async fn installed(who: Member, Path(ws): Path<i64>) -> Result<Json<Value>> {
    who.require(ws, Role::Viewer)?;
    let app = &who.app;
    let number = |id: Option<i64>| -> Result<Option<i64>> { Ok(match id { Some(id) => app.db.one("SELECT number FROM catalog_skill_versions WHERE id = ?", [id], |r| r.get(0))?, None => None }) };
    let mut out = vec![];
    for copy in copies(&who, ws)? {
        let Some(item) = app.db.one("SELECT * FROM catalog_skills WHERE id = ?", [copy.item_id], read_item)? else { continue };
        let mut row = state(&copy, &item)?;
        (row["item_id"], row["name"], row["version"]) = (json!(item.id), json!(item.name), json!(number(copy.version_id)?));
        row["latest_version"] = json!(if item.listed() { number(item.published)? } else { None });
        out.push(row);
    }
    Ok(Json(json!({"installed": out, "connectors": connectors(app, ws)?})))
}

async fn preview(who: Member, Path((ws, id)): Path<(i64, i64)>) -> Result<Json<Value>> {
    let (copy, item) = copy(&who, ws, id)?;
    let mine = copy.version_id.map(|v| version_row(&who.app, v)).transpose()?;
    let old = mine.as_ref().map(|v| &v.content);
    let mut out = state(&copy, &item)?;
    (out["item_id"], out["version"], out["latest"], out["changes"]) = (json!(item.id), json!(mine.as_ref().map(|v| v.number)), Value::Null, json!([]));
    out["local_changes"] = if old.is_some() && old != Some(&copy.content) { json!(changes(old, &copy.content)?) } else { json!([]) };
    if item.listed() {
        let latest = published(&who.app, &item)?;
        out["latest"] = json!({"version_id": latest.id, "number": latest.number, "note": latest.note, "published_at": latest.reviewed.map(iso)});
        if Some(latest.id) != copy.version_id { out["changes"] = json!(changes(old, &latest.content)?); }
    }
    Ok(Json(out))
}

#[derive(Deserialize)]
struct Update { version_id: i64, #[serde(default)] overwrite: bool }

/// Installe la version que la personne vient de relire, et seulement celle-là.
async fn update(who: Member, Path((ws, id)): Path<(i64, i64)>, Body(body): Body<Update>) -> Result<Json<Value>> {
    let (copy, item) = copy(&who, ws, id)?;
    if !skills::can_edit(&who, ws, &copy)? { return Err(ApiError::forbidden("Vous n'avez pas le droit de modifier cette compétence partagée.")); }
    if !item.listed() { return Err(ApiError::new(409, format!("Cette compétence n'est plus dans le catalogue. {}", item.reason.as_deref().unwrap_or("")).trim().to_string())); }
    let latest = published(&who.app, &item)?;
    if body.version_id != latest.id {
        return Err(ApiError::new(409, json!({"code": "stale", "message": "Une version plus récente vient d'être publiée. Relisez-la d'abord.", "latest_version_id": latest.id})));
    }
    let modified = Some(hash(&copy.content)?) != copy.hash;
    if copy.version_id == Some(latest.id) && !modified { return Err(ApiError::new(409, "Cette version est déjà installée.")); }
    if modified && !body.overwrite {
        return Err(ApiError::new(409, json!({"code": "modified", "message": "Cette copie a été modifiée ici. La mise à jour remplacera ces changements."})));
    }
    lint(&latest.content).pass("Cette version ne passe plus les vérifications.")?;
    skills::replace(&who.app, &copy, &latest.content, copy.enabled, Some((latest.id, &latest.hash)))?;
    with_state(&who, ws, id, &item, latest.number)
}
