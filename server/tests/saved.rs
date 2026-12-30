//! Comparaison et recherche approfondie, de la question jusqu'à la conversation relue et la notification.
mod assistant;
use assistant::{Events, document, site};
use serde_json::{Value, json};

#[tokio::test]
async fn a_comparison_is_kept_in_its_space() {
    let s = site().await;
    let (_admin, anne, bob) = (s.account("admin"), s.account("anne"), s.account("bob"));
    let ws = s.space(&anne, &[]);
    s.upload(&anne, ws, "guide.pdf", b"%PDF", "workspace").await;
    let mut events = Events::new(s.send(&anne, "POST", &format!("/compare/{ws}"), "application/json", json!({"question": "Et autre chose ?"}).to_string()).await);
    let sources = events.until("side", |d| d["type"] == "sources").await["data"]["sources"].clone();
    assert_eq!((&sources[0]["index"], &sources[0]["page_no"], sources[0]["document_id"].is_i64()), (&json!("S001"), &json!(7), true));
    let chat = events.until("complete", |_| true).await["chat_id"].as_i64().unwrap();
    assert!(events.seen.iter().any(|(_, d)| d["data"]["text"].as_str().is_some_and(|t| t.contains("[S001][S002]"))));

    assert_eq!(s.get(&anne, &format!("/rag/chat/{ws}/chats")).await.1["chats"][0]["id"], chat);
    assert_eq!(s.get(&anne, "/rag/chat/1/chats").await.1["chats"], json!([]));
    let path = format!("/rag/chat/{ws}/history?chat_id={chat}");
    let messages = s.get(&anne, &path).await.1["messages"].clone();
    let modes: Vec<_> = messages.as_array().unwrap().iter().map(|m| (m["role"].as_str().unwrap(), m["mode"].as_str())).collect();
    assert_eq!(modes, [("user", None), ("assistant", Some("multimodal")), ("assistant", Some("texte"))]);
    assert_eq!(s.get(&bob, &path).await.0, 404);
}

#[tokio::test]
async fn a_background_research_is_saved_and_announced() {
    let s = site().await;
    let (_admin, anne) = (s.account("admin"), s.account("anne"));
    {
        let mut fake = s.fake.lock().unwrap();
        fake.documents = vec![document("a", "guide.pdf", "pret", 9, 9, 9)];
        fake.replies = [json!({"sous_questions": [{"question": "Question lente"}, {"question": "Et autre chose ?"}]}), json!("# Rapport\n\nUn fait [S2].")].into();
    }
    let ask = json!({"message": "Que faire ?", "new_chat": true, "mode": "research", "can_review": true}).to_string();
    let mut events = Events::new(s.send(&anne, "POST", "/rag/chat/1/stream", "application/json", ask).await);
    let chat = events.until("chat", |_| true).await["id"].as_i64().unwrap();
    let run = events.until("research_run", |_| true).await["id"].as_str().unwrap().to_string();
    events.until("tool_call", |_| true).await;
    s.post(&anne, &format!("/rag/research/runs/{run}/background?on=true")).await;
    drop(events);
    s.post(&anne, &format!("/rag/research/runs/{run}/tasks/t1/stop")).await;
    let mut events = Events::new(s.send(&anne, "GET", &format!("/rag/research/runs/{run}/events"), "", "").await);
    let live = events.until("complete", |_| true).await;

    let saved = s.get(&anne, &format!("/rag/chat/1/history?chat_id={chat}")).await.1["messages"].clone();
    assert_eq!((&saved[0]["content"], saved.as_array().unwrap().len()), (&json!("Que faire ?"), 2));
    for field in ["message_id", "sources"] { assert_eq!(saved[1][field], live[field], "{field}"); }
    assert_eq!(saved[1]["content"], live["answer"]);
    assert_eq!((&live["sources"][0]["index"], &live["sources"][0]["page_no"], live["sources"].as_array().unwrap().len()), (&json!("S002"), &json!(3), 1));
    let steps = saved[1]["agent_steps"].as_array().unwrap();
    assert_eq!(steps.iter().map(|x| x["step"].as_str().unwrap()).collect::<Vec<_>>(), ["analyzing", "retrieving", "generating", "research"]);
    assert_eq!(steps[3]["research"]["tasks"][0]["status"], "stopped");
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let list: Value = s.get(&anne, "/notifications").await.1;
    assert!(list.to_string().contains("Recherche terminée") && list.to_string().contains(&format!("/w/1/c/{chat}")), "{list}");
}

#[tokio::test]
async fn the_uploader_is_told_when_reading_ends() {
    let s = site().await;
    let (_admin, anne) = (s.account("admin"), s.account("anne"));
    s.upload(&anne, 1, "guide.pdf", b"%PDF", "workspace").await;
    {
        let d = &mut s.fake.lock().unwrap().documents[0];
        (d["status"], d["pages"], d["useful_pages"], d["pages_done"], d["pages_read"]) = ("incomplet".into(), 4.into(), 4.into(), 4.into(), 1.into());
    }
    tokio::time::sleep(std::time::Duration::from_millis(5800)).await;
    let list = s.get(&anne, "/notifications").await.1.to_string();
    assert!(list.contains("« guide » est prêt") && list.contains("1 page sur 4 lue par le modèle de vision."), "{list}");
}
