mod chat_support;
use std::sync::atomic::Ordering;

use chat_support::*;
use docagent_site::{chat, db::Db};
use serde_json::{Value, json};

#[tokio::test]
async fn answer_events_come_in_order_and_match_the_saved_message() {
    let s = site().await;
    let (_, me) = s.account("Lina");
    let events = s.ask(&me, 1, json!({"message": "Quel seuil ?", "enable_thinking": true, "history": [{"role": "user", "content": "faux passé"}]})).await;
    let names: Vec<&str> = events.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["chat", "status", "status", "status", "status", "sources", "status", "token", "token", "token", "status", "complete"]);
    let new = &events[0].1;
    assert_eq!((new["created"].as_bool(), new["title"].as_str(), new["title_source"].as_str(), new["workspace_id"].as_i64()), (Some(true), Some("Quel seuil ?"), Some("auto"), Some(1)));
    let text: String = named(&events, "token").iter().map(|d| d["text"].as_str().unwrap()).collect();
    assert_eq!(text, "Le seuil est de 1,2 g/l [S001].");
    let source = &named(&events, "sources")[0]["sources"][0];
    assert_eq!((source["index"].as_str(), source["page_no"].as_i64(), source["document_id"].as_i64()), (Some("S001"), Some(2), Some(1)));
    assert!(source["content"].as_str().unwrap().contains("| Glycémie à jeun | 1,26 g/l |"));
    assert!(!format!("{events:?}").contains("/secret/"), "le chemin de l'image reste sur le serveur");

    let end = named(&events, "complete")[0];
    let saved = s.get(&me, &format!("/rag/chat/1/history?chat_id={}", new["id"])).await;
    let (question, answer) = (&saved["messages"][0], &saved["messages"][1]);
    assert_eq!((question["role"].as_str(), question["content"].as_str()), (Some("user"), Some("Quel seuil ?")));
    assert_eq!((&answer["message_id"], &answer["content"], &answer["sources"], &answer["provenance"]), (&end["message_id"], &end["answer"], &end["sources"], &end["provenance"]));
    assert_eq!(new["message_id"], end["message_id"]);
    let shown: Vec<&Value> = answer["agent_steps"].as_array().unwrap().iter().map(|x| &x["detail"]).collect();
    assert_eq!(shown, named(&events, "status").iter().map(|d| &d["detail"]).collect::<Vec<_>>());

    let sent = s.fake.asked.lock().unwrap()[0].clone();
    assert_eq!((sent["quick"].as_bool(), sent["history"].as_array().map(Vec::len), &sent["doc_ids"]), (Some(false), Some(0), &json!(["doc1", "doc2"])));
}

#[tokio::test]
async fn history_comes_from_the_database_and_options_reach_the_agent() {
    let s = site().await;
    let (_, me) = s.account("Lina");
    let first = s.ask(&me, 1, json!({"message": "Quel seuil ?"})).await;
    let id = &first[0].1["id"];
    s.app.db.run("UPDATE workspaces SET system_prompt = 'Réponds en une phrase.', settings = '{\"chat_model\": \"modele-espace\"}' WHERE id = 1", []).unwrap();
    s.get(&me, "/rag/chat/1/chats").await;
    s.ask(&me, 1, json!({"message": "Et ensuite ?", "chat_id": id, "document_ids": [2]})).await;
    s.ask(&me, 1, json!({"message": "Autre modèle ?", "chat_id": id, "model": "mon-modele", "document_ids": []})).await;
    let asked = s.fake.asked.lock().unwrap().clone();
    assert_eq!(asked[0]["quick"], true);
    assert_eq!(asked[1]["history"], json!([{"role": "user", "content": "Quel seuil ?"}, {"role": "assistant", "content": "Le seuil est de 1,2 g/l [S1]."}]));
    assert_eq!((&asked[1]["doc_ids"], &asked[1]["model"]), (&json!(["doc2"]), &json!("modele-espace")));
    assert!(asked[1]["extra"].as_str().unwrap().contains("Réponds en une phrase."));
    assert_eq!((asked[2]["doc_ids"].as_array().unwrap().len(), &asked[2]["model"]), (2, &json!("mon-modele")));
    assert_eq!(s.call(&me, "POST", "/rag/chat/1/stream", json!({"message": "Quoi ?", "document_ids": [99]})).await.0, 404);
    assert_eq!(s.call(&me, "POST", "/rag/chat/1/stream", json!({"message": " "})).await.0, 400);
    assert_eq!(s.call(&me, "POST", "/rag/chat/1/stream", json!({"message": "é".repeat(4001)})).await.0, 400);
}

#[tokio::test]
async fn revision_replaces_the_text_and_numbers_are_traced_in_utf16() {
    let s = site().await;
    let (_, me) = s.account("Lina");
    let events = s.ask(&me, 1, json!({"message": "Réponse corrigée ?", "enable_thinking": true})).await;
    let names: Vec<&str> = events.iter().map(|(n, _)| n.as_str()).collect();
    let back = names.iter().position(|n| *n == "token_rollback").unwrap();
    assert!(names[..back].contains(&"token") && names[back..].contains(&"token"));
    let end = named(&events, "complete")[0];
    assert_eq!(end["answer"], "👉 Le seuil est de 1,26 g/l [S001][S009].");
    let trace = &end["provenance"]["traces"][0];
    assert_eq!(slice(end["answer"].as_str().unwrap(), &trace["start"], &trace["end"]), "1,26 g/l");
    let (proof, content) = (&trace["evidence"], end["sources"][0]["content"].as_str().unwrap());
    assert_eq!(slice(content, &proof["at"][0], &proof["at"][1]), proof["found"].as_str().unwrap());
    assert_eq!(slice(proof["quote"].as_str().unwrap(), &proof["mark"][0], &proof["mark"][1]), proof["found"].as_str().unwrap());
    let details: String = s.app.db.one("SELECT details FROM turns", [], |r| r.get(0)).unwrap().unwrap();
    assert_eq!(serde_json::from_str::<Value>(&details).unwrap()["problem"], "", "le défaut a été corrigé");
}

#[tokio::test]
async fn closing_the_page_stops_the_agent_and_keeps_what_was_written() {
    let s = site().await;
    let (_, me) = s.account("Lina");
    let (stream, read) = s.ask_until(&me, json!({"message": "Question lente", "new_chat": true}), "[S001]. Suite").await;
    assert_eq!(s.fake.open.load(Ordering::SeqCst), 1);
    drop(stream);
    s.until("agent arrêté", |s| s.fake.open.load(Ordering::SeqCst) == 0).await;
    s.until("réponse gardée", |s| s.statuses() == ["arrete"]).await;
    let id = &events(&read)[0].1["id"];
    let saved = s.get(&me, &format!("/rag/chat/1/history?chat_id={id}")).await;
    let content = saved["messages"][1]["content"].as_str().unwrap();
    assert!(content.starts_with("Début de réponse [S001]. Suite") && content.contains("arrêtée avant la fin"), "{content}");
    assert_eq!(saved["messages"][1]["message_id"], events(&read)[0].1["message_id"]);

    // Arrêtée avant le premier mot : rien dans la liste, mais « Réessayer » retrouve la conversation.
    let (stream, read) = s.ask_until(&me, json!({"message": "Question muette", "new_chat": true}), "Lecture de la question").await;
    let id = events(&read)[0].1["id"].clone();
    assert_eq!(s.get(&me, "/rag/chat/1/chats").await["chats"].as_array().unwrap().len(), 2, "visible pendant la réponse");
    drop(stream);
    s.until("conversation cachée", |s| s.app.db.one("SELECT hidden FROM conversation_info ORDER BY conversation_id DESC", [], |r| r.get(0)).unwrap() == Some(1)).await;
    assert_eq!(s.get(&me, "/rag/chat/1/chats").await["chats"].as_array().unwrap().len(), 1);
    let again = s.ask(&me, 1, json!({"message": "Quel seuil ?", "chat_id": id})).await;
    assert_eq!(again.last().unwrap().0, "complete");
    assert_eq!(s.get(&me, "/rag/chat/1/chats").await["chats"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn failures_are_shown_and_saved() {
    let s = site().await;
    let (_, me) = s.account("Lina");
    for (question, message) in [("En panne ?", "Tous les modèles gratuits sont occupés."), ("Un refus ?", "Assistant occupé.")] {
        let events = s.ask(&me, 1, json!({"message": question})).await;
        let end = named(&events, "complete")[0];
        assert_eq!(end["provenance"]["model_error"]["message"], message);
        assert!(named(&events, "error").is_empty());
    }
    let events = s.ask(&me, 1, json!({"message": "Réponse coupée ?"})).await;
    let end = named(&events, "complete")[0];
    assert!(end["answer"].as_str().unwrap().starts_with("Début\n\nLa réponse a été interrompue.") && end["provenance"]["model_error"].is_null());
    assert_eq!(s.statuses(), ["erreur", "erreur", "erreur"]);
    let events = s.ask(&me, 1, json!({"message": "Réponse introuvable ?"})).await;
    assert_eq!(named(&events, "complete")[0]["provenance"]["not_found"], json!({"searched": ["seuil glycémie"], "sources_seen": 1, "indexing_documents": 0}));
}

#[tokio::test]
async fn a_chat_deleted_during_the_answer_stops_it() {
    let s = site().await;
    let (_, me) = s.account("Lina");
    let (mut stream, read) = s.ask_until(&me, json!({"message": "Question lente", "new_chat": true}), "Suite").await;
    let id = events(&read)[0].1["id"].as_i64().unwrap();
    assert_eq!(s.call(&me, "DELETE", &format!("/rag/chat/1/chats/{id}"), Value::Null).await, (200, json!({"status": "deleted", "chat_id": id})));
    let mut rest = String::new();
    while let Some(part) = futures::StreamExt::next(&mut stream).await { rest += std::str::from_utf8(&part.unwrap()).unwrap(); }
    assert_eq!(events(&rest).last().unwrap().0, "error");
    s.until("agent arrêté", |s| s.fake.open.load(Ordering::SeqCst) == 0).await;
    assert!(s.statuses().is_empty());
    assert_eq!(s.call(&me, "GET", &format!("/rag/chat/1/history?chat_id={id}"), Value::Null).await.0, 404);
}

#[tokio::test]
async fn another_users_chat_is_not_found() {
    let s = site().await;
    let (_, me) = s.account("Lina");
    let (_, other) = s.account("Omar");
    let id = s.ask(&other, 1, json!({"message": "Quel seuil ?"})).await[0].1["id"].clone();
    let message = s.get(&other, &format!("/rag/chat/1/history?chat_id={id}")).await["messages"][1]["message_id"].as_str().unwrap().to_string();
    // Même l'administrateur ne lit pas les conversations des autres.
    for (method, path, body) in [("GET", format!("/rag/chat/1/history?chat_id={id}"), Value::Null), ("DELETE", format!("/rag/chat/1/chats/{id}"), Value::Null),
                                 ("PATCH", format!("/rag/chat/1/chats/{id}"), json!({"title": "x"})), ("POST", "/rag/chat/1/stream".into(), json!({"message": "x", "chat_id": id})),
                                 ("GET", format!("/rag/chat/1/messages/{message}/suggestions"), Value::Null),
                                 ("POST", "/rag/chat/1/rate".into(), json!({"message_id": message, "source_index": "S001", "rating": "relevant"}))] {
        for cookie in [me.as_str(), "docagent_visiteur=inconnu"] {
            let status = s.call(cookie, method, &path, body.clone()).await.0;
            assert!(status == 404 || (status == 401 && cookie != me), "{method} {path} : {status}");
        }
    }
    assert_eq!(s.get(&me, "/rag/chat/1/chats").await["chats"], json!([]));
    assert_eq!(s.call(&other, "GET", "/rag/chat/7/chats", Value::Null).await.0, 404);
    let rated = s.call(&other, "POST", "/rag/chat/1/rate", json!({"message_id": message, "source_index": "S001", "rating": "relevant"})).await;
    assert_eq!(rated, (200, json!({"success": true, "message_id": message, "ratings": {"S001": "relevant"}})));
}

#[tokio::test]
async fn a_guest_has_three_questions_even_with_two_tabs() {
    let s = site().await;
    s.account("Lina");
    let guest = "docagent_visiteur=navigateur-1";
    // Une réponse en panne est rendue.
    s.ask(guest, 1, json!({"message": "En panne ?"})).await;
    assert_eq!(s.app.accounts.guest_left("navigateur-1").unwrap(), 3);
    let id = s.ask(guest, 1, json!({"message": "Quel seuil ?"})).await[0].1["id"].clone();
    s.ask(guest, 1, json!({"message": "Et après ?", "chat_id": id})).await;
    let (a, b) = tokio::join!(s.send(guest, "POST", "/rag/chat/1/stream", json!({"message": "Onglet 1", "new_chat": true})), s.send(guest, "POST", "/rag/chat/1/stream", json!({"message": "Onglet 2", "new_chat": true})));
    let mut statuses = [a.status().as_u16(), b.status().as_u16()];
    statuses.sort();
    assert_eq!(statuses, [200, 401]);
    drop((a, b));
    let (status, body) = s.call(guest, "POST", "/rag/chat/1/stream", json!({"message": "Encore ?"})).await;
    assert_eq!((status, &body["detail"]["code"]), (401, &json!("guest_limit")));
    // Une demande refusée avant d'être posée ne compte pas ; la recherche approfondie demande un compte.
    let other = "docagent_visiteur=navigateur-2";
    assert_eq!(s.call(other, "POST", "/rag/chat/1/stream", json!({"message": "x", "document_ids": [99]})).await.0, 404);
    assert_eq!(s.call(other, "POST", "/rag/chat/1/stream", json!({"message": "x", "mode": "research"})).await.0, 401);
    assert_eq!(s.app.accounts.guest_left("navigateur-2").unwrap(), 3);
    // Le visiteur relit sa conversation, mais ne la modifie pas.
    assert_eq!(s.get(guest, &format!("/rag/chat/1/history?chat_id={id}")).await["total"], 4);
    assert_eq!(s.call(guest, "DELETE", &format!("/rag/chat/1/chats/{id}"), Value::Null).await.0, 401);
}

#[tokio::test]
async fn signing_in_during_an_answer_keeps_the_conversation() {
    let s = site().await;
    let (me, cookie) = s.account("Lina");
    let (stream, read) = s.ask_until("docagent_visiteur=nav", json!({"message": "Question lente", "new_chat": true}), "Suite").await;
    let id = events(&read)[0].1["id"].as_i64().unwrap();
    let guest = s.app.accounts.release_guest("nav").unwrap().unwrap();
    assert_eq!(chat::transfer(&s.app, guest, me.id).unwrap(), Some(id));
    drop(stream);
    s.until("réponse gardée", |s| s.statuses() == ["arrete"]).await;
    assert_eq!(s.get(&cookie, &format!("/rag/chat/1/history?chat_id={id}")).await["total"], 2);
}

/// Base écrite par la version Streamlit, avant l'ajout des espaces.
fn old_database(folder: &std::path::Path) {
    let db = Db::open(&folder.join("docagent.db"), &["CREATE TABLE conversations (id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INTEGER NOT NULL, title TEXT NOT NULL, updated_at REAL NOT NULL);
        CREATE TABLE turns (id INTEGER PRIMARY KEY, conversation_id INTEGER NOT NULL REFERENCES conversations (id) ON DELETE CASCADE, created_at REAL NOT NULL, mode TEXT NOT NULL,
          question TEXT NOT NULL, answer TEXT NOT NULL, details TEXT NOT NULL);
        INSERT INTO conversations VALUES (4, 1, 'Ancienne', 1700000000), (5, 1, 'Comparée', 1700000100);"]).unwrap();
    let details = |sources: &Value, steps: Value| json!({"doc_ids": null, "status": "termine", "error": "", "scope": "document", "problem": "", "seconds": 12.5, "calls": 4, "model": "", "models": [], "sources": sources["sources"], "steps": steps}).to_string();
    let steps = json!([{"type": "plan", "data": {"queries": ["seuil"], "scope": "document"}}, {"type": "search", "data": {"round": 1, "query": "seuil", "pages": 1}},
                       {"type": "review", "data": {"kept": 1, "enough": true, "missing": ""}}, {"type": "verify", "data": {"ok": true, "problem": ""}}]);
    let add = "INSERT INTO turns (conversation_id, created_at, mode, question, answer, details) VALUES (?, 1700000000, ?, 'Seuil ?', ?, ?)";
    db.run(add, rusqlite::params![4, "multimodal", "Le seuil est de 1,26 g/l [S1; S2].", details(&sources("doc1"), steps)]).unwrap();
    db.run(add, rusqlite::params![4, "multimodal", "Document supprimé [S1].", details(&sources("disparu"), json!([]))]).unwrap();
    db.run(add, rusqlite::params![5, "multimodal", "A [S1]", details(&sources("doc1"), json!([]))]).unwrap();
    db.run(add, rusqlite::params![5, "texte", "B", details(&sources("doc1"), json!([]))]).unwrap();
}

#[tokio::test]
async fn conversations_of_the_old_site_stay_readable() {
    let folder = tempfile::tempdir().unwrap();
    old_database(folder.path());
    let s = site_in(folder).await;
    let (me, cookie) = s.account("Lina");
    assert_eq!(me.id, 1);
    let chats = s.get(&cookie, "/rag/chat/1/chats").await;
    assert_eq!((&chats["chats"][0]["title"], &chats["chats"][1]["title"], &chats["chats"][1]["created_at"]), (&json!("Comparée"), &json!("Ancienne"), &json!("2023-11-14T22:13:20.000Z")));
    let old = s.get(&cookie, "/rag/chat/1/history?chat_id=4").await;
    let answer = &old["messages"][1];
    assert_eq!((&answer["content"], &answer["message_id"], &answer["sources"][0]["index"]), (&json!("Le seuil est de 1,26 g/l [S001][S002]."), &json!("t1"), &json!("S001")));
    assert_eq!(answer["provenance"]["traces"][0]["evidence"]["page_no"], 2);
    assert_eq!(answer["agent_steps"].as_array().unwrap().iter().map(|x| x["step"].as_str().unwrap()).collect::<Vec<_>>(), ["retrieving", "retrieving", "review", "generating", "verify"]);
    assert_eq!(old["messages"][3]["sources"][0]["document_id"], 0);
    // La comparaison montre la question une seule fois.
    let both = s.get(&cookie, "/rag/chat/1/history?chat_id=5").await;
    let shown: Vec<&str> = both["messages"].as_array().unwrap().iter().map(|m| m["content"].as_str().unwrap()).collect();
    assert_eq!(shown, ["Seuil ?", "**RAG multimodal agentique**\n\nA [S001]", "**RAG texte seul**\n\nB"]);
    // Renommer, chercher sans accents, puis tout effacer.
    let renamed = s.call(&cookie, "PATCH", "/rag/chat/1/chats/4", json!({"title": "  Mon   titre "})).await.1;
    assert_eq!((&renamed["title"], &renamed["title_source"]), (&json!("Mon titre"), &json!("user")));
    assert_eq!(s.get(&cookie, "/rag/chat/1/chats?q=SUPPRIME").await["chats"].as_array().unwrap().len(), 1);
    assert_eq!(s.call(&cookie, "DELETE", "/rag/chat/1/history", Value::Null).await.0, 200);
    assert_eq!(s.app.db.one("SELECT COUNT(*) FROM turns", [], |r| r.get::<_, i64>(0)).unwrap(), Some(0));
}

#[tokio::test]
async fn deleting_a_workspace_deletes_its_conversations() {
    let s = site().await;
    let (me, _) = s.account("Lina");
    s.app.db.run("INSERT INTO workspaces (id, name, created_at, updated_at) VALUES (2, 'Équipe', 0, 0)", []).unwrap();
    let id = chat::new_chat(&s.app, me.id, 2, "Titre").unwrap();
    chat::save_turn(&s.app, me.id, id, &chat::Turn { question: "Q".into(), answer: "R".into(), status: "termine".into(), ..Default::default() }).unwrap().unwrap();
    assert!(chat::chat(&s.app, me.id, 1, id).is_err() && chat::chat(&s.app, me.id, 2, id).is_ok());
    s.app.db.run("DELETE FROM workspaces WHERE id = 2", []).unwrap();
    assert_eq!(s.app.db.one("SELECT (SELECT COUNT(*) FROM conversations) + (SELECT COUNT(*) FROM turns)", [], |r| r.get::<_, i64>(0)).unwrap(), Some(0));
}

#[tokio::test]
async fn an_answer_nobody_checked_says_so_first() {
    let s = site().await;
    let (_, me) = s.account("Lina");
    let events = s.ask(&me, 1, json!({"message": "Seuil sans contrôle ?"})).await;
    let last = &events.iter().find(|e| e.0 == "complete").unwrap().1;
    assert!(last["answer"].as_str().unwrap().starts_with("> **Réponse non vérifiée.**"));
    let history = s.get(&me, &format!("/rag/chat/1/history?chat_id={}", events[0].1["id"])).await;
    assert!(history["messages"][1]["agent_steps"].as_array().unwrap().iter().any(|x| x["step"] == "unverified"));
}

#[tokio::test]
async fn models_have_readable_names() {
    let s = site().await;
    let models = s.get("", "/models").await;
    assert_eq!(models, json!({"ready": true, "models": [{"id": "google/gemma-4-31b-it:free", "label": "Gemma 4 31B (OpenRouter)", "failed_seconds": 12},
        {"id": "nvidia:nvidia/nemotron-3.5-super-vl-120b-a12b", "label": "Nemotron 3.5 Super VL (NVIDIA)", "failed_seconds": null}]}));
}
