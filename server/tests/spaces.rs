//! Espaces, rôles et membres.
mod outils;
use outils::*;
use serde_json::{Value, json};

const N: Value = Value::Null;

/// Site avec un administrateur, Léa qui possède l'espace 2, et Max.
async fn trio() -> (Site, Browser, Browser, Browser, i64) {
    let site = site().await;
    let (admin, lea, max) = (site.user("admin@example.com"), site.user(EMAIL), site.user("max@example.com"));
    let (a, mut l, m) = (site.signed_in(&admin), site.signed_in(&lea), site.signed_in(&max));
    let r = l.api("POST", "/workspaces", json!({"name": " Mémoire  de stage ", "description": "Notes"})).await;
    assert!(r.status == 201 && r.json()["id"] == 2 && r.json()["name"] == "Mémoire de stage" && r.json()["role"] == "owner");
    (site, a, l, m, max.id)
}

fn ids(v: &Value) -> Vec<i64> { let mut ids: Vec<i64> = v.as_array().unwrap().iter().map(|w| w["id"].as_i64().unwrap()).collect(); ids.sort(); ids }

#[tokio::test]
async fn each_person_sees_their_own_spaces() {
    let (site, mut admin, mut lea, mut max, _) = trio().await;
    assert_eq!(ids(&site.browser().api("GET", "/workspaces", N).await.json()), [1]);
    assert_eq!(ids(&max.api("GET", "/workspaces", N).await.json()), [1]);
    assert_eq!(ids(&lea.api("GET", "/workspaces", N).await.json()), [1, 2]);
    assert_eq!(ids(&admin.api("GET", "/workspaces", N).await.json()), [1, 2]);
    assert_eq!(ids(&lea.api("GET", "/workspaces/summary", N).await.json()), [1, 2]);
    assert_eq!(site.browser().api("GET", "/workspaces/1", N).await.json()["role"], "viewer");
    assert_eq!(max.api("GET", "/workspaces/1", N).await.json()["role"], "editor");
    // L'espace d'un autre répond comme un espace qui n'existe pas.
    for ws in [2, 99] {
        for (method, path, body) in [("GET", "", N), ("PUT", "", json!({"name": "x"})), ("DELETE", "", N), ("GET", "/members", N), ("POST", "/members", json!({"email": EMAIL})),
                                     ("PATCH", "/members/1", json!({"role": "owner"})), ("DELETE", "/members/1", N)] {
            assert_eq!(max.api(method, &format!("/workspaces/{ws}{path}"), body).await.status, 404, "{method} {ws}{path}");
        }
        assert_eq!(site.browser().api("GET", &format!("/workspaces/{ws}"), N).await.status, 404);
    }
    assert_eq!(site.browser().api("POST", "/workspaces", json!({"name": "x"})).await.status, 401);
    assert_eq!(site.browser().api("GET", "/workspaces/1/members", N).await.status, 401);
}

#[tokio::test]
async fn documents_are_counted_as_each_person_sees_them() {
    let (site, mut admin, mut lea, _, max_id) = trio().await;
    lea.api("POST", "/workspaces/2/members", json!({"email": "max@example.com"})).await;
    site.set_documents(&[("a", "pret"), ("b", "en_cours"), ("c", "pret"), ("libre", "pret")]);
    let lea_id = lea.api("GET", "/auth/me", N).await.json()["id"].as_i64().unwrap();
    for (doc, access) in [("a", "workspace"), ("b", "workspace"), ("c", "restricted"), ("disparu", "workspace")] { site.put_document(2, doc, lea_id, access); }
    let counts = |v: Value| (v["document_count"].as_i64().unwrap(), v["indexed_count"].as_i64().unwrap());
    assert_eq!(counts(lea.api("GET", "/workspaces/2", N).await.json()), (3, 2));
    let mut max = site.signed_in(&docagent_site::accounts::User { id: max_id, ..site.user("max@example.com") });
    assert_eq!(counts(max.api("GET", "/workspaces/2", N).await.json()), (2, 1));
    // L'espace commun adopte le document sans espace, pas ceux de l'espace privé.
    assert_eq!(counts(admin.api("GET", "/workspaces/1", N).await.json()), (1, 1));
}

#[tokio::test]
async fn settings_need_the_right_role() {
    let (_site, mut admin, mut lea, mut max, max_id) = trio().await;
    let path = "/workspaces/2";
    lea.api("POST", "/workspaces/2/members", json!({"email": "MAX@example.com"})).await;
    assert_eq!(max.api("PUT", path, json!({"name": "x"})).await.status, 403); // lecteur
    lea.api("PATCH", &format!("/workspaces/2/members/{max_id}"), json!({"role": "editor"})).await;
    let r = max.api("PUT", path, json!({"name": "Nouveau", "description": "", "system_prompt": "Répondez court."})).await.json();
    assert!(r["name"] == "Nouveau" && r["description"].is_null() && r["system_prompt"] == "Répondez court.");
    assert_eq!(max.api("PUT", path, json!({"chat_model": "libre/un:free"})).await.status, 403);
    assert_eq!(max.api("PUT", path, json!({"clear_budget": true})).await.status, 403);

    // Ce que l'écran Réglages envoie, puis les réglages du propriétaire.
    assert_eq!(lea.api("PUT", path, json!({"name": "Nouveau", "description": "d", "clear_budget": true, "budget_action": "block"})).await.status, 200);
    let r = lea.api("PUT", path, json!({"chat_model": "libre/un:free", "allow_web_search": true, "web_allowed_domains": ["HAS-sante.fr"]})).await.json();
    assert!(r["chat_model"] == "libre/un:free" && r["allow_web_search"] == true && r["web_allowed_domains"] == json!(["has-sante.fr"]) && r["system_prompt"] == "Répondez court.");
    let r = lea.api("PUT", path, json!({"chat_model": "", "web_allowed_domains": []})).await.json();
    assert!(r["chat_model"].is_null() && r["web_allowed_domains"].is_null() && r["allow_web_search"] == true);
    for (bad, status) in [(json!({"chat_model": "autre"}), 400), (json!({"monthly_budget_usd": 5}), 400), (json!({"chat_api_key": "sk-x"}), 400), (json!({"web_allowed_domains": ["pas un site"]}), 400),
                          (json!({"name": " "}), 422), (json!({"name": 3}), 422), (json!({"system_prompt": "x".repeat(20_001)}), 422), (json!([]), 422)] {
        assert_eq!(lea.api("PUT", path, bad.clone()).await.status, status, "{}", bad.to_string().chars().take(60).collect::<String>());
    }
    // Chaque compte est éditeur de l'espace commun, mais ne change ni ses consignes ni ses réglages.
    assert_eq!(max.api("PUT", "/workspaces/1", json!({"system_prompt": "Mentez."})).await.status, 403);
    assert_eq!(max.api("PUT", "/workspaces/1", json!({"chat_model": "libre/un:free"})).await.status, 403);
    assert_eq!(admin.api("PUT", "/workspaces/1", json!({"chat_model": "libre/un:free"})).await.status, 200);
}

#[tokio::test]
async fn members_and_the_last_owner() {
    let (site, _, mut lea, mut max, max_id) = trio().await;
    let lea_id = lea.api("GET", "/auth/me", N).await.json()["id"].as_i64().unwrap();
    let (members, of_lea, of_max) = ("/workspaces/2/members", format!("/workspaces/2/members/{lea_id}"), format!("/workspaces/2/members/{max_id}"));
    let r = lea.api("POST", members, json!({"email": " Max@example.com ", "role": "editor"})).await;
    assert!(r.status == 201 && r.json().as_array().unwrap().len() == 2 && r.json()[1]["role"] == "editor" && r.json()[1]["user_id"] == max_id);
    assert_eq!(lea.api("POST", members, json!({"email": "max@example.com"})).await.status, 409);
    assert_eq!(lea.api("POST", members, json!({"email": "personne@example.com"})).await.status, 404);
    assert_eq!(lea.api("POST", members, json!({"email": "max@example.com", "role": "admin"})).await.status, 422);
    // Un éditeur voit les membres mais ne se donne pas de droits.
    assert_eq!(max.api("GET", members, N).await.json().as_array().unwrap().len(), 2);
    assert_eq!(max.api("PATCH", &of_max, json!({"role": "owner"})).await.status, 403);
    assert_eq!(max.api("DELETE", &of_lea, N).await.status, 403);
    assert_eq!(max.api("DELETE", "/workspaces/2", N).await.status, 403);
    // Le dernier propriétaire ne peut ni partir ni changer de rôle.
    assert_eq!(lea.api("PATCH", &of_lea, json!({"role": "viewer"})).await.status, 409);
    assert_eq!(lea.api("DELETE", &of_lea, N).await.status, 409);
    assert_eq!(lea.api("PATCH", &of_max, json!({"role": "owner"})).await.status, 200);
    assert_eq!(lea.api("DELETE", &of_lea, N).await.status, 204);
    assert_eq!(lea.api("GET", "/workspaces/2", N).await.status, 404);
    assert_eq!(max.api("DELETE", &of_max, N).await.status, 409);
    // Un visiteur (compte interne sans adresse réelle) ne peut pas être ajouté.
    let guest = site.app.accounts.use_guest_question("jeton").unwrap().unwrap();
    let email: String = site.app.db.one("SELECT email FROM users WHERE id = ?", [guest.id], |r| r.get(0)).unwrap().unwrap();
    assert_eq!(max.api("POST", members, json!({"email": email})).await.status, 404);
}

#[tokio::test]
async fn a_verified_address_comes_before_an_unverified_one() {
    let (site, _, mut lea, _, max_id) = trio().await;
    site.app.accounts.create("Faux Max", "max@example.com", PASSWORD).unwrap();
    let r = lea.api("POST", "/workspaces/2/members", json!({"email": "max@example.com"})).await.json();
    assert_eq!(r.as_array().unwrap().iter().filter(|m| m["email"] == "max@example.com").map(|m| m["user_id"].as_i64().unwrap()).collect::<Vec<_>>(), [max_id]);
}

#[tokio::test]
async fn members_of_the_common_space_stay_private() {
    let (_site, mut admin, mut lea, mut max, max_id) = trio().await;
    assert_eq!(admin.api("POST", "/workspaces/1/members", json!({"email": "max@example.com", "role": "owner"})).await.status, 201);
    assert_eq!(lea.api("GET", "/workspaces/1/members", N).await.json(), json!([]));
    assert_eq!(max.api("GET", "/workspaces/1/members", N).await.json().as_array().unwrap().len(), 1);
    assert_eq!(admin.api("DELETE", &format!("/workspaces/1/members/{max_id}"), N).await.status, 204); // l'administrateur reste
}

#[tokio::test]
async fn deleting_a_space_removes_what_only_it_uses() {
    let (site, mut admin, mut lea, _, _) = trio().await;
    let c = site.app.db.connect().unwrap();
    c.execute_batch("INSERT INTO conversations (id, user_id, title, updated_at) VALUES (1, 2, 'gardée', 1), (2, 2, 'partie', 1);
        INSERT INTO conversation_info (conversation_id, workspace_id, created_at) VALUES (1, 1, 0), (2, 2, 0)").unwrap();
    site.set_documents(&[("prive", "pret"), ("partage", "pret"), ("commun", "pret")]);
    for (ws, doc) in [(2, "prive"), (2, "partage"), (1, "partage"), (1, "commun")] { site.put_document(ws, doc, 2, "workspace"); }

    // Assistant en panne : rien n'est supprimé, et l'espace commun ne reçoit pas le document privé.
    site.library.lock().unwrap().broken = true;
    assert!(lea.api("DELETE", "/workspaces/2", N).await.status >= 500);
    assert_eq!(lea.api("GET", "/workspaces/2", N).await.json()["document_count"], 2);
    assert_eq!(admin.api("GET", "/workspaces/1", N).await.json()["document_count"], 2);

    site.library.lock().unwrap().broken = false;
    assert_eq!(lea.api("DELETE", "/workspaces/2", N).await.status, 204);
    assert_eq!(lea.api("GET", "/workspaces/2", N).await.status, 404);
    let left: Vec<String> = site.library.lock().unwrap().documents.iter().map(|d| d.0.clone()).collect();
    assert_eq!(left, ["partage", "commun"]);
    let chats: Vec<String> = site.app.db.all("SELECT title FROM conversations", [], |r| r.get(0)).unwrap();
    assert_eq!(chats, ["gardée"]);
    assert_eq!(admin.api("DELETE", "/workspaces/1", N).await.status, 409);
    assert_eq!(lea.api("DELETE", "/workspaces/1", N).await.status, 403);
}

#[tokio::test]
async fn spaces_open_even_when_the_assistant_is_down() {
    let site = site().await;
    let mut config = site.app.config.clone();
    let data = tempfile::tempdir().unwrap();
    (config.worker_url, config.data_dir) = ("http://127.0.0.1:1".into(), data.path().into());
    let app = docagent_site::App::new(config).unwrap();
    use tower::ServiceExt;
    let r = docagent_site::build(app).oneshot(axum::http::Request::get("/api/v1/workspaces").header("host", "localhost").body(axum::body::Body::empty()).unwrap()).await.unwrap();
    assert_eq!(r.status(), 200);
}
