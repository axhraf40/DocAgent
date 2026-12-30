//! Comparaison : la même question posée à l'agent multimodal, puis au RAG texte seul.
use axum::{Json, Router, extract::Path, response::Response, routing::post};
use futures::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc::Sender;

use crate::{App, accounts::User, caller::{Member, Role}, chat::{self, Turn}, error::{ApiError, Result}, research::{clean_question, scope, shown, space_prompt, sse}, usage, worker::{Ask, Event}};

pub const SCHEMA: &str = "";

pub fn routes() -> Router<App> { Router::new().route("/compare/{ws}", post(compare)) }

/// Reporte un événement de l'agent dans l'échange, comme Turn.apply dans docagent/ui/jobs.py.
pub fn apply(turn: &mut Turn, event: &Event) {
    let data = &event.data;
    match event.kind.as_str() {
        "token" => { turn.answer += data["text"].as_str().unwrap_or(""); return; }
        "sources" => { turn.sources = data["sources"].as_array().cloned().unwrap_or_default(); return; }
        "error" => { fail(turn, data["message"].as_str().unwrap_or("Erreur inconnue.")); return; }
        "done" => {
            (turn.seconds, turn.calls) = (data["seconds"].as_f64().unwrap_or(0.0), data["calls"].as_i64().unwrap_or(0));
            turn.models = data["models"].as_array().into_iter().flatten().filter_map(|m| m.as_str().map(String::from)).collect();
            if turn.status.is_empty() { turn.status = "termine".into(); }
            return;
        }
        "revise" => turn.answer.clear(), // une version corrigée suit
        _ => {}
    }
    turn.steps.push(json!(event));
}

fn fail(turn: &mut Turn, message: &str) { (turn.status, turn.extra) = ("erreur".into(), json!({"error": message})); }

#[derive(Deserialize)]
struct Comparison { question: String, #[serde(default)] document_ids: Vec<i64>, #[serde(default)] model: String }

async fn compare(who: Member, Path(ws): Path<i64>, Json(body): Json<Comparison>) -> Result<Response> {
    who.require(ws, Role::Viewer)?;
    let ask = Ask { question: clean_question(&body.question)?, doc_ids: Some(scope(&who, ws, &body.document_ids).await?), model: if body.model.is_empty() { chat::workspace_model(&who.app, ws)? } else { body.model }, extra: space_prompt(&who.app, ws)?, ..Ask::default() };
    let (send, receive) = tokio::sync::mpsc::channel(64);
    let (app, user) = (who.app.clone(), who.user.clone());
    // À part de la requête : ce qui est déjà écrit s'enregistre même si la page se ferme.
    tokio::spawn(async move {
        if let Err(e) = both(&app, &user, ws, ask, &send).await { let _ = send.send(("error", json!({"message": e.message()}))).await; }
    });
    Ok(sse(tokio_stream::wrappers::ReceiverStream::new(receive)))
}

type Out = Sender<(&'static str, Value)>;

async fn both(app: &App, user: &User, ws: i64, mut ask: Ask, out: &Out) -> Result<()> {
    let mut turns = vec![];
    for side in ["multimodal", "texte"] {
        ask.mode = side.into();
        let turn = one_side(app, ws, &ask, out).await;
        usage::record_as(app, "compare", user.id, ws, turn.calls, &turn.models, turn.seconds)?;
        if turn.status != "arrete" || !turn.answer.is_empty() { turns.push(turn); }
        if out.is_closed() { break; }
    }
    let mut chat_id = None;
    if !turns.is_empty() {
        let id = chat::new_chat(app, user.id, ws, &ask.question)?;
        for turn in &turns { chat::save_turn(app, user.id, id, turn)?; }
        chat_id = Some(id);
    }
    let _ = out.send(("complete", json!({"chat_id": chat_id}))).await;
    Ok(())
}

/// Texte prêt à afficher. Le début d'une citation, « [S1 », attend la suite.
fn whole(held: &mut String, piece: &str) -> String {
    held.push_str(piece);
    let cut = held.rfind('[').filter(|i| !held[*i..].contains(']') && held.len() - i < 40).unwrap_or(held.len());
    let rest = held.split_off(cut);
    shown(&std::mem::replace(held, rest))
}

async fn one_side(app: &App, ws: i64, ask: &Ask, out: &Out) -> Turn {
    let mut turn = Turn { question: ask.question.clone(), mode: ask.mode.clone(), model: ask.model.clone(), ..Turn::default() };
    let (started, mut held) = (std::time::Instant::now(), String::new());
    let work = async {
        let mut events = app.worker.ask(ask).await?;
        while let Some(event) = events.next().await {
            let mut event = event?;
            apply(&mut turn, &event);
            if event.kind == "token" {
                let ready = whole(&mut held, event.data["text"].as_str().unwrap_or(""));
                if ready.is_empty() { continue; }
                event.data = json!({"text": ready});
            } else if event.kind == "revise" {
                held.clear();
            } else if !held.is_empty() {
                let _ = out.send(("side", json!({"side": ask.mode, "type": "token", "data": {"text": shown(&std::mem::take(&mut held))}}))).await;
            }
            if event.kind == "sources" { event.data = json!({"sources": chat::source_chunks(app, ws, &turn.sources).await?}); }
            let _ = out.send(("side", json!({"side": ask.mode, "type": event.kind, "data": event.data}))).await;
        }
        Ok::<_, ApiError>(())
    };
    let end = tokio::select! { end = work => Some(end), _ = out.closed() => None };
    match end {
        None => turn.status = "arrete".into(),
        Some(end) if end.is_err() || turn.status.is_empty() => {
            let message = end.err().map_or("La réponse a été interrompue.".into(), |e| e.message());
            fail(&mut turn, &message);
            let _ = out.send(("side", json!({"side": ask.mode, "type": "error", "data": {"message": message}}))).await;
        }
        Some(_) => {}
    }
    if turn.seconds == 0.0 { turn.seconds = started.elapsed().as_secs_f64(); }
    turn
}

#[test]
fn a_citation_cut_in_two_stays_whole() {
    let mut held = String::new();
    let seen: Vec<String> = ["Dose [", "S1, S", "2]. Fin [", "a]"].iter().map(|p| whole(&mut held, p)).collect();
    assert_eq!(seen, ["Dose ", "", "[S001][S002]. Fin ", "[a]"]);
}
