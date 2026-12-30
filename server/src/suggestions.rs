//! Questions proposées, tirées des documents eux-mêmes : exemples du corpus, puis tableaux et figures lus par le modèle de vision.
//! Aucun appel au modèle. Une question n'est proposée que si sa page est lue et si la personne peut l'ouvrir.
use std::{collections::{HashMap, HashSet}, sync::LazyLock};

use axum::{Json, Router, extract::Path, routing::get};
use futures::StreamExt;
use regex::Regex;
use serde_json::{Value, json};

use crate::{App, caller::{Anyone, DocRef, Role}, chat::{find_answer, page_record, turns}, error::Result, text::{clip, plain}, worker::LibraryDocument};

const SHOWN: usize = 3;
const DOCUMENTS: usize = 6; // documents parcourus pour les premières questions
const PAGES: i64 = 8; // premières pages parcourues dans chacun

/// Question, fichier du corpus qui y répond et page où se trouve la réponse. Reprises de docagent/ui/questions.py.
const EXAMPLES: [(&str, &str, i64); 4] = [
    ("Quelle classe ajouter à la metformine quand l'IMC est de 30 kg/m² ou plus ?", "has-2024-dt2-synthese", 4),
    ("Quelles statines ont fait leurs preuves en prévention secondaire ?", "has-2026-rcv-synthese", 2),
    ("Une première glycémie à jeun est à 1,30 g/l, la seconde à 1,18 g/l : que conclure ?", "has-2025-dt2-parcours-guide", 14),
    ("Comment répartir les mesures d'automesure tensionnelle ?", "has-2016-hta-fiche-memo", 3),
];

pub const SCHEMA: &str = "";

pub fn routes() -> Router<App> {
    Router::new().route("/rag/chat/{ws}/suggestions/starters", get(starters)).route("/rag/chat/{ws}/messages/{message_id}/suggestions", get(followups))
}

type Readable = Vec<(DocRef, LibraryDocument)>;

/// Documents que cette personne peut lire et dont au moins une page est indexée.
async fn readable(who: &Anyone, ws: i64) -> Result<Readable> {
    let docs = who.documents(ws).await?;
    let mut library: HashMap<String, LibraryDocument> = who.app.worker.documents().await?.into_iter().map(|d| (d.id.clone(), d)).collect();
    Ok(docs.into_iter().filter_map(|d| library.remove(&d.doc_id).map(|l| (d, l))).filter(|(_, l)| l.pages_done > 0).collect())
}

fn words(text: &str) -> HashSet<String> { plain(text).split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() >= 4).map(String::from).collect() }

/// Deux questions proches se partagent la plupart de leurs mots.
fn alike(a: &str, b: &str) -> bool {
    let (a, b) = (words(a), words(b));
    !a.is_empty() && !b.is_empty() && a.intersection(&b).count() as f64 / a.len().min(b.len()) as f64 > 0.6
}

fn suggestion(text: String, doc: &DocRef, info: &LibraryDocument, page: i64, heading: &str) -> Value {
    json!({"text": text, "basis": {"document_id": doc.id, "doc_name": info.label, "page_no": page, "heading": clip(heading, 120), "chunk_index": null}, "rank": null, "relevance": null})
}

/// Question sur un tableau ou une figure, si le modèle de vision lui a donné un titre qui veut dire quelque chose.
fn question_about(element: &Value) -> Option<String> {
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:tableau|figure|schéma|graphique|annexe|encadré)\s*(?:n°\s*)?[\dIVX]*\s*(?:\(suite\))?\s*[.:–—-]?\s*").unwrap());
    let title = element["title"].as_str()?.trim();
    let title = NUMBER.replace(title, "");
    let title = title.trim_end_matches(['.', ':', ' ']);
    if title.chars().count() > 110 || title.contains('…') || words(title).len() < 2 { return None; }
    Some(match element["kind"].as_str()? {
        "tableau" => format!("Que contient le tableau « {title} » ?"),
        "graphique" => format!("Que montre le graphique « {title} » ?"),
        "schema" => format!("Quelles sont les étapes du schéma « {title} » ?"),
        _ => return None,
    })
}

/// Questions tirées de ces pages, dans l'ordre, une par page.
async fn from_pages(app: &App, pages: Vec<(&DocRef, &LibraryDocument, i64)>) -> Vec<Value> {
    let reads: Vec<_> = pages.into_iter().map(|(doc, info, n)| async move {
        let record = page_record(app, &doc.doc_id, n).await?;
        let element = record["reading"]["elements"].as_array()?.iter().filter(|e| !alike(e["title"].as_str().unwrap_or(""), &info.label)) // le titre du document n'apprend rien
            .find_map(|e| Some((question_about(e)?, e)))?;
        Some(suggestion(element.0, doc, info, n, element.1["title"].as_str().unwrap_or("")))
    }).collect();
    futures::stream::iter(reads).buffered(8).filter_map(|x| async { x }).collect().await
}

/// Garde les premières propositions qui ne répètent ni une question posée, ni une autre proposition.
fn choose(found: impl IntoIterator<Item = Value>, asked: &[String]) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    for item in found {
        let text = item["text"].as_str().unwrap_or("");
        if out.len() < SHOWN && !asked.iter().any(|a| alike(a, text)) && !out.iter().any(|o| alike(o["text"].as_str().unwrap_or(""), text)) { out.push(item); }
    }
    out
}

fn examples(docs: &Readable) -> impl Iterator<Item = Value> {
    EXAMPLES.iter().filter_map(|(question, file, page)| {
        // Le document doit être lu en entier : la page qui répond en fait alors partie.
        let (doc, info) = docs.iter().find(|(_, l)| l.corpus == *file && l.pages_done == l.useful_pages)?;
        Some(suggestion(question.to_string(), doc, info, *page, ""))
    })
}

async fn starters(who: Anyone, Path(ws): Path<i64>) -> Result<Json<Value>> {
    who.require(ws, Role::Viewer)?;
    let docs = readable(&who, ws).await?;
    let mut found = choose(examples(&docs), &[]);
    if found.len() < SHOWN {
        // Une page de chaque document à tour de rôle, les derniers ajoutés d'abord.
        let recent: Vec<_> = docs.iter().rev().take(DOCUMENTS).collect();
        let pages = (1..=PAGES).flat_map(|n| recent.iter().filter(move |(_, l)| n <= l.pages).map(move |(d, l)| (d, l, n))).collect();
        found.extend(from_pages(&who.app, pages).await);
    }
    Ok(Json(json!({"suggestions": choose(found, &[])})))
}

/// Suite d'une réponse : les autres tableaux et figures des pages citées, puis des pages voisines.
async fn followups(who: Anyone, Path((ws, message_id)): Path<(i64, String)>) -> Result<Json<Value>> {
    who.require(ws, Role::Viewer)?;
    let answer = find_answer(&who.app, who.user.id, ws, &message_id)?;
    let mut found = vec![];
    if answer.details["status"] != "erreur" && !answer.sources().is_empty() {
        let docs = readable(&who, ws).await?;
        let mut pages: Vec<(&DocRef, &LibraryDocument, i64)> = vec![];
        for shift in [0, 1, -1, 2] {
            for source in answer.sources() {
                let n = source["page"].as_i64().unwrap_or(0) + shift;
                let Some((d, l)) = docs.iter().find(|(d, _)| source["doc_id"] == d.doc_id) else { continue };
                if n >= 1 && n <= l.pages && !pages.iter().any(|p| p.0.id == d.id && p.2 == n) { pages.push((d, l, n)); }
            }
        }
        pages.truncate(24);
        found = from_pages(&who.app, pages).await;
        // Puis les questions d'exemple qui portent sur les documents cités.
        found.extend(examples(&docs).filter(|e| docs.iter().any(|(d, _)| e["basis"]["document_id"] == d.id && answer.sources().iter().any(|s| s["doc_id"] == d.doc_id))));
    }
    let asked: Vec<String> = turns(&who.app, who.user.id, answer.chat_id)?.into_iter().filter(|t| t.id <= answer.id).map(|t| t.question).collect();
    Ok(Json(json!({"message_id": message_id, "suggestions": choose(found, &asked)})))
}
