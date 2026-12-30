mod skills_common;
use serde_json::json;
use skills_common::Site;

#[tokio::test]
async fn saved_prompts_stay_private() {
    let site = Site::new().await;
    let (admin, lea, tom) = (site.person("admin"), site.person("lea"), site.person("tom"));
    let ws = site.space(&[(&lea, "viewer"), (&tom, "owner")]);
    let path = format!("/rag/chat/{ws}/prompts");
    let (status, p) = site.call(&lea, "POST", &path, json!({"text": " Quelle dose d'amoxicilline ? ", "title": "Dose"})).await;
    assert_eq!((status, &p["text"], &p["all_workspaces"], &p["last_used_at"]), (201, &json!("Quelle dose d'amoxicilline ?"), &json!(false), &json!(null)));
    let one = format!("{path}/{}", p["id"]);
    // Même texte, à la casse et à la ponctuation près : pas de doublon.
    let (status, again) = site.call(&lea, "POST", &path, json!({"text": "quelle dose d’amoxicilline"})).await;
    assert_eq!((status, &again["id"]), (200, &p["id"]));
    for other in [&tom, &admin] {
        assert_eq!(site.get(other, &path).await.1["saved"], json!([]));
        assert_eq!(site.call(other, "PATCH", &one, json!({"text": "x"})).await.0, 404);
        assert_eq!(site.call(other, "POST", &format!("{one}/use"), json!(null)).await.0, 404);
        assert_eq!(site.call(other, "DELETE", &one, json!(null)).await.0, 404);
    }
    assert_eq!(site.call(&lea, "POST", &format!("{one}/use"), json!(null)).await.1["use_count"], 1);
    // Proposée seulement dans son espace, puis partout.
    assert_eq!(site.get(&lea, "/rag/chat/1/prompts").await.1["saved"], json!([]));
    let (_, p) = site.call(&lea, "PATCH", &one, json!({"all_workspaces": true, "title": ""})).await;
    assert_eq!((&p["all_workspaces"], &p["title"]), (&json!(true), &json!(null)));
    assert_eq!(site.get(&lea, "/rag/chat/1/prompts").await.1["saved"].as_array().unwrap().len(), 1);
    assert_eq!(site.call(&lea, "POST", &path, json!({"text": "  "})).await.0, 422);
    assert_eq!(site.call(&lea, "POST", &path, json!({"text": "é".repeat(4001)})).await.0, 422);
    assert_eq!(site.call(&lea, "DELETE", &one, json!(null)).await.0, 204);
    assert_eq!(site.raw(None, "GET", "/rag/chat/1/prompts", "application/json", vec![]).await.0, 401);
    let stranger = site.person("nina");
    assert_eq!(site.get(&stranger, &path).await.0, 404);
}

#[tokio::test]
async fn frequent_questions_are_counted_without_a_model() {
    let site = Site::new().await;
    let (_admin, lea, tom) = (site.person("admin"), site.person("lea"), site.person("tom"));
    let ws = site.space(&[(&lea, "editor"), (&tom, "editor")]);
    let chat = site.chat(&lea, ws);
    let first = site.turn(chat, "Quelle est la dose d'amoxicilline chez l'enfant ?");
    site.turn(chat, "dose amoxicilline enfants");
    // Des questions proches, mais différentes.
    for q in ["Quelle est la dose d'amoxicilline chez l'adulte ?", "Traitement de l'hépatite B", "Traitement de l'hépatite C", "10 mg pendant 5 jours", "5 mg pendant 10 jours", "Bonjour", "Bonjour",
              "Définis l'asthme sévère", "Dose de paracétamol 2023", "Dose de paracétamol 2024"] { site.turn(chat, q); }
    // Ni les questions d'un autre, ni celles d'un autre espace.
    site.turn(site.chat(&tom, ws), "Définis l'asthme sévère");
    site.turn(site.chat(&lea, 1), "Définis l'asthme sévère");
    let path = format!("/rag/chat/{ws}/prompts");
    let (_, out) = site.get(&lea, &path).await;
    let often = out["frequent"].as_array().unwrap();
    assert_eq!(often.len(), 1, "{often:?}");
    assert_eq!((&often[0]["id"], &often[0]["count"], &often[0]["variants"], &often[0]["saved"]), (&json!(first), &json!(2), &json!(2), &json!(false)));
    assert_eq!(out["pending"], 0);
    assert_eq!(site.get(&lea, &format!("{path}?frequent=false")).await.1["frequent"], json!([]));
    assert_eq!(site.call(&tom, "POST", &format!("{path}/frequent/{first}/forget"), json!(null)).await.0, 404);
    assert_eq!(site.call(&lea, "POST", &format!("{path}/frequent/{first}/forget"), json!(null)).await.1["forgotten"], 2);
    assert_eq!(site.get(&lea, &path).await.1["frequent"], json!([]));
    // Posée à nouveau deux fois, elle revient.
    site.turn(chat, "Dose d'amoxicilline enfant");
    assert_eq!(site.get(&lea, &path).await.1["frequent"], json!([]));
    site.turn(chat, "Dose d'amoxicilline enfant ?");
    assert_eq!(site.get(&lea, &path).await.1["frequent"][0]["count"], 2);
    assert_eq!(site.calls.load(std::sync::atomic::Ordering::SeqCst), 0);
}
