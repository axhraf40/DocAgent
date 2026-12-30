//! Appels au modèle : la page Utilisation et la limite gratuite du jour.
//! Les modèles sont gratuits : aucun coût. L'agent ne dit pas combien de tokens il a lus, le site ne l'invente pas.
use std::collections::BTreeMap;

use axum::{Json, Router, extract::{Path, Query}, routing::get};
use chrono::{DateTime, Datelike, Days, Months, NaiveTime, Utc};
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{App, caller::{Anyone, Member, Role}, chat::model_name, db::{iso, now}, error::Result};

/// Limite d'OpenRouter pour les modèles gratuits. Elle repart à zéro à minuit, heure universelle.
pub const CALLS_PER_DAY: i64 = 50;

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS model_usage (id INTEGER PRIMARY KEY, at REAL NOT NULL, user_id INTEGER NOT NULL, workspace_id INTEGER NOT NULL,
  kind TEXT NOT NULL, model TEXT NOT NULL, calls INTEGER NOT NULL, seconds REAL NOT NULL);
CREATE INDEX IF NOT EXISTS model_usage_by_date ON model_usage (at);
-- Compteur de l'assistant relevé dans la journée : il voit aussi la lecture des pages, qui n'a pas de ligne dans model_usage.
CREATE TABLE IF NOT EXISTS model_calls (day TEXT PRIMARY KEY, calls INTEGER NOT NULL, counter INTEGER NOT NULL);
";

pub fn routes() -> Router<App> {
    Router::new().route("/me/usage", get(mine)).route("/workspaces/{ws}/usage", get(workspace)).route("/workspaces/{ws}/budget", get(budget))
}

/// Compte les appels au modèle d'une réponse, pour la page Utilisation et la limite gratuite du jour.
pub fn record(app: &App, user_id: i64, ws: i64, calls: i64, models: &[String], seconds: f64) -> Result<()> {
    record_as(app, "chat", user_id, ws, calls, models, seconds)
}

/// Même chose pour un autre travail. `kind` est une clé de KIND_LABEL dans l'interface : research, compare, skill_draft...
pub fn record_as(app: &App, kind: &str, user_id: i64, ws: i64, calls: i64, models: &[String], seconds: f64) -> Result<()> {
    if calls <= 0 { return Ok(()); }
    // L'assistant dit quels modèles ont répondu, pas combien de fois chacun : ils partagent une seule ligne.
    let model = if models.is_empty() { "unknown".into() } else { models.iter().map(|m| model_name(m)).collect::<Vec<_>>().join(" et ") };
    app.db.run("INSERT INTO model_usage (at, user_id, workspace_id, kind, model, calls, seconds) VALUES (?, ?, ?, ?, ?, ?, ?)",
               params![now(), user_id, ws, kind, model, calls, seconds])?;
    Ok(())
}

fn midnight(day: chrono::NaiveDate) -> f64 { day.and_time(NaiveTime::MIN).and_utc().timestamp() as f64 }
fn month_start() -> f64 { midnight(Utc::now().date_naive().with_day(1).expect("premier du mois")) }
fn month_end() -> f64 { midnight(Utc::now().date_naive().with_day(1).expect("premier du mois") + Months::new(1)) }

/// Appels faits aujourd'hui par tout le site, car ils partagent la même clé. Le relevé du compteur ne coûte aucun appel.
async fn calls_today(app: &App) -> Result<i64> {
    let today = Utc::now().date_naive();
    let recorded: i64 = app.db.one("SELECT COALESCE(SUM(calls), 0) FROM model_usage WHERE at >= ?", [midnight(today)], |r| r.get(0))?.unwrap_or(0);
    let Some(counter) = app.worker.models().await.ok().and_then(|m| m["calls"].as_i64()) else { return Ok(recorded) };
    app.db.transaction(|t| {
        let day = today.to_string();
        let known: Option<(i64, i64)> = t.query_row("SELECT calls, counter FROM model_calls WHERE day = ?", [&day], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        let seen = match known {
            // Le compteur de l'assistant repart de zéro quand il redémarre.
            Some((calls, before)) => calls + if counter >= before { counter - before } else { counter },
            None => recorded,
        };
        t.execute("INSERT INTO model_calls VALUES (?1, ?2, ?3) ON CONFLICT (day) DO UPDATE SET calls = ?2, counter = ?3", params![day, seen, counter])?;
        Ok(seen.max(recorded))
    })
}

fn report(app: &App, user_id: Option<i64>, ws: Option<i64>, since: f64) -> Result<Value> {
    let rows = app.db.all("SELECT kind, model, user_id, calls FROM model_usage WHERE at >= ?1 AND (?2 IS NULL OR user_id = ?2) AND (?3 IS NULL OR workspace_id = ?3)",
                          params![since, user_id, ws], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?)))?;
    let (mut kinds, mut models, mut users) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
    for (kind, model, user, calls) in rows {
        *kinds.entry(kind).or_insert(0) += calls;
        *models.entry(model).or_insert(0) += calls;
        *users.entry(user).or_insert(0) += calls;
    }
    let mut by_model: Vec<Value> = models.iter().map(|(m, n)| json!({"model": m, "billing": "local", "requests": n, "cost_usd": 0, "input_tokens": 0, "output_tokens": 0})).collect();
    by_model.sort_by_key(|m| -m["requests"].as_i64().unwrap_or(0));
    let by_kind: serde_json::Map<String, Value> = kinds.into_iter().map(|(k, n)| (k, json!({"requests": n, "cost_usd": 0, "input_tokens": 0, "output_tokens": 0}))).collect();
    let mut out = json!({"since": iso(since), "total_cost_usd": 0, "requests": models.values().sum::<i64>(), "unpriced_requests": 0,
                         "tokens_known": false, "by_model": by_model, "by_kind": by_kind});
    if ws.is_some() && user_id.is_none() {
        let mut by_user = vec![];
        for (id, n) in users {
            let email: Option<String> = app.db.one("SELECT CASE provider WHEN 'guest' THEN 'Visiteur' ELSE email END FROM users WHERE id = ?", [id], |r| r.get(0))?;
            by_user.push(json!({"user_id": id, "email": email.unwrap_or_else(|| "Compte supprimé".into()), "requests": n, "cost_usd": 0}));
        }
        out["by_user"] = by_user.into();
    }
    Ok(out)
}

/// Limite du jour quand ce modèle répond en premier, ou None s'il ne passe pas par OpenRouter.
fn limit(model: &str) -> Option<i64> { (!model.starts_with("gemini:") && !model.starts_with("nvidia:")).then_some(CALLS_PER_DAY) }

/// Cette limite est celle d'OpenRouter : elle n'arrête pas les réponses quand un autre service vient en premier.
pub async fn day_limit(app: &App) -> Option<i64> {
    let first = app.worker.models().await.ok().and_then(|m| m["models"][0].as_str().map(String::from)).unwrap_or_default();
    limit(&first)
}

async fn with_day(app: &App, mut out: Value) -> Result<Value> {
    out["calls_today"] = calls_today(app).await?.into();
    out["calls_limit"] = json!(day_limit(app).await);
    out["calls_reset_at"] = iso(midnight(Utc::now().date_naive() + Days::new(1))).into();
    Ok(out)
}

async fn mine(who: Member) -> Result<Json<Value>> {
    let mut out = report(&who.app, Some(who.user.id), None, month_start())?;
    out["budget"] = Value::Null;
    out["resets_at"] = iso(month_end()).into();
    out["levels"] = json!({"notice": 0.5, "warn": 0.8, "exceeded": 1.0});
    Ok(Json(with_day(&who.app, out).await?))
}

#[derive(Deserialize)]
struct Since { since: Option<String> }

/// Un propriétaire voit tout l'espace, les autres leur propre part.
async fn workspace(who: Member, Path(ws): Path<i64>, Query(q): Query<Since>) -> Result<Json<Value>> {
    let owner = who.require(ws, Role::Viewer)? == Role::Owner;
    let since = q.since.and_then(|d| DateTime::parse_from_rfc3339(&d).ok()).map_or_else(month_start, |d| d.timestamp() as f64);
    let mut out = report(&who.app, (!owner).then_some(who.user.id), Some(ws), since)?;
    out["monthly_budget_usd"] = Value::Null;
    Ok(Json(with_day(&who.app, out).await?))
}

async fn budget(who: Anyone, Path(ws): Path<i64>) -> Result<Json<Value>> {
    who.require(ws, Role::Viewer)?;
    let model = crate::chat::workspace_model(&who.app, ws)?;
    let out = json!({"model": {"provider": "openrouter", "model": model, "billing": "local", "price": null}, "limits": [], "blocked": false,
                     "resets_at": iso(month_end()), "unpriced_requests": 0, "thresholds": {"notice": 0.5, "warn": 0.8}});
    Ok(Json(with_day(&who.app, out).await?))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_limit_is_openrouters_only() {
        assert_eq!(["google/gemma-4-31b-it:free", "", "gemini:gemini-3.5-flash-lite", "nvidia:x/y"].map(super::limit), [Some(50), Some(50), None, None]);
    }
}
