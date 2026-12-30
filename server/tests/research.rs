mod assistant;
use std::{collections::HashMap, time::Duration};

use assistant::{Browser, Events, Site, document, site};
use docagent_site::{caller::Anyone, research};
use serde_json::{Value, json};

/// Espace commun avec un document lisible, et le plan que rendra le modèle.
async fn ready(questions: &[&str]) -> (Site, Browser, Browser) {
    let s = site().await;
    let (admin, anne) = (s.account("admin"), s.account("anne"));
    let mut fake = s.fake.lock().unwrap();
    fake.documents = vec![document("a", "guide.pdf", "pret", 9, 9, 9)];
    fake.replies.push_back(json!({"objectif": "Comprendre", "plan_du_rapport": ["Seuils", "Suivi"], "sous_questions": questions.iter().map(|q| json!({"question": q, "raison": "utile"})).collect::<Vec<_>>()}));
    drop(fake);
    (s, admin, anne)
}

fn who(s: &Site, b: &Browser) -> Anyone { Anyone { app: s.app.clone(), user: b.user.clone(), admin: false, guest_token: String::new(), session: String::new() } }

/// Lance une recherche comme le fait chat.rs, et rend son flux et son numéro.
async fn start(s: &Site, b: &Browser) -> (Events, String, i64) {
    let chat = s.chat(b);
    let mut events = Events::new(research::start(who(s, b), 1, chat, "Que faire ?".into(), String::new()).await.unwrap());
    let run = events.until("research_run", |_| true).await;
    assert_eq!((&run["status"], &run["finished"], &run["background"], &run["chat_id"]), (&json!("running"), &json!(false), &json!(false), &json!(chat)));
    (events, run["id"].as_str().unwrap().into(), chat)
}

fn task<'a>(id: &'a str, status: &'a str) -> impl Fn(&Value) -> bool + 'a { move |t| t["id"] == id && t["status"] == status }

#[tokio::test]
async fn plan_answers_and_report_share_one_list_of_sources() {
    let (s, _, anne) = ready(&["Quel seuil ?", "Et autre chose ?"]).await;
    s.fake.lock().unwrap().replies.push_back(json!("# Rapport\n\nUn fait [S1, S2]. Un autre [S9]. Encore [S2]."));
    assert_eq!(s.get(&anne, "/rag/research/1/capabilities").await.1["available"], true);
    let (mut events, id, chat) = start(&s, &anne).await;
    let done = events.until("complete", |_| true).await;
    assert!(events.next().await.is_none());

    assert_eq!(events.seen[0].0, "research_run"); // chat.rs met « chat » devant
    let plan = &events.seen.iter().find(|(n, _)| n == "research_plan").unwrap().1;
    assert_eq!((&plan["objective"], &plan["outline"], &plan["orchestrator_model"], &plan["calls_planned"]), (&json!("Comprendre"), &json!(["Seuils", "Suivi"]), &json!("modele-gratuit"), &json!(8)));
    let first = &plan["tasks"][0];
    for field in ["id", "question", "kind", "document_ids", "rationale", "status", "detail", "source_count", "error", "ms", "cost_usd", "model", "started_at", "attempts", "step_count"] { assert!(first.get(field).is_some(), "{field}"); }
    assert!(first.get("steps").is_none()); // la page garde les étapes déjà reçues
    let said: Vec<_> = events.seen.iter().filter(|(n, _)| n == "status").map(|(_, d)| (d["step"].as_str().unwrap(), d["detail"].as_str().unwrap())).collect();
    assert_eq!(said, [("analyzing", "Préparation du plan. Une recherche utilise jusqu'à 14 appels environ, sur les 50 gratuits par jour."),
                      ("retrieving", "2 sous-questions, l'une après l'autre. Encore 7 appels environ jusqu'au rapport."), ("generating", "Rédaction du rapport")]);
    let calls: Vec<_> = events.seen.iter().filter(|(n, _)| n == "tool_call").map(|(_, d)| (d["id"].as_str().unwrap(), d["task"].as_str().unwrap(), d["summary"].as_str().unwrap())).collect();
    assert_eq!(calls, [("t1.1", "t1", "2 pages trouvées"), ("t1.2", "t1", "1 page utile"), ("t2.1", "t2", "2 pages trouvées"), ("t2.2", "t2", "1 page utile")]);

    // t1 cite la page 3 ; t2 cite les pages 7 et 3, qui deviennent S2 et S1.
    let sent = s.fake.lock().unwrap().completed[1]["messages"][1]["content"].as_str().unwrap().to_string();
    assert!(sent.contains("Réponse à « Quel seuil ? » [S1]."), "{sent}");
    assert!(sent.contains("Réponse à « Et autre chose ? » [S2][S1]."), "{sent}");
    assert!(sent.contains("[S1] Guide, page 3\n[S2] Guide, page 7"), "{sent}");
    assert_eq!(done["answer"], "# Rapport\n\nUn fait [S001][S002]. Un autre. Encore [S002]."); // S9 n'existe pas
    let r = &done["research"];
    assert_eq!((&r["sources_found"], &r["sources_cited"], &r["calls"]), (&json!(2), &json!(2), &json!(8)));
    assert_eq!(r["tasks"][1]["steps"].as_array().unwrap().len(), 2);
    let asked = s.fake.lock().unwrap().asked.clone();
    assert!(asked.iter().all(|a| a["quick"] == true && a["mode"] == "multimodal" && a["doc_ids"] == json!(["a"])));

    // Finie : elle n'est plus proposée, ne se commande plus, mais se relit.
    assert_eq!(s.get(&anne, &format!("/rag/research/1/runs?chat_id={chat}")).await.1, json!([]));
    assert_eq!(s.post(&anne, &format!("/rag/research/runs/{id}/stop")).await, (409, json!({"detail": "La recherche est déjà terminée."})));
    let mut again = Events::new(s.send(&anne, "GET", &format!("/rag/research/runs/{id}/events"), "", "").await);
    assert_eq!(again.rest().await, events.seen);
    let mut end = Events::new(s.send(&anne, "GET", &format!("/rag/research/runs/{id}/events?after={}", events.seen.len() - 1), "", "").await);
    assert_eq!(end.rest().await.len(), 1);
}

#[tokio::test]
async fn only_the_person_who_started_it_sees_a_research() {
    let (s, admin, anne) = ready(&["Question lente"]).await;
    let (mut events, id, chat) = start(&s, &anne).await;
    events.until("research_task", task("t1", "running")).await;
    for other in [&admin, &s.account("bob")] {
        assert_eq!(s.get(other, "/rag/research/1/runs").await, (200, json!([])));
        assert_eq!(s.get(other, &format!("/rag/research/runs/{id}/events")).await.0, 404);
        for action in ["background", "stop", "proceed", "tasks/t1/stop", "tasks/t1/retry"] { assert_eq!(s.post(other, &format!("/rag/research/runs/{id}/{action}")).await.0, 404, "{action}"); }
    }
    let visitor = s.visitor();
    assert_eq!(s.get(&visitor, "/rag/research/1/capabilities").await.0, 401);
    assert_eq!(s.get(&visitor, "/rag/research/1/runs").await.0, 401);
    assert_eq!(s.post(&visitor, &format!("/rag/research/runs/{id}/stop")).await.0, 401);
    let refused = |b: &Browser, ws, chat| research::start(who(&s, b), ws, chat, "Que faire ?".into(), String::new());
    assert_eq!(refused(&visitor, 1, chat).await.unwrap_err().status, 401);
    assert_eq!(refused(&admin, 1, chat).await.unwrap_err().status, 404); // conversation d'une autre personne
    let private = s.space(&admin, &[]);
    assert_eq!(refused(&anne, private, chat).await.unwrap_err().status, 404);
    assert_eq!(refused(&anne, 1, chat).await.unwrap_err().status, 409); // une seule à la fois
    assert_eq!(s.post(&anne, &format!("/rag/research/runs/{id}/stop")).await, (200, json!({"stopped": true})));
    let (name, last) = events.rest().await.last().unwrap().clone();
    assert_eq!((name.as_str(), &last["answer"], &last["research"]["tasks"][0]["status"]), ("complete", &json!("Recherche arrêtée avant la première réponse."), &json!("stopped")));
}

#[tokio::test]
async fn a_question_is_stopped_then_retried_from_a_second_page() {
    let (s, _, anne) = ready(&["Question lente", "Panne ?", "Quel seuil ?"]).await;
    s.fake.lock().unwrap().broken.push("Panne ?".into());
    let (mut first, id, chat) = start(&s, &anne).await;
    first.until("tool_call", |c| c["task"] == "t1").await;

    // Deuxième page : elle retrouve la recherche, puis reçoit tout depuis le début.
    let runs = s.get(&anne, &format!("/rag/research/1/runs?chat_id={chat}")).await.1;
    assert_eq!((&runs[0]["id"], &runs[0]["phase"], runs.as_array().unwrap().len()), (&json!(id), &json!("investigate"), 1));
    assert_eq!(s.get(&anne, "/rag/research/1/runs?chat_id=999").await.1, json!([]));
    let mut second = Events::new(s.send(&anne, "GET", &format!("/rag/research/runs/{id}/events"), "", "").await);
    second.until("tool_call", |c| c["task"] == "t1").await;
    drop(first); // la première page se ferme : la deuxième garde la recherche en vie

    let act = |action: &str| { let path = format!("/rag/research/runs/{id}/{action}"); let (s, anne) = (&s, &anne); async move { s.post(anne, &path).await } };
    assert_eq!(act("proceed").await.0, 409);
    assert_eq!(act("tasks/t9/stop").await.0, 409);
    assert_eq!(act("tasks/t1/retry").await.0, 409); // encore en cours
    assert_eq!(act("tasks/t1/stop").await.0, 200);
    let stopped = second.until("research_task", task("t1", "stopped")).await;
    assert_eq!((&stopped["error"], &stopped["source_count"]), (&Value::Null, &json!(0)));
    assert_eq!(second.until("research_task", task("t2", "failed")).await["error"], "Limite gratuite atteinte.");
    second.until("research_task", task("t3", "done")).await;

    let review = second.until("research_review", |_| true).await;
    assert_eq!(review, json!({"tasks": ["t1", "t2"], "wait_seconds": 45}));
    assert_eq!(act("tasks/t3/retry").await.0, 409); // déjà répondue
    assert_eq!(act("tasks/t2/retry").await.0, 200);
    assert_eq!(second.until("research_review_done", |_| true).await["decision"], "retry");
    assert_eq!(second.until("research_task", task("t2", "done")).await["attempts"], 2);
    assert_eq!(second.until("research_review", |_| true).await["tasks"], json!(["t1"]));
    assert_eq!(act("proceed").await.0, 200);
    assert_eq!(second.until("research_review_done", |_| true).await["decision"], "proceed");
    let done = second.until("complete", |_| true).await;
    let states: HashMap<_, _> = done["research"]["tasks"].as_array().unwrap().iter().map(|t| (t["id"].as_str().unwrap(), t["status"].as_str().unwrap())).collect();
    assert_eq!(states, HashMap::from([("t1", "stopped"), ("t2", "done"), ("t3", "done")]));
    // plan 1, t1 arrêtée pendant l'examen 2, t2 en panne 1 puis 3, t3 3, rapport 1
    assert_eq!(done["research"]["calls"], 11);
}

#[tokio::test]
async fn stopping_keeps_the_answers_already_found() {
    let (s, _, anne) = ready(&["Quel seuil ?", "Question lente"]).await;
    let (mut events, id, _) = start(&s, &anne).await;
    events.until("tool_call", |c| c["task"] == "t2").await;
    assert_eq!(s.post(&anne, &format!("/rag/research/runs/{id}/stop")).await.0, 200);
    let done = events.until("complete", |_| true).await;
    assert_eq!(done["answer"], "Recherche arrêtée avant le rapport. Voici les réponses déjà trouvées.\n\n## Quel seuil ?\n\nRéponse à « Quel seuil ? » [S001].");
    assert_eq!((&done["research"]["sources_cited"], s.fake.lock().unwrap().completed.len()), (&json!(1), 1)); // pas de rapport demandé
}

#[tokio::test]
async fn in_the_background_it_goes_on_without_a_page() {
    let (s, _, anne) = ready(&["Question lente", "Quel seuil ?"]).await;
    let (mut events, id, chat) = start(&s, &anne).await;
    events.until("research_task", task("t1", "running")).await;
    assert_eq!(s.post(&anne, &format!("/rag/research/runs/{id}/background?on=false")).await.1["background"], false);
    assert_eq!(s.post(&anne, &format!("/rag/research/runs/{id}/background?on=true")).await.1["background"], true);
    drop(events);
    tokio::time::sleep(Duration::from_millis(5500)).await;
    assert_eq!(s.get(&anne, &format!("/rag/research/1/runs?chat_id={chat}")).await.1[0]["status"], "running");
    assert_eq!(s.post(&anne, &format!("/rag/research/runs/{id}/tasks/t1/stop")).await.0, 200);
    let mut events = Events::new(s.send(&anne, "GET", &format!("/rag/research/runs/{id}/events"), "", "").await);
    events.until("complete", |_| true).await;
    assert!(!events.seen.iter().any(|(n, _)| n == "research_review")); // personne ne regarde : aucune question posée
}

#[tokio::test]
async fn a_research_nobody_follows_stops() {
    let (s, _, anne) = ready(&["Question lente"]).await;
    let (mut events, id, _) = start(&s, &anne).await;
    events.until("research_task", task("t1", "running")).await;
    drop(events);
    let runs = || async { s.get(&anne, "/rag/research/1/runs").await.1.as_array().unwrap().len() };
    assert_eq!(runs().await, 1); // le temps de recharger la page
    tokio::time::sleep(Duration::from_millis(5500)).await;
    assert_eq!(runs().await, 0);
    let mut events = Events::new(s.send(&anne, "GET", &format!("/rag/research/runs/{id}/events"), "", "").await);
    assert!(events.rest().await.last().unwrap().1["answer"].as_str().unwrap().starts_with("Recherche arrêtée"));
}

#[tokio::test]
async fn failures_are_told_and_cost_no_useless_call() {
    // Plan impossible : rien d'autre n'est tenté.
    let (s, _, anne) = ready(&[]).await;
    s.fake.lock().unwrap().replies = [json!("!Limite gratuite atteinte.")].into();
    let (mut events, ..) = start(&s, &anne).await;
    assert_eq!(events.until("error", |_| true).await["message"], "Limite gratuite atteinte.");
    assert!(events.next().await.is_none() && s.fake.lock().unwrap().asked.is_empty());

    // Rapport impossible : les réponses déjà obtenues ne sont pas perdues.
    s.fake.lock().unwrap().replies = [json!({"sous_questions": [{"question": "Quel seuil ?"}]}), json!("!Service coupé.")].into();
    let (mut events, ..) = start(&s, &anne).await;
    let done = events.until("complete", |_| true).await;
    assert_eq!(done["answer"], "Le rapport n'a pas pu être rédigé : Service coupé. Voici les réponses trouvées pour chaque sous-question.\n\n## Quel seuil ?\n\nRéponse à « Quel seuil ? » [S001].");

    // Aucune réponse trouvée : le rapport n'est pas demandé au modèle. Un plan sans sous-question garde la question d'origine.
    s.fake.lock().unwrap().replies = [json!({"sous_questions": [{"question": "Question vide"}]})].into();
    s.fake.lock().unwrap().completed.clear();
    let (mut events, id, _) = start(&s, &anne).await;
    events.until("research_review", |_| true).await;
    s.post(&anne, &format!("/rag/research/runs/{id}/proceed")).await;
    let done = events.until("complete", |_| true).await;
    assert!(done["answer"].as_str().unwrap().contains("- Question vide Aucune page des documents n'y répond."), "{done}");
    assert_eq!(s.fake.lock().unwrap().completed.len(), 1);

    s.fake.lock().unwrap().replies = [json!({"autre": 1})].into();
    let (mut events, ..) = start(&s, &anne).await;
    assert_eq!(events.until("research_plan", |_| true).await["tasks"][0]["question"], "Que faire ?");

    s.fake.lock().unwrap().documents[0]["pages_done"] = 0.into();
    let bob = s.account("bob");
    assert_eq!(research::start(who(&s, &bob), 1, s.chat(&bob), "Que faire ?".into(), String::new()).await.unwrap_err().status, 409);
}
