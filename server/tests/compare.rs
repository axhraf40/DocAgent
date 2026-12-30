mod assistant;
use assistant::{Events, document, site};
use serde_json::json;

#[tokio::test]
async fn both_sides_answer_one_after_the_other() {
    let s = site().await;
    let (admin, anne) = (s.account("admin"), s.account("anne"));
    s.fake.lock().unwrap().documents = vec![document("a", "un.pdf", "pret", 5, 5, 5), document("b", "deux.pdf", "pret", 5, 5, 5)];
    let docs = s.get(&anne, "/documents/workspace/1").await.1;
    let two = docs.as_array().unwrap().iter().find(|d| d["original_filename"] == "deux.pdf").unwrap()["id"].clone();
    let body = json!({"question": " Quel seuil ? ", "document_ids": [two], "model": "modele-gratuit"}).to_string();
    let mut events = Events::new(s.send(&anne, "POST", "/compare/1", "application/json", body).await);
    let seen = events.rest().await.to_vec();

    let side = |name: &str| seen.iter().filter(|(n, d)| n == "side" && d["side"] == name).map(|(_, d)| d.clone()).collect::<Vec<_>>();
    for name in ["multimodal", "texte"] {
        let text: String = side(name).iter().filter(|d| d["type"] == "token").map(|d| d["data"]["text"].as_str().unwrap().to_string()).collect();
        assert_eq!(text, "Réponse à « Quel seuil ? » [S001].");
        assert_eq!(side(name).last().unwrap()["data"]["calls"], 3);
    }
    let order: Vec<_> = seen.iter().filter(|(n, _)| n == "side").map(|(_, d)| d["side"].as_str().unwrap()).collect();
    assert!(order.is_sorted()); // « multimodal » puis « texte », jamais mélangés
    assert!(!seen.iter().any(|(_, d)| d.to_string().contains("/secret/"))); // aucun chemin du disque

    let asked = s.fake.lock().unwrap().asked.clone();
    assert_eq!(asked.iter().map(|a| (a["mode"].as_str().unwrap(), a["doc_ids"].clone(), a["model"].as_str().unwrap())).collect::<Vec<_>>(),
               [("multimodal", json!(["b"]), "modele-gratuit"), ("texte", json!(["b"]), "modele-gratuit")]);
    let (name, last) = seen.last().unwrap();
    assert_eq!(name, "complete");
    let owner = s.app.db.one("SELECT user_id, title FROM conversations WHERE id = ?", [last["chat_id"].as_i64().unwrap()], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))).unwrap();
    assert_eq!(owner, Some((anne.user.id, "Quel seuil ?".into())));
    assert_ne!(admin.user.id, anne.user.id);
}

#[tokio::test]
async fn members_only_and_only_their_documents() {
    let s = site().await;
    let (_admin, anne, bob) = (s.account("admin"), s.account("anne"), s.account("bob"));
    let ws = s.space(&anne, &[]);
    let secret = s.upload(&anne, ws, "secret.pdf", b"%PDF", "workspace").await.1["id"].clone();
    let ask = json!({"question": "Quoi ?", "document_ids": [secret]});
    assert_eq!(s.call(&s.visitor(), "POST", "/compare/1", ask.clone()).await.0, 401);
    assert_eq!(s.call(&bob, "POST", &format!("/compare/{ws}"), ask.clone()).await.0, 404);
    assert_eq!(s.call(&bob, "POST", "/compare/1", ask).await.0, 404); // document d'un autre espace
    assert_eq!(s.call(&anne, "POST", &format!("/compare/{ws}"), json!({"question": "  "})).await.0, 400);
    assert_eq!(s.call(&anne, "POST", &format!("/compare/{ws}"), json!({"question": "a".repeat(4001)})).await.0, 400);
    assert!(s.fake.lock().unwrap().asked.is_empty());
}

#[tokio::test]
async fn a_failure_on_one_side_does_not_stop_the_other() {
    let s = site().await;
    let anne = s.account("anne");
    s.fake.lock().unwrap().broken.push("Quel seuil ?".into());
    let mut events = Events::new(s.send(&anne, "POST", "/compare/1", "application/json", json!({"question": "Quel seuil ?"}).to_string()).await);
    let error = events.until("side", |d| d["type"] == "error").await;
    assert_eq!(error, json!({"side": "multimodal", "type": "error", "data": {"message": "Limite gratuite atteinte."}}));
    events.until("side", |d| d["side"] == "texte" && d["type"] == "done").await;
    events.until("complete", |d| d["chat_id"].is_i64()).await;
}

#[tokio::test]
async fn leaving_the_page_stops_the_comparison() {
    let s = site().await;
    let anne = s.account("anne");
    let mut events = Events::new(s.send(&anne, "POST", "/compare/1", "application/json", json!({"question": "Question lente"}).to_string()).await);
    events.until("side", |d| d["type"] == "search").await;
    drop(events);
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert_eq!(s.fake.lock().unwrap().asked.len(), 1); // l'autre côté n'a pas été interrogé
    assert_eq!(s.app.db.one("SELECT COUNT(*) FROM conversations", [], |r| r.get::<_, i64>(0)).unwrap(), Some(0)); // rien à garder
}
