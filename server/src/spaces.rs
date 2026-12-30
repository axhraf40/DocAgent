//! Espaces de travail et leurs membres.
use std::collections::HashMap;

use axum::{Json, Router, extract::Path, http::StatusCode, routing::{get, patch}};
use reqwest::Method;
use rusqlite::{OptionalExtension, Row, Transaction, params};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{App, caller::{Anyone, HOME, Member, Role}, db::{iso, now, parsed}, error::{ApiError, Result}, me::Body, text::clip};

/// Les tables workspaces et members sont déclarées dans caller.rs, qui vérifie les droits.
pub const SCHEMA: &str = "";

const MAX_SPACES: i64 = 100;
const MAX_TEXT: usize = 20_000;

pub fn routes() -> Router<App> {
    Router::new().route("/workspaces", get(list).post(create)).route("/workspaces/summary", get(summary))
        .route("/workspaces/{id}", get(one).put(update).delete(remove))
        .route("/workspaces/{id}/members", get(members).post(add_member))
        .route("/workspaces/{id}/members/{user_id}", patch(change_role).delete(remove_member))
}

struct Space { id: i64, name: String, description: Option<String>, system_prompt: Option<String>, settings: Value, created_at: f64, updated_at: f64 }

fn read(r: &Row) -> rusqlite::Result<Space> {
    Ok(Space { id: r.get("id")?, name: r.get("name")?, description: r.get("description")?, system_prompt: r.get("system_prompt")?,
               settings: parsed(&r.get::<_, String>("settings")?), created_at: r.get("created_at")?, updated_at: r.get("updated_at")? })
}

type States = Option<HashMap<String, &'static str>>;

/// Espaces que cette personne peut ouvrir, avec son rôle.
fn spaces(who: &Anyone) -> Result<Vec<(Space, Role)>> {
    let mut out = vec![];
    for space in who.app.db.all("SELECT * FROM workspaces ORDER BY updated_at DESC, id", [], read)? {
        if let Some(role) = who.app.role(&who.user, space.id)? { out.push((space, role)); }
    }
    Ok(out)
}

/// État de chaque document de la bibliothèque. None tant que l'assistant ne répond pas : la liste des espaces s'ouvre quand même.
async fn states(app: &App) -> States {
    let _ = app.all_documents(HOME).await; // l'espace commun adopte les documents sans espace
    app.worker.documents().await.map(|all| all.into_iter().map(|d| { let shown = crate::documents::state(&d).0; (d.id, shown) }).collect()).ok()
}

/// Nombre de documents visibles, et combien sont prêts. Même règle que Anyone::documents.
fn tally(who: &Anyone, ws: i64, role: Role, states: &States) -> Result<(usize, usize)> {
    let me = if who.user.is_guest() { 0 } else { who.user.id };
    let ids: Vec<String> = who.app.db.all("SELECT doc_id FROM workspace_documents WHERE workspace_id = ? AND (access = 'workspace' OR ? OR uploaded_by = ?)",
                                          params![ws, role == Role::Owner, me], |r| r.get(0))?;
    let Some(states) = states else { return Ok((ids.len(), 0)) };
    let known: Vec<&&str> = ids.iter().filter_map(|id| states.get(id)).collect();
    Ok((known.len(), known.iter().filter(|s| ***s == "indexed").count()))
}

fn describe(who: &Anyone, s: &Space, role: Role, states: &States) -> Result<Value> {
    let (total, ready) = tally(who, s.id, role, states)?;
    let set = |name: &str| s.settings[name].clone();
    let on = |name: &str| s.settings[name].as_bool().unwrap_or(false);
    Ok(json!({
        "id": s.id, "name": s.name, "description": s.description, "system_prompt": s.system_prompt, "kg_language": null, "kg_entity_types": null,
        "document_count": total, "indexed_count": ready, "created_at": iso(s.created_at), "updated_at": iso(s.updated_at), "role": role.name(),
        "chat_provider": null, "chat_model": set("chat_model"), "has_api_key": false, "monthly_budget_usd": null, "budget_action": null, "redact_pii_at_index": false,
        "retention_days": null, "allow_web_search": on("allow_web_search"), "allow_code_execution": false, "web_allowed_domains": set("web_allowed_domains"),
    }))
}

async fn list(who: Anyone) -> Result<Json<Vec<Value>>> {
    let states = states(&who.app).await;
    Ok(Json(spaces(&who)?.iter().map(|(s, role)| describe(&who, s, *role, &states)).collect::<Result<_>>()?))
}

async fn summary(who: Anyone) -> Result<Json<Vec<Value>>> {
    let states = states(&who.app).await;
    let mut all = spaces(&who)?;
    all.sort_by_key(|(s, _)| crate::text::plain(&s.name));
    Ok(Json(all.iter().map(|(s, role)| Ok(json!({"id": s.id, "name": s.name, "document_count": tally(&who, s.id, *role, &states)?.0}))).collect::<Result<_>>()?))
}

async fn show(who: &Anyone, ws: i64) -> Result<Value> {
    let role = who.require(ws, Role::Viewer)?;
    let space = who.app.db.one("SELECT * FROM workspaces WHERE id = ?", [ws], read)?.ok_or_else(|| ApiError::missing("Espace introuvable."))?;
    describe(who, &space, role, &states(&who.app).await)
}

async fn one(who: Anyone, Path(ws): Path<i64>) -> Result<Json<Value>> { Ok(Json(show(&who, ws).await?)) }

fn check_name(name: &str) -> Result<String> {
    let name = clip(name, 255);
    if name.is_empty() { return Err(ApiError::new(422, "Donnez un nom à l'espace.")); }
    Ok(name)
}

fn check_length(text: &str) -> Result<&str> {
    if text.chars().count() > MAX_TEXT { return Err(ApiError::new(422, format!("Ce texte dépasse {MAX_TEXT} caractères."))); }
    Ok(text.trim())
}

#[derive(Deserialize)]
struct SpaceIn { name: String, description: Option<String> }

async fn create(who: Member, Body(b): Body<SpaceIn>) -> Result<(StatusCode, Json<Value>)> {
    let (name, at) = (check_name(&b.name)?, now());
    let description = b.description.as_deref().map(check_length).transpose()?.filter(|d| !d.is_empty());
    let id = who.app.db.transaction(|t| {
        let mine: i64 = t.query_row("SELECT COUNT(*) FROM workspaces WHERE created_by = ?", [who.user.id], |r| r.get(0))?;
        if mine >= MAX_SPACES { return Err(ApiError::bad("Vous avez déjà créé beaucoup d'espaces. Supprimez-en un d'abord.")); }
        t.execute("INSERT INTO workspaces (name, description, created_by, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?4)", params![name, description, who.user.id, at])?;
        let id = t.last_insert_rowid();
        t.execute("INSERT INTO members VALUES (?, ?, 'owner', ?)", params![id, who.user.id, at])?;
        Ok(id)
    })?;
    Ok((StatusCode::CREATED, Json(show(&who, id).await?)))
}

/// Réglages que seul un propriétaire change.
const OWNER_SETTINGS: [&str; 3] = ["chat_model", "allow_web_search", "web_allowed_domains"];
/// Réglages de NexusRAG liés à des modèles payants ou à des traitements que DocAgent n'a pas. Les activer est refusé, pas ignoré.
const ABSENT: [&str; 8] = ["kg_language", "kg_entity_types", "chat_provider", "chat_api_key", "monthly_budget_usd", "redact_pii_at_index", "retention_days", "allow_code_execution"];

fn off(value: &Value) -> bool { matches!(value, Value::Null | Value::Bool(false)) || value == "" || value.as_f64() == Some(0.0) || value.as_array().is_some_and(Vec::is_empty) }

fn check_setting(name: &str, value: &Value) -> Result<Value> {
    let wrong = || ApiError::new(422, "Un réglage de l'espace n'est pas valide.");
    if off(value) { return Ok(Value::Null); }
    match name {
        "allow_web_search" => value.as_bool().map(Value::from).ok_or_else(wrong),
        "web_allowed_domains" => {
            let domains: Vec<String> = value.as_array().ok_or_else(wrong)?.iter().map(|v| v.as_str().map(|d| d.trim().to_lowercase())).collect::<Option<_>>().ok_or_else(wrong)?;
            let valid = |d: &String| d.len() <= 253 && d.contains('.') && !d.starts_with('.') && !d.ends_with('.') && d.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
            if domains.len() > 64 || !domains.iter().all(valid) { return Err(ApiError::bad("Écrivez des noms de site, par exemple has-sante.fr.")); }
            Ok(json!(domains))
        }
        _ => Ok(clip(value.as_str().ok_or_else(wrong)?, 200).into()),
    }
}

async fn update(who: Member, Path(ws): Path<i64>, Body(b): Body<Map<String, Value>>) -> Result<Json<Value>> {
    // null veut dire « inchangé ».
    let given: Vec<(&str, &Value)> = b.iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.as_str(), v)).collect();
    let for_owner = given.iter().any(|(k, _)| OWNER_SETTINGS.contains(k) || ABSENT.contains(k) || *k == "budget_action" || *k == "clear_budget");
    // L'espace commun est ouvert à tous les comptes : seul un propriétaire change son nom ou ses consignes.
    who.require(ws, if for_owner || ws == HOME { Role::Owner } else { Role::Editor })?;
    if given.iter().any(|(k, v)| ABSENT.contains(k) && !off(v)) { return Err(ApiError::bad("Ce réglage n'existe pas dans DocAgent.")); }
    let text = |name: &str| -> Result<Option<&str>> {
        given.iter().find(|(k, _)| *k == name).map(|(_, v)| v.as_str().ok_or_else(|| ApiError::new(422, "Un réglage de l'espace n'est pas valide."))).transpose()
    };
    let name = text("name")?.map(check_name).transpose()?;
    let (description, prompt) = (text("description")?.map(check_length).transpose()?, text("system_prompt")?.map(check_length).transpose()?);
    let settings: Vec<(&str, Value)> = given.iter().filter(|(k, _)| OWNER_SETTINGS.contains(k)).map(|(k, v)| Ok((*k, check_setting(k, v)?))).collect::<Result<_>>()?;
    if let Some((_, model)) = settings.iter().find(|(k, v)| *k == "chat_model" && !v.is_null()) {
        let known = who.app.worker.models().await?;
        if !known["models"].as_array().is_some_and(|all| all.contains(model)) { return Err(ApiError::bad("Ce modèle n'est pas proposé.")); }
    }
    who.app.db.transaction(|t| {
        // Relit les réglages ici : deux personnes peuvent en changer un chacune sans s'effacer.
        let space = t.query_row("SELECT * FROM workspaces WHERE id = ?", [ws], read).optional()?.ok_or_else(|| ApiError::missing("Espace introuvable."))?;
        let mut saved = space.settings.as_object().cloned().unwrap_or_default();
        for (k, v) in settings { if v.is_null() { saved.remove(k); } else { saved.insert(k.into(), v); } }
        let optional = |new: Option<&str>, old: Option<String>| match new { Some(text) => Some(text.to_string()).filter(|x| !x.is_empty()), None => old };
        t.execute("UPDATE workspaces SET name = ?, description = ?, system_prompt = ?, settings = ?, updated_at = ? WHERE id = ?",
                  params![name.unwrap_or(space.name), optional(description, space.description), optional(prompt, space.system_prompt), Value::Object(saved).to_string(), now(), ws])?;
        Ok(())
    })?;
    Ok(Json(show(&who, ws).await?))
}

/// Supprime l'espace, ses conversations et les documents qu'aucun autre espace n'utilise.
async fn remove(who: Member, Path(ws): Path<i64>) -> Result<StatusCode> {
    who.require(ws, Role::Owner)?;
    if ws == HOME { return Err(ApiError::new(409, "L'espace commun ne peut pas être supprimé.")); }
    // Les fichiers d'abord : si l'assistant ne répond pas, rien n'est perdu et l'espace commun n'adopte pas de document privé.
    let alone: Vec<String> = who.app.db.all("SELECT doc_id FROM workspace_documents d WHERE workspace_id = ?1 \
                                             AND NOT EXISTS (SELECT 1 FROM workspace_documents o WHERE o.doc_id = d.doc_id AND o.workspace_id <> ?1)", [ws], |r| r.get(0))?;
    if !alone.is_empty() {
        for d in who.app.worker.documents().await?.into_iter().filter(|d| alone.contains(&d.id)) {
            who.app.worker.send(who.app.worker.request(Method::DELETE, &format!("/documents/{}", d.id))).await?;
            who.app.db.run("DELETE FROM documents WHERE doc_id = ?", [&d.id])?;
        }
    }
    who.app.db.transaction(|t| {
        t.execute("DELETE FROM workspaces WHERE id = ?", [ws])?;
        Ok(())
    })?;
    Ok(StatusCode::NO_CONTENT)
}

// Membres

/// Dans l'espace commun, ouvert à tous les comptes, seul un propriétaire voit les adresses des autres.
fn member_list(who: &Anyone, ws: i64) -> Result<Json<Vec<Value>>> {
    let all = ws != HOME || who.require(ws, Role::Viewer)? == Role::Owner;
    Ok(Json(who.app.db.all("SELECT u.id, u.email, u.name, m.role, m.created_at FROM members m JOIN users u ON u.id = m.user_id \
                            WHERE m.workspace_id = ? AND (? OR u.id = ?) ORDER BY u.email, u.id", params![ws, all, who.user.id],
        |r| Ok(json!({"user_id": r.get::<_, i64>(0)?, "email": r.get::<_, String>(1)?, "name": r.get::<_, String>(2)?, "role": r.get::<_, String>(3)?, "created_at": iso(r.get(4)?)})))?))
}

async fn members(who: Member, Path(ws): Path<i64>) -> Result<Json<Vec<Value>>> {
    who.require(ws, Role::Viewer)?;
    member_list(&who, ws)
}

fn viewer() -> String { "viewer".into() }
#[derive(Deserialize)]
struct MemberIn { email: String, #[serde(default = "viewer")] role: String }
#[derive(Deserialize)]
struct RoleIn { role: String }

fn parse_role(name: &str) -> Result<Role> { Role::parse(name).ok_or_else(|| ApiError::new(422, "Ce rôle n'existe pas.")) }

async fn add_member(who: Member, Path(ws): Path<i64>, Body(b): Body<MemberIn>) -> Result<(StatusCode, Json<Vec<Value>>)> {
    who.require(ws, Role::Owner)?;
    let role = parse_role(&b.role)?;
    // Une même adresse peut avoir deux comptes. Celui de Google passe d'abord : Google a vérifié l'adresse.
    let user: i64 = who.app.db.one("SELECT id FROM users WHERE email = ? AND provider IN ('google', 'local') ORDER BY provider LIMIT 1", [b.email.trim().to_lowercase()], |r| r.get(0))?
        .ok_or_else(|| ApiError::missing("Aucun compte n'a cette adresse. Cette personne doit d'abord créer un compte."))?;
    if who.app.db.run("INSERT OR IGNORE INTO members VALUES (?, ?, ?, ?)", params![ws, user, role.name(), now()])? == 0 {
        return Err(ApiError::new(409, "Cette personne est déjà membre. Changez plutôt son rôle."));
    }
    Ok((StatusCode::CREATED, member_list(&who, ws)?))
}

/// Refuse de laisser un espace sans propriétaire. L'espace commun a toujours l'administrateur.
fn keep_an_owner(t: &Transaction, ws: i64, user_id: i64) -> Result<()> {
    let role: String = t.query_row("SELECT role FROM members WHERE workspace_id = ? AND user_id = ?", [ws, user_id], |r| r.get(0)).optional()?
        .ok_or_else(|| ApiError::missing("Cette personne n'est pas membre de l'espace."))?;
    let others: i64 = t.query_row("SELECT COUNT(*) FROM members WHERE workspace_id = ? AND role = 'owner' AND user_id <> ?", [ws, user_id], |r| r.get(0))?;
    if ws != HOME && role == "owner" && others == 0 { return Err(ApiError::new(409, "Un espace doit garder au moins un propriétaire.")); }
    Ok(())
}

async fn change_role(who: Member, Path((ws, user_id)): Path<(i64, i64)>, Body(b): Body<RoleIn>) -> Result<Json<Vec<Value>>> {
    who.require(ws, Role::Owner)?;
    let role = parse_role(&b.role)?;
    who.app.db.transaction(|t| {
        if role != Role::Owner { keep_an_owner(t, ws, user_id)?; }
        if t.execute("UPDATE members SET role = ? WHERE workspace_id = ? AND user_id = ?", params![role.name(), ws, user_id])? == 0 {
            return Err(ApiError::missing("Cette personne n'est pas membre de l'espace."));
        }
        Ok(())
    })?;
    member_list(&who, ws)
}

/// Un propriétaire retire n'importe qui ; chacun peut partir.
async fn remove_member(who: Member, Path((ws, user_id)): Path<(i64, i64)>) -> Result<StatusCode> {
    who.require(ws, if user_id == who.user.id { Role::Viewer } else { Role::Owner })?;
    who.app.db.transaction(|t| {
        keep_an_owner(t, ws, user_id)?;
        t.execute("DELETE FROM members WHERE workspace_id = ? AND user_id = ?", [ws, user_id])?;
        Ok(())
    })?;
    Ok(StatusCode::NO_CONTENT)
}
