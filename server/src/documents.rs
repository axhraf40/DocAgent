//! Documents d'un espace. L'assistant garde les fichiers et les lit ; le site décide qui peut les voir, les ajouter et les retirer.
use std::{collections::{HashMap, HashSet}, time::Duration};

use axum::{Json, Router, body::Body, extract::{DefaultBodyLimit, Multipart, Path, multipart::MultipartError}, http::{StatusCode, header}, response::Response, routing::{get, post}};
use reqwest::Method;
use rusqlite::params;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{App, caller::{Anyone, DocRef, Member, Role}, db::{iso, now}, error::{ApiError, Result}, notifications::Notice, text::clip, worker::LibraryDocument};

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS document_names (id INTEGER PRIMARY KEY REFERENCES workspace_documents (id) ON DELETE CASCADE, name TEXT NOT NULL);
";

const MAX_MEGABYTES: usize = 100;
/// Mêmes formats que check_file dans docagent/ingestion.py, qui vérifie en plus le contenu du fichier.
const EXTENSIONS: [&str; 5] = ["pdf", "png", "jpg", "jpeg", "webp"];
const WATCH: Duration = Duration::from_secs(5);

pub fn routes() -> Router<App> {
    Router::new()
        .route("/documents/workspace/{ws}", get(list))
        .route("/documents/upload/{ws}", post(upload).layer(DefaultBodyLimit::max((MAX_MEGABYTES + 1) << 20)))
        .route("/documents/corpus/{ws}", post(add_corpus))
        .route("/documents/{id}", get(read).patch(change).delete(delete))
        .route("/documents/{id}/access", get(access).put(set_access))
        .route("/documents/{id}/markdown", get(markdown))
        .route("/documents/{id}/file", get(file))
        .route("/documents/{id}/pages/{page}", get(page))
        .route("/documents/{id}/pages/{page}/image", get(image))
        .route("/rag/process/{id}", post(process))
}

// Ce que l'interface affiche

/// État montré à l'utilisateur, avec son explication. Un texte déjà consultable suffit pour « indexed ».
pub fn state(d: &LibraryDocument) -> (&'static str, String) {
    match d.status.as_str() {
        "en_cours" => ("indexing", String::new()),
        "pret" => ("indexed", String::new()),
        _ if d.pages_done == 0 => ("failed", if d.message.is_empty() { "Aucune page de ce document n'a pu être lue.".into() } else { d.message.clone() }),
        _ => {
            let s = if d.pages_read > 1 { "s" } else { "" };
            let read = format!("{} page{s} sur {} lue{s} par le modèle de vision.", d.pages_read, d.useful_pages);
            ("indexed", format!("{read} {}", d.message).trim().into())
        }
    }
}

fn manages(who: &Anyone, d: &DocRef) -> Result<bool> {
    let role = who.app.role(&who.user, d.workspace_id)?;
    Ok(!who.user.is_guest() && (role == Some(Role::Owner) || (role == Some(Role::Editor) && d.uploaded_by == Some(who.user.id))))
}

fn given_name(app: &App, id: i64) -> Result<Option<String>> { app.db.one("SELECT name FROM document_names WHERE id = ?", [id], |r| r.get(0)) }

/// Type V2DocumentInfo de l'interface, avec l'avancement de la lecture et la source du document.
fn view(who: &Anyone, d: &DocRef, l: &LibraryDocument) -> Result<Value> {
    let (status, message) = state(l);
    let more = |name: &str| l.more.get(name).cloned().unwrap_or(Value::Null);
    Ok(json!({
        "id": d.id, "workspace_id": d.workspace_id, "filename": l.name, "original_filename": l.name,
        "display_name": given_name(&who.app, d.id)?.unwrap_or_else(|| l.label.clone()),
        "file_type": l.name.rsplit_once('.').map_or("", |(_, e)| e).to_lowercase(), "file_size": l.size,
        "status": status, "error_message": (!message.is_empty()).then_some(message), "chunk_count": l.pages_done,
        "created_at": iso(d.created_at), "updated_at": iso(d.updated_at), "access": d.access, "uploaded_by": d.uploaded_by,
        "page_count": l.pages, "image_count": l.figures, "table_count": l.tables, "pages_read": l.pages_read, "useful_pages": l.useful_pages,
        "title": more("title"), "publisher": more("publisher"), "date": more("date"), "url": more("url"), "note": more("note"),
        "origin": l.origin, "language": l.language, "example": !l.corpus.is_empty(), "can_edit": manages(who, d)?,
    }))
}

/// Un document que cette personne peut lire, et ce que la bibliothèque en sait.
async fn find(who: &Anyone, id: i64) -> Result<(DocRef, LibraryDocument)> {
    let d = who.document(id).await?;
    let l = who.app.worker.documents().await?.into_iter().find(|l| l.id == d.doc_id).ok_or_else(|| ApiError::missing("Document introuvable."))?;
    Ok((d, l))
}

async fn find_mine(who: &Anyone, id: i64) -> Result<(DocRef, LibraryDocument)> {
    let (d, l) = find(who, id).await?;
    if !manages(who, &d)? { return Err(ApiError::forbidden("Seul le compte qui a ajouté ce document, ou le propriétaire de l'espace, peut le modifier.")); }
    Ok((d, l))
}

async fn list(who: Anyone, Path(ws): Path<i64>) -> Result<Json<Vec<Value>>> {
    let (mine, library) = (who.documents(ws).await?, who.app.worker.documents().await?);
    let library: HashMap<&str, &LibraryDocument> = library.iter().map(|l| (l.id.as_str(), l)).collect();
    mine.iter().rev().filter_map(|d| library.get(d.doc_id.as_str()).map(|l| view(&who, d, l))).collect::<Result<_>>().map(Json)
}

async fn read(who: Anyone, Path(id): Path<i64>) -> Result<Json<Value>> {
    let (d, l) = find(&who, id).await?;
    view(&who, &d, &l).map(Json)
}

// Ajout, lecture et retrait

/// Travail en cours sur la bibliothèque, partagé par toutes les pages ouvertes.
#[derive(Default)]
struct Work {
    /// Un seul ajout ou retrait à la fois : un document et son espace vont ensemble.
    turn: tokio::sync::Mutex<()>,
    /// Documents dont on attend la fin de lecture, avec la personne à prévenir.
    reading: std::sync::Mutex<HashMap<i64, (DocRef, i64)>>,
}

struct Form { name: String, access: String, data: Vec<u8> }

async fn read_form(mut form: Multipart) -> Result<Form> {
    let too_big = || ApiError::new(413, format!("Ce fichier est trop lourd. La limite est de {MAX_MEGABYTES} Mo."));
    let cut = |e: MultipartError| if e.status() == StatusCode::PAYLOAD_TOO_LARGE { too_big() } else { ApiError::bad("L'envoi du fichier a été interrompu.") };
    let mut out = Form { name: String::new(), access: "workspace".into(), data: vec![] };
    while let Some(mut field) = form.next_field().await.map_err(cut)? {
        match field.name() {
            Some("file") => {
                out.name = field.file_name().unwrap_or("").rsplit(['/', '\\']).next().unwrap_or("").chars().filter(|c| !c.is_control()).collect();
                while let Some(part) = field.chunk().await.map_err(cut)? {
                    out.data.extend_from_slice(&part);
                    if out.data.len() > MAX_MEGABYTES << 20 { return Err(too_big()); }
                }
            }
            Some("access") => out.access = field.text().await.map_err(cut)?,
            _ => {}
        }
    }
    let (stem, ext) = out.name.rsplit_once('.').unwrap_or((&out.name, ""));
    if !EXTENSIONS.contains(&ext.to_lowercase().as_str()) { return Err(ApiError::bad("Format non pris en charge. Déposez un PDF ou une image PNG, JPEG ou WebP.")); }
    out.name = format!("{}.{ext}", stem.chars().take(200).collect::<String>());
    if out.data.is_empty() { return Err(ApiError::bad("Ce fichier est vide.")); }
    check_access(&out.access)?;
    Ok(out)
}

fn check_access(access: &str) -> Result<()> {
    if matches!(access, "workspace" | "restricted") { Ok(()) } else { Err(ApiError::bad("Choisissez un accès : tout l'espace, ou restreint.")) }
}

async fn upload(who: Member, Path(ws): Path<i64>, form: Multipart) -> Result<Json<Value>> {
    who.require(ws, Role::Editor)?;
    let form = read_form(form).await?;
    let doc_id = hex::encode(Sha256::digest(&form.data))[..16].to_string(); // même numéro que dans docagent/library.py
    let (app, work) = (&who.app, who.app.shared::<Work>());
    let _turn = work.turn.lock().await;

    let in_library = app.worker.documents().await?.iter().any(|l| l.id == doc_id);
    if !in_library { app.db.run("DELETE FROM workspace_documents WHERE doc_id = ?", [&doc_id])?; } // reste d'un ajout interrompu
    let here = "SELECT id FROM workspace_documents WHERE workspace_id = ? AND doc_id = ?";
    let known: Option<i64> = app.db.one(here, params![ws, doc_id], |r| r.get(0))?;
    if let Some(id) = known && who.document(id).await.is_err_and(|e| e.status == 404) {
        return Err(ApiError::new(409, "Ce document est déjà dans l'espace, avec un accès restreint. Demandez l'accès au propriétaire de l'espace."));
    }
    // La ligne est écrite avant l'envoi : sinon l'espace commun pourrait adopter ce document, et le montrer à tous.
    let at = now();
    app.db.run("INSERT OR IGNORE INTO workspace_documents (workspace_id, doc_id, uploaded_by, access, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?)",
               params![ws, doc_id, who.user.id, form.access, at, at])?;
    let id: i64 = app.db.one(here, params![ws, doc_id], |r| r.get(0))?.ok_or_else(|| ApiError::missing("Espace introuvable."))?;
    let request = app.worker.request(Method::POST, "/documents").query(&[("name", &form.name)]).body(form.data);
    if let Err(refused) = app.worker.send(request).await {
        if known.is_none() { app.db.run("DELETE FROM workspace_documents WHERE id = ?", [id])?; }
        return Err(refused);
    }
    if !in_library { app.db.run("INSERT OR REPLACE INTO documents (doc_id, user_id) VALUES (?, ?)", params![doc_id, who.user.id])?; }
    let (d, l) = find(&who, id).await?;
    watch(app, &d, &l, who.user.id);
    let mut out = view(&who, &d, &l)?;
    out["message"] = if known.is_some() { "Ce document est déjà dans l'espace." } else { "Document ajouté. Sa lecture commence." }.into();
    Ok(Json(out))
}

/// Ajoute les documents d'exemple de la HAS. Ils sont publics et n'appartiennent à personne.
async fn add_corpus(who: Member, Path(ws): Path<i64>) -> Result<Json<Value>> {
    who.require(ws, Role::Editor)?;
    let work = who.app.shared::<Work>();
    let _turn = work.turn.lock().await;
    let app = &who.app;
    app.worker.send(app.worker.request(Method::POST, "/corpus")).await?;
    let library = app.worker.documents().await?;
    let (at, mut added) = (now(), 0);
    for l in library.iter().filter(|l| !l.corpus.is_empty()) {
        added += app.db.run("INSERT OR IGNORE INTO workspace_documents (workspace_id, doc_id, created_at, updated_at) VALUES (?, ?, ?, ?)", params![ws, l.id, at, at])?;
    }
    for d in app.all_documents(ws).await? {
        if let Some(l) = library.iter().find(|l| l.id == d.doc_id && !l.corpus.is_empty()) { watch(app, &d, l, who.user.id); }
    }
    Ok(Json(json!({ "added": added })))
}

/// Reprend la lecture d'un document incomplet, sans relire les pages déjà lues. Rien n'est effacé : tout éditeur peut le faire.
async fn process(who: Member, Path(id): Path<i64>) -> Result<Json<Value>> {
    let (d, mut l) = find(&who, id).await?;
    who.require(d.workspace_id, Role::Editor)?;
    let mut message = if l.status == "pret" { "Toutes les pages sont déjà lues." } else { "La lecture est en cours." };
    if !matches!(l.status.as_str(), "pret" | "en_cours") {
        who.app.worker.send(who.app.worker.request(Method::POST, &format!("/documents/{}/resume", l.id))).await?;
        l = find(&who, id).await?.1;
        message = "La lecture reprend.";
    }
    watch(&who.app, &d, &l, d.uploaded_by.unwrap_or(who.user.id));
    Ok(Json(json!({"document_id": id, "status": state(&l).0, "chunk_count": l.pages_done, "message": message})))
}

/// Prévient cette personne quand la lecture se termine. Une seule boucle, qui s'arrête dès qu'aucun document n'est en cours.
fn watch(app: &App, d: &DocRef, l: &LibraryDocument, user: i64) {
    if l.status != "en_cours" { return; }
    let (app, work) = (app.clone(), app.shared::<Work>());
    let asleep = {
        let mut reading = work.reading.lock().unwrap_or_else(|e| e.into_inner());
        let asleep = reading.is_empty();
        reading.insert(d.id, (d.clone(), user));
        asleep
    };
    if !asleep { return; }
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(WATCH).await;
            let Ok(library) = app.worker.documents().await else { continue };
            let busy: HashSet<&str> = library.iter().filter(|l| l.status == "en_cours").map(|l| l.id.as_str()).collect();
            let mut reading = work.reading.lock().unwrap_or_else(|e| e.into_inner());
            for (_, (d, user)) in reading.extract_if(|_, (d, _)| !busy.contains(d.doc_id.as_str())) {
                if let Some(l) = library.iter().find(|l| l.id == d.doc_id) { tell(&app, &d, l, user); }
            }
            if reading.is_empty() { return; }
        }
    });
}

fn tell(app: &App, d: &DocRef, l: &LibraryDocument, user: i64) {
    let name = given_name(app, d.id).ok().flatten().unwrap_or_else(|| l.label.clone());
    let (status, message) = state(l);
    let (kind, title) = if status == "failed" { ("ingest.failed", format!("« {name} » n'a pas pu être lu")) } else { ("ingest.done", format!("« {name} » est prêt")) };
    let sent = app.notify(&[user], Notice {
        kind, title, body: if message.is_empty() { "Vous pouvez poser vos questions dessus.".into() } else { message }, workspace_id: Some(d.workspace_id),
        link: format!("/w/{}/documents?src=d:{}&tab=source", d.workspace_id, d.id), data: json!({"document_id": d.id}), key: format!("{kind}:{}", d.workspace_id),
    });
    if let Err(e) = sent { tracing::warn!("notification : {}", e.message()); }
}

/// Retire un document de son espace, et de la bibliothèque si aucun autre espace ne le garde.
async fn remove(app: &App, d: &DocRef) -> Result<()> {
    let work = app.shared::<Work>();
    let _turn = work.turn.lock().await;
    if app.db.one("SELECT 1 FROM workspace_documents WHERE doc_id = ? AND id <> ?", params![d.doc_id, d.id], |_| Ok(()))?.is_none() {
        match app.worker.send(app.worker.request(Method::DELETE, &format!("/documents/{}", d.doc_id))).await {
            Err(e) if e.status != 404 => return Err(e),
            _ => app.db.run("DELETE FROM documents WHERE doc_id = ?", [&d.doc_id])?,
        };
    }
    // La ligne part en dernier : l'espace commun n'adopte ainsi jamais un document en cours de retrait.
    app.db.run("DELETE FROM workspace_documents WHERE id = ?", [d.id])?;
    Ok(())
}

async fn delete(who: Member, Path(id): Path<i64>) -> Result<StatusCode> {
    let (d, _) = find_mine(&who, id).await?;
    remove(&who.app, &d).await?;
    Ok(StatusCode::NO_CONTENT)
}

// Nom, source et accès

#[derive(Deserialize)]
struct Change { display_name: Option<String>, title: Option<String>, publisher: Option<String>, date: Option<String>, url: Option<String> }

async fn change(who: Member, Path(id): Path<i64>, Json(change): Json<Change>) -> Result<Json<Value>> {
    let (d, l) = find_mine(&who, id).await?;
    let app = &who.app;
    if change.title.is_some() || change.publisher.is_some() || change.date.is_some() || change.url.is_some() {
        if !l.corpus.is_empty() { return Err(ApiError::bad("La source des documents d'exemple de la HAS est déjà vérifiée : elle ne se modifie pas.")); }
        // La source est commune à tous les espaces qui gardent ce fichier.
        let shared = app.db.one("SELECT 1 FROM workspace_documents WHERE doc_id = ? AND id <> ?", params![d.doc_id, d.id], |_| Ok(()))?.is_some();
        let first: Option<i64> = app.db.one("SELECT user_id FROM documents WHERE doc_id = ?", [&d.doc_id], |r| r.get(0))?;
        if shared && !who.admin && first != Some(who.user.id) { return Err(ApiError::forbidden("Seul le compte qui a ajouté ce fichier en premier peut changer sa source.")); }
        let field = |new: &Option<String>, name: &str, limit| clip(new.as_deref().or_else(|| l.more.get(name).and_then(Value::as_str)).unwrap_or(""), limit);
        let url = field(&change.url, "url", 2001);
        if url.chars().count() > 2000 { return Err(ApiError::bad("Ce lien est trop long.")); }
        let body = json!({"title": field(&change.title, "title", 200), "publisher": field(&change.publisher, "publisher", 120), "date": field(&change.date, "date", 120), "url": url});
        app.worker.send(app.worker.request(Method::PUT, &format!("/documents/{}/reference", l.id)).json(&body)).await?;
    }
    if let Some(name) = &change.display_name {
        let name = clip(name, 255);
        // Un nom vide revient au titre du document.
        if name.is_empty() { app.db.run("DELETE FROM document_names WHERE id = ?", [id])? } else { app.db.run("INSERT OR REPLACE INTO document_names VALUES (?, ?)", params![id, name])? };
    }
    app.db.run("UPDATE workspace_documents SET updated_at = ? WHERE id = ?", params![now(), id])?;
    let (d, l) = find(&who, id).await?;
    view(&who, &d, &l).map(Json)
}

fn access_view(d: &DocRef) -> Json<Value> { Json(json!({"document_id": d.id, "access": d.access, "user_ids": []})) }

async fn access(who: Member, Path(id): Path<i64>) -> Result<Json<Value>> { Ok(access_view(&who.document(id).await?)) }

#[derive(Deserialize)]
struct Access { access: String, #[serde(default)] user_ids: Vec<i64> }

/// « restricted » : visible seulement par la personne qui l'a ajouté et par les propriétaires de l'espace.
async fn set_access(who: Member, Path(id): Path<i64>, Json(body): Json<Access>) -> Result<Json<Value>> {
    let (mut d, _) = find_mine(&who, id).await?;
    check_access(&body.access)?;
    if !body.user_ids.is_empty() { return Err(ApiError::bad("Un document restreint ne se partage pas avec une liste de personnes.")); }
    who.app.db.run("UPDATE workspace_documents SET access = ?, updated_at = ? WHERE id = ?", params![body.access, now(), id])?;
    d.access = body.access;
    Ok(access_view(&d))
}

// Contenu

#[derive(Deserialize)]
struct Element { #[serde(default)] summary: String, #[serde(default)] text: String }

/// Une page telle que la rend l'assistant. `reading` est vide tant que le modèle de vision ne l'a pas lue.
#[derive(Deserialize)]
struct Page { page: i64, text: String, visual_text: String, reading: Option<Element> }

impl Page {
    /// Transcription du modèle de vision pour une page scannée, sinon texte du PDF.
    fn text(&self) -> &str { self.reading.as_ref().map(|r| r.text.as_str()).filter(|t| !t.is_empty()).unwrap_or(&self.text) }
}

async fn page(who: Anyone, Path((id, page)): Path<(i64, u32)>) -> Result<Json<Value>> {
    let (d, l) = find(&who, id).await?;
    let p: Page = who.app.worker.json(who.app.worker.request(Method::GET, &format!("/documents/{}/pages/{page}", d.doc_id))).await?;
    Ok(Json(json!({"document_id": id, "page": p.page, "pages": l.pages, "text": p.text(), "visual_text": p.visual_text,
                   "summary": p.reading.as_ref().map_or("", |r| &r.summary), "read": p.reading.is_some()})))
}

/// Le document entier en Markdown : texte de chaque page, puis ses tableaux et figures lus par le modèle de vision.
async fn markdown(who: Anyone, Path(id): Path<i64>) -> Result<([(header::HeaderName, &'static str); 1], String)> {
    #[derive(Deserialize)]
    struct Pages { pages: Vec<Page> }
    let (d, l) = find(&who, id).await?;
    let pages: Pages = who.app.worker.json(who.app.worker.request(Method::GET, &format!("/documents/{}/pages", d.doc_id))).await?;
    let mut out = format!("# {}\n", given_name(&who.app, id)?.unwrap_or(l.label));
    if !l.origin.is_empty() { out += &format!("\n*{}*\n", l.origin); }
    let start = out.len();
    for p in &pages.pages {
        let parts = [p.text().trim(), p.visual_text.trim()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>();
        if !parts.is_empty() { out += &format!("\n## Page {}\n\n{}\n", p.page, parts.join("\n\n")); }
    }
    if out.len() == start { return Err(ApiError::missing("Ce document n'a pas encore de texte lisible.")); }
    Ok(([(header::CONTENT_TYPE, "text/markdown; charset=utf-8")], out))
}

/// Transmet un fichier de l'assistant, sans le garder en mémoire.
async fn forward(app: &App, path: &str, disposition: &str) -> Result<Response> {
    let r = app.worker.send(app.worker.request(Method::GET, path)).await?;
    let mut out = Response::builder().header(header::CACHE_CONTROL, "private, max-age=300").header(header::CONTENT_DISPOSITION, disposition);
    for name in [header::CONTENT_TYPE, header::CONTENT_LENGTH] { if let Some(v) = r.headers().get(&name) { out = out.header(name, v); } }
    out.body(Body::from_stream(r.bytes_stream())).map_err(|_| ApiError::new(500, "Ce fichier ne peut pas être affiché."))
}

async fn image(who: Anyone, Path((id, page)): Path<(i64, u32)>) -> Result<Response> {
    let d = who.document(id).await?;
    forward(&who.app, &format!("/documents/{}/pages/{page}/image", d.doc_id), "inline").await
}

async fn file(who: Anyone, Path(id): Path<i64>) -> Result<Response> {
    let (d, l) = find(&who, id).await?;
    let name: String = l.name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    forward(&who.app, &format!("/documents/{}/file", d.doc_id), &format!("inline; filename*=UTF-8''{name}")).await
}
