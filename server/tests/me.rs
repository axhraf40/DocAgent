//! Compte, préférences et jetons personnels.
mod outils;
use docagent_site::caller::{GUEST_COOKIE, SESSION_COOKIE};
use outils::*;
use serde_json::{Value, json};

const N: Value = Value::Null;

#[tokio::test]
async fn visitor_and_member() {
    let site = site_with(CLIENT_ID, false).await;
    let mut b = site.browser();
    assert_eq!(b.api("GET", "/auth/config", N).await.json(), json!({"mode": "cookie", "google": true, "signup": true}));
    let me = b.api("GET", "/auth/me", N).await.json();
    assert_eq!(me, json!({"id": null, "email": "", "name": "Invité", "is_admin": false, "auth_provider": "guest", "guest": true, "guest_left": 3}));
    b.get("/login").await;
    site.app.accounts.use_guest_question(&b.jar[GUEST_COOKIE]).unwrap();
    let me = b.api("GET", "/auth/me", N).await.json();
    assert!(me["guest_left"] == 2 && me["id"].is_null() && me["email"] == ""); // l'adresse interne du visiteur ne sort pas
    for (method, path) in [("GET", "/auth/tokens"), ("POST", "/auth/tokens"), ("POST", "/auth/password"), ("PATCH", "/me/preferences"), ("PATCH", "/me/profile")] {
        assert_eq!(b.api(method, path, json!({})).await.status, 401, "{path}");
    }
    let admin = site.user(EMAIL);
    let me = site.signed_in(&admin).api("GET", "/auth/me", N).await.json();
    assert!(me["id"] == admin.id && me["is_admin"] == true && me["guest"] == false && me["guest_left"].is_null());
}

#[tokio::test]
async fn sign_out_here_and_everywhere() {
    let site = site().await;
    let user = site.user(EMAIL);
    let (mut a, mut b, mut c) = (site.signed_in(&user), site.signed_in(&user), site.signed_in(&site.user("max@example.com")));
    let stolen = a.clone();
    let r = a.api("POST", "/auth/logout", N).await;
    assert!(r.status == 204 && r.cookie(SESSION_COOKIE).contains("Max-Age=0"));
    assert_eq!(stolen.clone().api("GET", "/auth/me", N).await.json()["guest"], true); // fermée côté serveur aussi
    assert_eq!(b.api("GET", "/auth/me", N).await.json()["guest"], false);
    let mut again = site.signed_in(&user);
    assert_eq!(again.api("POST", "/auth/logout?everywhere=true", N).await.status, 204);
    assert_eq!(b.api("GET", "/auth/me", N).await.json()["guest"], true);
    assert_eq!(c.api("GET", "/auth/me", N).await.json()["guest"], false);
}

#[tokio::test]
async fn changing_the_password_closes_every_session() {
    let site = site().await;
    let user = site.app.accounts.create("Léa", EMAIL, PASSWORD).unwrap();
    let (mut a, mut b) = (site.signed_in(&user), site.signed_in(&user));
    assert_eq!(a.api("POST", "/auth/password", json!({"current_password": "faux", "new_password": "nouveau-mot"})).await.status, 403);
    assert_eq!(a.api("POST", "/auth/password", json!({"current_password": PASSWORD, "new_password": "court"})).await.status, 400);
    assert_eq!(b.api("GET", "/auth/me", N).await.json()["guest"], false);
    assert_eq!(a.api("POST", "/auth/password", json!({"current_password": PASSWORD, "new_password": "nouveau-mot"})).await.status, 204);
    assert_eq!(b.api("GET", "/auth/me", N).await.json()["guest"], true);
    assert!(site.app.accounts.verify(EMAIL, PASSWORD).is_err() && site.app.accounts.verify(EMAIL, "nouveau-mot").is_ok());
}

#[tokio::test]
async fn token_from_creation_to_revocation() {
    let site = site().await;
    let user = site.user(EMAIL);
    let mut b = site.signed_in(&user);
    let r = b.api("POST", "/auth/tokens", json!({"name": " Portable ", "expires_days": 30})).await;
    let made = r.json();
    let secret = made["token"].as_str().unwrap().to_string();
    assert!(r.status == 201 && made["name"] == "Portable" && secret.starts_with(made["prefix"].as_str().unwrap()) && made["last_used_at"].is_null());
    assert!(!made["expires_at"].as_str().unwrap().ends_with('Z')); // l'interface ajoute « Z » elle-même
    let listed = b.api("GET", "/auth/tokens", N).await;
    assert!(listed.json()[0]["id"] == made["id"] && !listed.text.contains(&secret));
    let stored: String = site.app.db.one("SELECT token_hash || prefix || name FROM api_tokens", [], |r| r.get(0)).unwrap().unwrap();
    assert!(!stored.contains(&secret));

    // Un script : pas de cookie, pas d'origine, n'importe quel programme.
    let mut script = site.browser();
    script.agent = "curl/8".into();
    script.bearer = Some(secret);
    assert_eq!(script.api("GET", "/auth/me", N).await.json()["id"], user.id);
    let r = script.send("POST", "/api/v1/workspaces", &[("content-type", "application/json")], json!({"name": "Par script"}).to_string()).await;
    assert_eq!(r.status, 201);
    assert!(b.api("GET", "/auth/tokens", N).await.json()[0]["last_used_at"].is_string());
    // Un jeton volé ne permet pas de prendre le compte.
    for (method, path, body) in [("GET", "/auth/tokens", N), ("POST", "/auth/tokens", json!({"name": "x"})), ("DELETE", "/auth/tokens/1", N),
                                 ("POST", "/auth/password", json!({"new_password": "nouveau-mot"})), ("POST", "/auth/logout?everywhere=true", N)] {
        assert_eq!(script.api(method, path, body).await.status, 403, "{path}");
    }
    assert_eq!(b.api("DELETE", &format!("/auth/tokens/{}", made["id"]), N).await.status, 204);
    assert_eq!(script.api("GET", "/auth/me", N).await.status, 401);
    assert_eq!(b.api("GET", "/auth/tokens", N).await.json()[0]["revoked"], true);
}

#[tokio::test]
async fn a_token_never_borrows_the_cookies() {
    let site = site().await;
    let user = site.user(EMAIL);
    let mut b = site.signed_in(&user);
    let body = json!({"name": "Piège"}).to_string();
    // Un mauvais jeton est refusé même avec une bonne session, sinon il suffirait à contourner le contrôle d'origine.
    for bad in ["Bearer x", "Bearer ", "bearer docagent_faux"] {
        let r = b.send("POST", "/api/v1/workspaces", &[("authorization", bad), ("origin", "https://evil.example"), ("content-type", "application/json")], body.clone()).await;
        assert_eq!(r.status, 401, "{bad}");
    }
    // Un autre type d'en-tête ne dispense de rien.
    for other in ["Basic eDp4", "Bearer", "Token x"] {
        let r = b.send("POST", "/api/v1/workspaces", &[("authorization", other), ("origin", "https://evil.example"), ("content-type", "application/json")], body.clone()).await;
        assert_eq!(r.status, 403, "{other}");
    }
    let count: i64 = site.app.db.one("SELECT COUNT(*) FROM workspaces", [], |r| r.get(0)).unwrap().unwrap();
    assert_eq!(count, 1);
    // Avec un jeton et le cookie de quelqu'un d'autre, le jeton seul décide.
    let secret = b.api("POST", "/auth/tokens", json!({"name": "x"})).await.json()["token"].as_str().unwrap().to_string();
    let mut mixed = site.signed_in(&site.user("max@example.com"));
    mixed.bearer = Some(secret.clone());
    assert_eq!(mixed.api("GET", "/auth/me", N).await.json()["id"], user.id);
    // Un jeton n'est pas une session, et une session n'est pas un jeton.
    let mut swapped = site.browser();
    swapped.jar.insert(SESSION_COOKIE.into(), secret);
    assert_eq!(swapped.api("GET", "/auth/me", N).await.json()["guest"], true);
    let mut swapped = site.browser();
    swapped.bearer = Some(b.jar[SESSION_COOKIE].clone());
    assert_eq!(swapped.api("GET", "/auth/me", N).await.status, 401);
}

#[tokio::test]
async fn tokens_expire_and_belong_to_one_person() {
    let site = site().await;
    let (mut admin, mut max) = (site.signed_in(&site.user(EMAIL)), site.signed_in(&site.user("max@example.com")));
    let made = max.api("POST", "/auth/tokens", json!({"name": "x", "expires_days": 1})).await.json();
    let path = format!("/auth/tokens/{}", made["id"]);
    assert_eq!(admin.api("DELETE", &path, N).await.status, 404);
    assert_eq!(admin.api("GET", "/auth/tokens", N).await.json(), json!([]));
    let mut script = site.browser();
    script.bearer = Some(made["token"].as_str().unwrap().into());
    assert_eq!(script.api("GET", "/auth/me", N).await.json()["is_admin"], false);
    site.app.db.run("UPDATE api_tokens SET expires_at = 1", []).unwrap();
    assert_eq!(script.api("GET", "/auth/me", N).await.status, 401);
    for bad in [json!({"name": " "}), json!({"name": "x", "expires_days": 0}), json!({"name": "x", "expires_days": 9999}), json!({}), json!({"name": 3})] {
        let r = max.api("POST", "/auth/tokens", bad).await;
        assert!(r.status == 422 && r.json()["detail"].is_string());
    }
}

#[tokio::test]
async fn profile_and_preferences() {
    let site = site().await;
    let user = site.user(EMAIL);
    let mut b = site.signed_in(&user);
    assert_eq!(b.api("PATCH", "/me/profile", json!({"name": " Léa  Martin "})).await.json(), json!({"id": user.id, "email": EMAIL, "name": "Léa Martin"}));
    assert_eq!(b.api("PATCH", "/me/profile", json!({"name": " "})).await.status, 400);

    let start = b.api("GET", "/me/preferences", N).await.json();
    assert!(start["ui"]["default_mode"] == "Thorough" && start["ui"]["toasts"] == true && start["notify"]["ingest.done"] == true && start["kinds"].as_array().unwrap().len() == 9);
    let r = b.api("PATCH", "/me/preferences", json!({"notify": {"ingest.done": false}, "ui": {"default_mode": "Quick"}})).await.json();
    assert!(r["notify"]["ingest.done"] == false && r["ui"]["default_mode"] == "Quick" && r["ui"]["toasts"] == true && r["kinds"].is_array());
    b.api("PATCH", "/me/preferences", json!({"ui": {"toasts": false}})).await;
    let kept = b.api("GET", "/me/preferences", N).await.json();
    assert!(kept["notify"]["ingest.done"] == false && kept["ui"]["default_mode"] == "Quick" && kept["ui"]["toasts"] == false);
    for bad in [json!({"autre": {}, "ui": {"inconnu": true}}), json!({"ui": {"toasts": "oui"}}), json!({"ui": {"default_mode": "Rapide"}}), json!({"notify": {"x": true}}), json!({"ui": 3}), json!([1]), json!({"kinds": {"0": true}})] {
        assert_eq!(b.api("PATCH", "/me/preferences", bad.clone()).await.status, 422, "{bad}");
    }
    // Un visiteur lit les valeurs de départ ; les autres comptes ne voient pas ces choix.
    assert_eq!(site.browser().api("GET", "/me/preferences", N).await.json(), start);
    assert_eq!(site.signed_in(&site.user("max@example.com")).api("GET", "/me/preferences", N).await.json(), start);
}
