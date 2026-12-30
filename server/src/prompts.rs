//! Questions enregistrées et questions fréquentes. Tout est privé : chacun ne voit que les siennes.
//! Les questions fréquentes sont comptées dans l'historique, sans modèle ni calcul de ressemblance.
use std::collections::{BTreeSet, HashMap};

use axum::{Json, Router, extract::{FromRequest, Path, Query, Request}, http::StatusCode, routing::{get, patch, post}};
use bytes::Bytes;
use rusqlite::{Row, params};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{App, caller::{HOME, Member, Role}, db::{iso, now}, error::{ApiError, Result}, text::{clip, plain}};

const MAX_SAVED: i64 = 500;
const TEXT_MAX: usize = 4000;
const TITLE_MAX: usize = 120;
/// Une question est fréquente à partir de deux fois. On regarde les 1 000 dernières.
const MIN_COUNT: usize = 2;
const SHOWN: usize = 10;
const HISTORY: i64 = 1000;

// workspace_id vide : la question est proposée dans tous les espaces de son auteur.
pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS saved_prompts (id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INTEGER NOT NULL,
  workspace_id INTEGER REFERENCES workspaces (id) ON DELETE CASCADE, title TEXT, text TEXT NOT NULL, text_key TEXT NOT NULL,
  use_count INTEGER NOT NULL DEFAULT 0, last_used_at REAL, created_at REAL NOT NULL);
CREATE INDEX IF NOT EXISTS saved_prompts_by_user ON saved_prompts (user_id);
CREATE TABLE IF NOT EXISTS forgotten_questions (turn_id INTEGER PRIMARY KEY REFERENCES turns (id) ON DELETE CASCADE);
";

pub fn routes() -> Router<App> {
    Router::new().route("/rag/chat/{ws}/prompts", get(list).post(save))
        .route("/rag/chat/{ws}/prompts/{id}", patch(edit).delete(delete))
        .route("/rag/chat/{ws}/prompts/{id}/use", post(count_use))
        .route("/rag/chat/{ws}/prompts/frequent/{group}/forget", post(forget))
}

/// Corps JSON d'une requête, avec un refus en français. Un corps vide vaut {}.
pub struct Body<T>(pub T);
impl<T: DeserializeOwned> FromRequest<App> for Body<T> {
    type Rejection = ApiError;
    async fn from_request(request: Request, app: &App) -> Result<Self> {
        let bytes = Bytes::from_request(request, app).await.map_err(|_| ApiError::new(413, "Cet envoi est trop volumineux."))?;
        let text: &[u8] = if bytes.is_empty() { b"{}" } else { &bytes };
        serde_json::from_slice(text).map(Body).map_err(|_| ApiError::new(422, "La demande est incomplète ou mal écrite."))
    }
}

/// Refuse un texte vide ou trop long.
pub fn required(text: &str, limit: usize, empty: &str) -> Result<String> {
    let text = text.trim();
    if text.is_empty() { return Err(ApiError::new(422, empty)); }
    if text.chars().count() > limit { return Err(ApiError::new(422, format!("Ce texte dépasse {limit} caractères."))); }
    Ok(text.into())
}

// Questions déjà posées

/// Un échange de l'historique.
pub struct Past { pub id: i64, pub chat: i64, pub question: String, pub answer: String, pub at: f64 }

/// Derniers échanges de cette personne dans cet espace, du plus récent au plus ancien.
/// Le mode « texte » est laissé de côté : c'est la même question, posée une seconde fois par la page Comparaison.
pub fn past(app: &App, user_id: i64, ws: i64) -> Result<Vec<Past>> {
    let sql = format!("SELECT t.id, c.id, t.question, t.answer, t.created_at FROM turns t JOIN conversations c ON c.id = t.conversation_id \
                       LEFT JOIN conversation_info i ON i.conversation_id = c.id \
                       WHERE c.user_id = ? AND COALESCE(i.workspace_id, {HOME}) = ? AND t.mode <> 'texte' ORDER BY t.id DESC LIMIT ?");
    app.db.all(&sql, [user_id, ws, HISTORY], |r| Ok(Past { id: r.get(0)?, chat: r.get(1)?, question: r.get(2)?, answer: r.get(3)?, at: r.get(4)? }))
}

const EMPTY_WORDS: &str = " a ai alors as au aux avez ce cela ces cet cette ceci chez dans de des dis dit donc donne donnez du elle en est et etes eux \
    explique expliquez faut il ils je la le les leur leurs lui ma mes moi mon nos notre nous on ont ou par peux peut pouvez pour que quel quelle quelles quels \
    qui quoi sa se selon ses soit son sont sur ta te tes toi ton tu un une vos votre vous y the of is are what which in for an and to ";

/// Mots qui portent le sens, sans accents ni pluriel, et nombres dans leur ordre.
/// Une lettre seule en majuscule compte : l'hépatite B n'est pas l'hépatite C.
pub fn meaning(text: &str) -> (BTreeSet<String>, Vec<String>) {
    let (mut words, mut numbers) = (BTreeSet::new(), vec![]);
    for part in text.split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’') {
        // « l'enfant » : seul le mot après l'apostrophe compte.
        let raw = part.rsplit(['\'', '’']).next().unwrap_or("");
        let word = plain(raw);
        if word.is_empty() { continue; }
        if word.chars().any(|c| c.is_ascii_digit()) { numbers.push(word); continue; }
        let useful = if word.chars().count() == 1 { raw.chars().all(char::is_uppercase) } else { !EMPTY_WORDS.contains(&format!(" {word} ")) };
        if useful { words.insert(if word.len() > 3 { word.trim_end_matches(['s', 'x']).into() } else { word }); }
    }
    (words, numbers)
}

/// Même clé : même question, à l'ordre des mots, aux accents et à la ponctuation près.
/// Avec un seul mot utile, on exige le même texte : « Définis l'asthme » n'est pas « Causes de l'asthme ? ».
fn key(text: &str) -> String {
    let (words, numbers) = meaning(text);
    if words.len() + numbers.len() < 2 { return exact(text); }
    format!("{}|{}", words.into_iter().collect::<Vec<_>>().join(" "), numbers.join(" "))
}

fn exact(text: &str) -> String { plain(text).split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ") }

struct Frequent { id: i64, turns: Vec<i64>, text: String, count: usize, variants: usize, last: f64 }

fn frequent(app: &App, user_id: i64, ws: i64) -> Result<Vec<Frequent>> {
    let forgotten: BTreeSet<i64> = app.db.all("SELECT turn_id FROM forgotten_questions", [], |r| r.get(0))?.into_iter().collect();
    let mut groups: HashMap<String, Vec<Past>> = HashMap::new();
    for turn in past(app, user_id, ws)? {
        let (words, length) = (turn.question.split_whitespace().count(), turn.question.trim().chars().count());
        // Ni les salutations, ni les longs textes collés.
        if forgotten.contains(&turn.id) || words < 2 || !(8..=600).contains(&length) { continue; }
        groups.entry(key(&turn.question)).or_default().push(turn);
    }
    let mut out: Vec<Frequent> = groups.into_values().filter(|g| g.len() >= MIN_COUNT).map(|turns| {
        let mut wordings: HashMap<String, Vec<&Past>> = HashMap::new();
        for t in &turns { wordings.entry(exact(&t.question)).or_default().push(t); }
        // La formulation la plus employée ; à égalité, la plus récente.
        let best = wordings.values().max_by_key(|v| (v.len(), v[0].id)).map_or("", |v| v[0].question.trim()).to_string();
        Frequent { id: turns.iter().map(|t| t.id).min().unwrap_or(0), text: best, count: turns.len(), variants: wordings.len(),
                   last: turns[0].at, turns: turns.iter().map(|t| t.id).collect() }
    }).collect();
    out.sort_by(|a, b| b.count.cmp(&a.count).then(b.last.total_cmp(&a.last)));
    Ok(out)
}

// Questions enregistrées

fn show(r: &Row) -> rusqlite::Result<Value> {
    Ok(json!({"id": r.get::<_, i64>("id")?, "text": r.get::<_, String>("text")?, "title": r.get::<_, Option<String>>("title")?,
              "all_workspaces": r.get::<_, Option<i64>>("workspace_id")?.is_none(), "use_count": r.get::<_, i64>("use_count")?,
              "last_used_at": r.get::<_, Option<f64>>("last_used_at")?.map(iso), "created_at": iso(r.get("created_at")?)}))
}

fn mine(who: &Member, ws: i64, id: i64) -> Result<Value> {
    who.require(ws, Role::Viewer)?;
    who.app.db.one("SELECT * FROM saved_prompts WHERE id = ? AND user_id = ? AND (workspace_id = ? OR workspace_id IS NULL)", [id, who.user.id, ws], show)?
        .ok_or_else(|| ApiError::missing("Question introuvable."))
}

fn default_true() -> bool { true }
#[derive(Deserialize)]
struct ListQuery { #[serde(default = "default_true")] frequent: bool }

async fn list(who: Member, Path(ws): Path<i64>, Query(q): Query<ListQuery>) -> Result<Json<Value>> {
    who.require(ws, Role::Viewer)?;
    let rows = who.app.db.all("SELECT * FROM saved_prompts WHERE user_id = ? AND (workspace_id = ? OR workspace_id IS NULL) \
                               ORDER BY COALESCE(last_used_at, created_at) DESC, id DESC", [who.user.id, ws], |r| Ok((show(r)?, r.get::<_, String>("text")?)))?;
    let keys: BTreeSet<String> = rows.iter().map(|(_, text)| key(text)).collect();
    let often = if q.frequent { frequent(&who.app, who.user.id, ws)? } else { vec![] };
    let often: Vec<Value> = often.into_iter().take(SHOWN).map(|f| json!({"id": f.id, "count": f.count, "variants": f.variants, "last_asked": iso(f.last),
                                                                         "saved": keys.contains(&key(&f.text)), "text": f.text})).collect();
    Ok(Json(json!({"saved": rows.into_iter().map(|(row, _)| row).collect::<Vec<_>>(), "frequent": often, "pending": 0})))
}

#[derive(Deserialize)]
struct NewPrompt { text: String, title: Option<String>, #[serde(default)] all_workspaces: bool }

async fn save(who: Member, Path(ws): Path<i64>, Body(body): Body<NewPrompt>) -> Result<(StatusCode, Json<Value>)> {
    who.require(ws, Role::Viewer)?;
    let text = required(&body.text, TEXT_MAX, "La question est vide.")?;
    let title = Some(clip(body.title.as_deref().unwrap_or(""), TITLE_MAX)).filter(|t| !t.is_empty());
    let (space, wording) = ((!body.all_workspaces).then_some(ws), exact(&text));
    let (id, created) = who.app.db.transaction(|t| {
        let same = t.prepare("SELECT id FROM saved_prompts WHERE user_id = ? AND text_key = ? AND workspace_id IS ?")?
            .query_map(params![who.user.id, wording, space], |r| r.get(0))?.next().transpose()?;
        if let Some(id) = same { return Ok((id, false)); }
        let count: i64 = t.query_row("SELECT COUNT(*) FROM saved_prompts WHERE user_id = ?", [who.user.id], |r| r.get(0))?;
        if count >= MAX_SAVED { return Err(ApiError::new(409, format!("Vous avez déjà {MAX_SAVED} questions enregistrées. Supprimez-en pour en ajouter."))); }
        t.execute("INSERT INTO saved_prompts (user_id, workspace_id, title, text, text_key, created_at) VALUES (?, ?, ?, ?, ?, ?)",
                  params![who.user.id, space, title, text, wording, now()])?;
        Ok((t.last_insert_rowid(), true))
    })?;
    Ok((if created { StatusCode::CREATED } else { StatusCode::OK }, Json(mine(&who, ws, id)?)))
}

#[derive(Deserialize)]
struct Change { text: Option<String>, title: Option<String>, all_workspaces: Option<bool> }

async fn edit(who: Member, Path((ws, id)): Path<(i64, i64)>, Body(body): Body<Change>) -> Result<Json<Value>> {
    mine(&who, ws, id)?;
    let text = body.text.map(|t| required(&t, TEXT_MAX, "La question est vide.")).transpose()?;
    who.app.db.transaction(|t| {
        if let Some(text) = text { t.execute("UPDATE saved_prompts SET text = ?, text_key = ? WHERE id = ?", params![text, exact(&text), id])?; }
        if let Some(title) = body.title { t.execute("UPDATE saved_prompts SET title = NULLIF(?, '') WHERE id = ?", params![clip(&title, TITLE_MAX), id])?; }
        if let Some(all) = body.all_workspaces { t.execute("UPDATE saved_prompts SET workspace_id = ? WHERE id = ?", params![(!all).then_some(ws), id])?; }
        Ok(())
    })?;
    Ok(Json(mine(&who, ws, id)?))
}

async fn delete(who: Member, Path((ws, id)): Path<(i64, i64)>) -> Result<StatusCode> {
    mine(&who, ws, id)?;
    who.app.db.run("DELETE FROM saved_prompts WHERE id = ?", [id])?;
    Ok(StatusCode::NO_CONTENT)
}

async fn count_use(who: Member, Path((ws, id)): Path<(i64, i64)>) -> Result<Json<Value>> {
    mine(&who, ws, id)?;
    who.app.db.run("UPDATE saved_prompts SET use_count = use_count + 1, last_used_at = ? WHERE id = ?", params![now(), id])?;
    Ok(Json(mine(&who, ws, id)?))
}

/// Les questions de ce groupe ne comptent plus. Posée à nouveau plus tard, la question est recomptée depuis zéro.
async fn forget(who: Member, Path((ws, group)): Path<(i64, i64)>) -> Result<Json<Value>> {
    who.require(ws, Role::Viewer)?;
    let found = frequent(&who.app, who.user.id, ws)?.into_iter().find(|f| f.id == group).ok_or_else(|| ApiError::missing("Question introuvable."))?;
    who.app.db.transaction(|t| {
        for id in &found.turns { t.execute("INSERT OR IGNORE INTO forgotten_questions VALUES (?)", [id])?; }
        Ok(())
    })?;
    Ok(Json(json!({"id": group, "forgotten": found.turns.len()})))
}
