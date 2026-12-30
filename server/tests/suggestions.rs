mod chat_support;
use chat_support::*;
use serde_json::{Value, json};

fn texts(v: &Value) -> Vec<&str> { v["suggestions"].as_array().unwrap().iter().map(|s| s["text"].as_str().unwrap()).collect() }

#[tokio::test]
async fn starters_come_from_readable_documents() {
    let s = site().await;
    let guest = "docagent_visiteur=nav";
    let found = s.get(guest, "/rag/chat/1/suggestions/starters").await;
    assert_eq!(texts(&found), ["Comment répartir les mesures d'automesure tensionnelle ?", "Que contient le tableau « Seuils de glycémie pour le diagnostic » ?",
                               "Que contient le tableau « Classes thérapeutiques selon le débit rénal » ?"]);
    let basis = &found["suggestions"][0]["basis"];
    assert_eq!((&basis["document_id"], &basis["doc_name"], &basis["page_no"]), (&json!(2), &json!("Fiche tension"), &json!(3)));
    // Un exemple attend que son document soit lu en entier ; rien n'est proposé sans page lue.
    *s.fake.documents.lock().unwrap() = vec![document("doc2", "Fiche tension", "has-2016-hta-fiche-memo", 3)];
    assert!(!texts(&s.get(guest, "/rag/chat/1/suggestions/starters").await).iter().any(|t| t.contains("automesure")));
    *s.fake.documents.lock().unwrap() = vec![document("doc2", "Fiche tension", "has-2016-hta-fiche-memo", 0)];
    assert_eq!(s.get(guest, "/rag/chat/1/suggestions/starters").await, json!({"suggestions": []}));
    assert!(s.fake.asked.lock().unwrap().is_empty(), "aucun appel au modèle");
}

#[tokio::test]
async fn followups_do_not_repeat_what_was_asked() {
    let s = site().await;
    let (_, me) = s.account("Lina");
    let events = s.ask(&me, 1, json!({"message": "Quels seuils de glycémie pour le diagnostic ?"})).await;
    let id = named(&events, "complete")[0]["message_id"].as_str().unwrap();
    let found = s.get(&me, &format!("/rag/chat/1/messages/{id}/suggestions")).await;
    assert_eq!(found["message_id"], id);
    assert_eq!(texts(&found), ["Que contient le tableau « Classes thérapeutiques selon le débit rénal » ?"]);
    let events = s.ask(&me, 1, json!({"message": "En panne ?"})).await;
    let id = named(&events, "complete")[0]["message_id"].as_str().unwrap();
    assert!(texts(&s.get(&me, &format!("/rag/chat/1/messages/{id}/suggestions")).await).is_empty());
    assert_eq!(s.call(&me, "GET", "/rag/chat/1/messages/inconnu/suggestions", Value::Null).await.0, 404);
}

#[tokio::test]
async fn a_restricted_document_is_not_proposed() {
    let s = site().await;
    s.account("Admin");
    let (_, other) = s.account("Omar");
    s.get(&other, "/rag/chat/1/suggestions/starters").await;
    s.app.db.run("UPDATE workspace_documents SET access = 'restricted'", []).unwrap();
    assert_eq!(s.get(&other, "/rag/chat/1/suggestions/starters").await, json!({"suggestions": []}));
}
