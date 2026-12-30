mod chat_support;
use std::sync::atomic::Ordering;

use chat_support::*;
use docagent_site::usage::{record, record_as};
use serde_json::{Value, json};

#[tokio::test]
async fn counts_calls_without_inventing_a_cost_or_tokens() {
    let s = site().await;
    let (admin, boss) = s.account("Lina");
    let (user, other) = s.account("Omar");
    s.fake.calls.store(100, Ordering::SeqCst);
    record(&s.app, admin.id, 1, 5, &["google/gemma-4-31b-it:free".into()], 3.0).unwrap();
    record_as(&s.app, "research", admin.id, 1, 7, &[], 3.0).unwrap();
    record(&s.app, user.id, 1, 2, &["google/gemma-4-31b-it:free".into()], 1.0).unwrap();
    record(&s.app, user.id, 1, 0, &[], 1.0).unwrap();
    let mine = s.get(&boss, "/me/usage").await;
    assert_eq!((&mine["requests"], &mine["total_cost_usd"], &mine["tokens_known"], &mine["budget"]), (&json!(12), &json!(0), &json!(false), &Value::Null));
    assert_eq!(mine["by_model"][0], json!({"model": "unknown", "billing": "local", "requests": 7, "cost_usd": 0, "input_tokens": 0, "output_tokens": 0}));
    assert_eq!(mine["by_model"][1]["model"], "Gemma 4 31B");
    assert_eq!(mine["by_kind"]["research"]["requests"], 7);
    assert_eq!((&mine["calls_today"], &mine["calls_limit"]), (&json!(14), &json!(50)), "la limite est commune à tout le site");
    // Le compteur de l'assistant voit aussi la lecture des pages, même après un redémarrage.
    s.fake.calls.store(103, Ordering::SeqCst);
    assert_eq!(s.get(&other, "/me/usage").await["calls_today"], 17);
    s.fake.calls.store(2, Ordering::SeqCst);
    assert_eq!(s.get("docagent_visiteur=nav", "/workspaces/1/budget").await["calls_today"], 19);

    let all = s.get(&boss, "/workspaces/1/usage").await;
    assert_eq!((&all["requests"], all["by_user"].as_array().map(Vec::len)), (&json!(14), Some(2)));
    let part = s.get(&other, "/workspaces/1/usage").await;
    assert_eq!((&part["requests"], &part["by_user"]), (&json!(2), &Value::Null));
    assert_eq!(s.get(&boss, "/workspaces/1/usage?since=2100-01-01T00:00:00Z").await["requests"], 0);
    assert_eq!(s.call("docagent_visiteur=nav", "GET", "/me/usage", Value::Null).await.0, 401);
    assert_eq!(s.call(&other, "GET", "/workspaces/9/budget", Value::Null).await.0, 404);
}

#[tokio::test]
async fn an_answer_is_counted_and_the_budget_never_blocks() {
    let s = site().await;
    let (_, me) = s.account("Lina");
    s.ask(&me, 1, json!({"message": "Quel seuil ?"})).await;
    let budget = s.get(&me, "/workspaces/1/budget").await;
    assert_eq!((&budget["model"]["billing"], &budget["limits"], &budget["blocked"], &budget["calls_today"]), (&json!("local"), &json!([]), &json!(false), &json!(4)));
    assert_eq!(s.get(&me, "/me/usage").await["by_kind"]["chat"]["requests"], 4);
    // Réponse arrêtée : seuls les appels dont le résultat est arrivé sont comptés.
    let (stream, _) = s.ask_until(&me, json!({"message": "Question lente", "new_chat": true}), "Suite").await;
    drop(stream);
    s.until("réponse arrêtée", |s| s.statuses().len() == 2).await;
    assert_eq!(s.get(&me, "/me/usage").await["requests"], 7);
}
