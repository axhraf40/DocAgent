//! Pages /login et /signup, cookies et connexion avec Google.
mod outils;
use std::sync::{Arc, Mutex, atomic::{AtomicUsize, Ordering}};

use axum::{Json, Router, http::header, response::IntoResponse, routing::get};
use base64::{Engine, prelude::BASE64_STANDARD};
use docagent_site::{accounts::{User, random_token}, caller::{GUEST_COOKIE, NONCE_COOKIE, SESSION_COOKIE}, db::now, login::GoogleKeys};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use outils::*;
use serde_json::{Value, json};

#[tokio::test]
async fn sign_up_opens_the_requested_page() {
    let site = site().await;
    let mut b = site.browser();
    let r = b.form("/signup", &[("name", "Léa"), ("email", EMAIL), ("password", PASSWORD), ("next", "/w/1/documents")]).await;
    assert_eq!((r.status, r.location()), (303, "/w/1/documents"));
    assert_eq!(b.api("GET", "/auth/me", Value::Null).await.json()["email"], EMAIL);
    assert_eq!(b.get("/login?next=/w/1/compare").await.location(), "/w/1/compare"); // déjà connecté
}

#[tokio::test]
async fn wrong_password_and_unknown_address_give_the_same_answer() {
    let site = site().await;
    site.app.accounts.create("Léa", EMAIL, PASSWORD).unwrap();
    let (known, unknown) = (site.browser().sign_in(EMAIL, "mauvais-mot").await, site.browser().sign_in("max@example.com", PASSWORD).await);
    assert_eq!((known.status, known.alert()), (unknown.status, unknown.alert()));
    assert_eq!(known.alert(), "Adresse ou mot de passe incorrect.");
    assert!(known.cookie(SESSION_COOKIE).is_empty() && !known.text.contains("mauvais-mot"));
    for _ in 0..4 { site.browser().sign_in(EMAIL, "mauvais-mot").await; }
    let locked = site.browser().sign_in(EMAIL, PASSWORD).await;
    assert!(locked.status == 429 && locked.alert().starts_with("Trop d"));
}

#[tokio::test]
async fn attempts_are_limited_by_address() {
    let site = site().await;
    for _ in 0..30 { site.app.accounts.count_address("inconnue").unwrap(); }
    assert_eq!(site.browser().sign_up(EMAIL).await.status, 429);
    // En HTTP simple, l'en-tête d'un proxy est inventé par le visiteur : il ne remet pas le compteur à zéro.
    let r = site.browser().send("POST", "/signup", &[("origin", HTTP), ("x-forwarded-for", "9.9.9.9")], "name=x&email=a%40b.fr&password=12345678").await;
    assert_eq!(r.status, 429);
}

#[tokio::test]
async fn behind_a_proxy_each_visitor_has_its_own_limit() {
    let site = site_with("", true).await;
    for _ in 0..30 { site.app.accounts.count_address("1.1.1.1").unwrap(); }
    let body = "name=x&email=a%40b.fr&password=12345678";
    for (forwarded, status) in [("8.8.8.8, 1.1.1.1", 429), ("1.1.1.1, 8.8.8.8", 303)] { // la dernière adresse vient du proxy
        assert_eq!(site.browser().send("POST", "/signup", &[("origin", "https://localhost"), ("x-forwarded-for", forwarded)], body).await.status, status);
    }
}

// Cookies et sessions

#[tokio::test]
async fn cookies_over_http_and_https() {
    let (plain, safe) = (site().await, site_with("", true).await);
    let text = plain.browser().sign_up(EMAIL).await.cookie(SESSION_COOKIE);
    assert!(text.contains("HttpOnly") && text.contains("SameSite=Lax") && text.contains("Path=/") && !text.contains("Secure"));
    let mut b = safe.browser();
    let text = b.sign_up(EMAIL).await.cookie(&format!("__Host-{SESSION_COOKIE}"));
    assert!(text.contains("HttpOnly") && text.contains("Secure") && !text.contains("Domain"));
    // Sans le préfixe, le même jeton n'est pas lu.
    let token = b.jar.remove(&format!("__Host-{SESSION_COOKIE}")).unwrap();
    b.jar.insert(SESSION_COOKIE.into(), token);
    assert_eq!(b.api("GET", "/auth/me", Value::Null).await.json()["guest"], true);
}

#[tokio::test]
async fn login_renews_the_token_and_closes_the_old_one() {
    let site = site().await;
    let mut b = site.browser();
    b.jar.insert(SESSION_COOKIE.into(), "choisi-par-un-autre".into());
    b.sign_up(EMAIL).await;
    let old = b.jar[SESSION_COOKIE].clone();
    assert!(old != "choisi-par-un-autre" && site.app.accounts.session_user("choisi-par-un-autre", "Firefox").unwrap().is_none());
    b.sign_in(EMAIL, PASSWORD).await;
    assert!(b.jar[SESSION_COOKIE] != old && site.app.accounts.session_user(&old, "Firefox").unwrap().is_none());
    assert_eq!(b.api("GET", "/auth/me", Value::Null).await.json()["email"], EMAIL);
}

// Requêtes hostiles

#[tokio::test]
async fn form_from_another_site_is_refused() {
    let site = site_with(CLIENT_ID, false).await;
    let hostile: [&[(&str, &str)]; 7] = [&[], &[("origin", "https://evil.example")], &[("origin", "http://localhost:8501")], &[("origin", "null")], &[("origin", "https://localhost:3000")],
        &[("sec-fetch-site", "same-site")], &[("authorization", "Bearer x")]]; // un jeton ne dispense du contrôle que dans l'API
    for path in ["/login", "/signup", "/auth/google"] {
        for headers in hostile {
            let r = site.browser().send("POST", path, headers, "name=x&email=a%40b.fr&password=12345678").await;
            assert!(r.status == 403 && r.cookie(SESSION_COOKIE).is_empty(), "{path} {headers:?}");
        }
    }
    assert_eq!(site.browser().send("GET", "/login", &[("host", "evil.example")], "").await.status, 400);
}

#[tokio::test]
async fn next_only_accepts_pages_of_the_site() {
    let site = site().await;
    let user = site.user(EMAIL);
    for bad in ["https://evil.example", "//evil.example", "/\\evil.example", "javascript:alert(1)", "/w/1\r\nX: evil", "/\t/evil.example", "/w//evil.example", "evil.example", "/é", "/login?next=evil", "/api/v1/evil"] {
        let q: String = url::form_urlencoded::byte_serialize(bad.as_bytes()).collect();
        assert!(!site.browser().get(&format!("/login?next={q}")).await.text.contains("evil"), "{bad}");
        assert_eq!(site.signed_in(&user).get(&format!("/login?next={q}")).await.location(), "/", "{bad}");
    }
    for good in ["/w/1", "/w/3/documents?src=d:4&tab=source"] {
        let q: String = url::form_urlencoded::byte_serialize(good.as_bytes()).collect();
        assert_eq!(site.signed_in(&user).get(&format!("/login?next={q}")).await.location(), good);
    }
    let page = site.browser().get("/login?next=/%22%3E%3Cscript%3E").await.text;
    assert!(page.contains("/&quot;&gt;&lt;script&gt;") && !page.contains("\"><script>"));
}

#[tokio::test]
async fn typed_text_is_escaped_and_long_bodies_refused() {
    let site = site().await;
    let bad = "\"><script>alert(1)</script>";
    let r = site.browser().form("/signup", &[("name", bad), ("email", bad), ("password", PASSWORD)]).await;
    assert!(!r.text.contains("<script>alert") && r.text.matches("&quot;&gt;&lt;script&gt;alert(1)").count() == 2 && !r.text.contains(PASSWORD));
    assert_eq!(site.browser().form("/signup", &[("name", &"x".repeat(17_000))]).await.status, 413);
}

#[tokio::test]
async fn pages_have_no_inline_script_and_strict_headers() {
    let site = site_with(CLIENT_ID, false).await;
    for path in ["/login", "/signup"] {
        let r = site.browser().get(path).await;
        assert!(r.text.matches("<script").count() == 1 && r.text.contains("<script src=\"/auth/login.js\"></script>") && !r.text.contains(" on"), "{path}");
        let policy = r.headers["content-security-policy"].to_str().unwrap();
        let scripts = policy.split("script-src").nth(1).unwrap().split(';').next().unwrap();
        assert!(!scripts.contains("unsafe") && policy.contains("frame-ancestors 'none'") && r.headers["cache-control"] == "no-store");
    }
    for (path, kind) in [("/auth/login.css", "text/css"), ("/auth/login.js", "text/javascript"), ("/auth/logo.svg", "image/svg+xml"), ("/auth/icon.svg", "image/svg+xml"), ("/auth/dm-sans-400.woff2", "font/woff2")] {
        assert_eq!(site.browser().get(path).await.headers["content-type"], kind);
    }
}

// Visiteur

/// Mêmes tables que docagent/history.py.
fn chat_tables(site: &Site) {
    site.app.db.connect().unwrap().execute_batch("CREATE TABLE IF NOT EXISTS conversations (id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INTEGER NOT NULL, title TEXT NOT NULL, updated_at REAL NOT NULL);
        CREATE TABLE IF NOT EXISTS transfers (old_user INTEGER PRIMARY KEY, new_user INTEGER NOT NULL);").unwrap();
}
fn talk(site: &Site, user: i64) -> i64 { site.app.db.insert("INSERT INTO conversations (user_id, title, updated_at) VALUES (?, 'Un ?', ?)", (user, now())).unwrap() }
fn owner(site: &Site, chat: i64) -> i64 { site.app.db.one("SELECT user_id FROM conversations WHERE id = ?", [chat], |r| r.get(0)).unwrap().unwrap() }

#[tokio::test]
async fn guest_conversation_follows_the_new_account() {
    let site = site().await;
    chat_tables(&site);
    let mut b = site.browser();
    b.get("/login").await;
    let guest = site.app.accounts.use_guest_question(&b.jar[GUEST_COOKIE]).unwrap().unwrap();
    let chat = talk(&site, guest.id);
    assert_eq!(b.sign_up(EMAIL).await.location(), format!("/w/1/c/{chat}"));
    let me = b.api("GET", "/auth/me", Value::Null).await.json()["id"].as_i64().unwrap();
    assert_eq!(owner(&site, chat), me);
    let to: i64 = site.app.db.one("SELECT new_user FROM transfers WHERE old_user = ?", [guest.id], |r| r.get(0)).unwrap().unwrap();
    assert_eq!(to, me);
    // Une autre personne qui se connecte ensuite dans ce navigateur ne reçoit rien.
    assert_eq!(b.sign_up("max@example.com").await.location(), "/");
    assert_eq!(owner(&site, chat), me);
    // Se connecter ne rend pas de questions gratuites.
    assert_eq!(site.app.accounts.guest_left(&b.jar[GUEST_COOKIE]).unwrap(), 2);
}

#[tokio::test]
async fn a_page_asked_on_purpose_comes_before_the_conversation() {
    let site = site().await;
    chat_tables(&site);
    let mut b = site.browser();
    b.get("/login").await;
    let guest = site.app.accounts.use_guest_question(&b.jar[GUEST_COOKIE]).unwrap().unwrap();
    talk(&site, guest.id);
    let r = b.form("/signup", &[("name", "Léa"), ("email", EMAIL), ("password", PASSWORD), ("next", "/w/1/documents")]).await;
    assert_eq!(r.location(), "/w/1/documents");
}

// Google, avec des jetons signés par nos propres clés

fn key(name: &str) -> Value {
    let all: Value = serde_json::from_str(include_str!("outils/google_keys.json")).unwrap();
    all["keys"].as_array().unwrap().iter().find(|k| k["kid"] == name).unwrap().clone()
}

/// Jeton signé par la clé `signer`, avec un en-tête qui annonce la clé k1.
fn token(signer: &str, claims: &Value) -> String {
    let der = BASE64_STANDARD.decode(key(signer)["der"].as_str().unwrap()).unwrap();
    encode(&Header { kid: Some("k1".into()), ..Header::new(Algorithm::RS256) }, claims, &EncodingKey::from_rsa_der(&der)).unwrap()
}

fn claims(nonce: &str, change: Value) -> Value {
    let mut c = json!({"iss": "https://accounts.google.com", "aud": CLIENT_ID, "exp": now() as i64 + 600, "iat": now() as i64, "nonce": nonce, "email": EMAIL, "email_verified": true, "name": "Léa G."});
    for (k, v) in change.as_object().unwrap() { if v.is_null() { c.as_object_mut().unwrap().remove(k); } else { c[k] = v.clone(); } }
    c
}

/// Faux serveur de clés ; rend le nombre de fois où il a été lu.
async fn google_site(cache: &'static str) -> (Site, Arc<AtomicUsize>) {
    let (site, reads) = (site_with(CLIENT_ID, false).await, Arc::new(AtomicUsize::new(0)));
    let (k1, seen) = (key("k1"), reads.clone());
    let keys = json!({"keys": [{"kid": "k1", "kty": "RSA", "alg": "RS256", "use": "sig", "n": k1["n"], "e": k1["e"]}]});
    let url = listen(Router::new().route("/certs", get(move || async move { seen.fetch_add(1, Ordering::SeqCst); ([(header::CACHE_CONTROL, cache)], Json(keys)).into_response() }))).await;
    *site.app.shared::<GoogleKeys>().url.write().unwrap() = format!("{url}/certs");
    (site, reads)
}

#[tokio::test]
async fn google_sign_in_through_the_page() {
    let (site, reads) = google_site("public, max-age=600, must-revalidate").await;
    let local: User = site.app.accounts.create("Léa", EMAIL, PASSWORD).unwrap();
    let mut b = site.browser();
    let page = b.get("/login?next=/w/1/compare").await;
    let nonce = b.jar[NONCE_COOKIE].clone();
    assert!(page.cookie(NONCE_COOKIE).contains("HttpOnly") && page.text.contains(&format!("data-client=\"{CLIENT_ID}\"")) && page.text.contains(&format!("data-nonce=\"{nonce}\"")));
    let credential = token("k1", &claims(&nonce, json!({})));
    let r = b.form("/auth/google", &[("credential", &credential), ("next", "/w/1/compare")]).await;
    assert_eq!((r.status, r.location()), (303, "/w/1/compare"));
    assert!(r.cookie(NONCE_COOKIE).contains("Max-Age=0"));
    let me = b.api("GET", "/auth/me", Value::Null).await.json();
    assert!(me["auth_provider"] == "google" && me["id"] != local.id); // compte distinct du compte local de même adresse
    // Le même jeton ne sert pas deux fois, ni dans un autre navigateur.
    assert!(b.form("/auth/google", &[("credential", &credential)]).await.alert().contains("expiré"));
    let mut other = site.browser();
    other.get("/login").await;
    assert!(other.form("/auth/google", &[("credential", &credential)]).await.alert().contains("expiré"));
    assert_eq!(reads.load(Ordering::SeqCst), 1); // clés gardées en mémoire
}

#[tokio::test]
async fn forged_or_unsuitable_google_tokens_are_refused() {
    let (site, reads) = google_site("no-cache").await;
    let good = token("k1", &claims("n", json!({})));
    let mut parts: Vec<&str> = good.split('.').collect();
    let other = token("k1", &claims("n", json!({"email": "max@example.com"})));
    parts[1] = other.split('.').nth(1).unwrap();
    let hs = encode(&Header { kid: Some("k1".into()), ..Header::new(Algorithm::HS256) }, &claims("n", json!({})), &EncodingKey::from_secret(key("k1")["n"].as_str().unwrap().as_bytes())).unwrap();
    let past = now() as i64 - 600;
    let identity = "confirmer votre identité";
    let cases = [
        (token("k2", &claims("n", json!({}))), identity), (parts.join("."), identity), (hs, identity), ("abc".into(), identity), (String::new(), identity),
        (token("k1", &claims("n", json!({"aud": "autre"}))), identity), (token("k1", &claims("n", json!({"aud": null}))), identity),
        (token("k1", &claims("n", json!({"iss": "https://autre.example"}))), identity), (token("k1", &claims("n", json!({"iss": null}))), identity),
        (token("k1", &claims("n", json!({"exp": past}))), identity), (token("k1", &claims("n", json!({"exp": null}))), identity),
        (token("k1", &claims("n", json!({"email_verified": "true"}))), identity),
        (token("k1", &claims("autre", json!({}))), "expiré"), (token("k1", &claims("n", json!({"nonce": null}))), "expiré"),
        (token("k1", &claims("n", json!({"email_verified": false}))), "confirmé l"), (token("k1", &claims("n", json!({"email": ""}))), "confirmé l"),
    ];
    for (i, (credential, said)) in cases.iter().enumerate() {
        let mut b = site.browser();
        b.jar.insert(NONCE_COOKIE.into(), "n".into());
        let r = b.form("/auth/google", &[("credential", credential)]).await;
        assert!(r.status == 400 && r.text.contains(&said.replace('\'', "&#39;")) && r.cookie(SESSION_COOKIE).is_empty(), "cas {i} : {} {}", r.status, r.alert());
        site.app.db.run("DELETE FROM login_failures", []).unwrap();
    }
    // Aucun cookie : la connexion n'a pas commencé dans ce navigateur.
    assert!(site.browser().form("/auth/google", &[("credential", &token("k1", &claims("", json!({}))))]).await.alert().contains("expiré"));
    assert!(reads.load(Ordering::SeqCst) > 5); // « no-cache » : les clés sont relues
    let users: i64 = site.app.db.one("SELECT COUNT(*) FROM users", [], |r| r.get(0)).unwrap().unwrap();
    assert_eq!(users, 0);
}

#[tokio::test]
async fn google_unreachable_or_not_configured() {
    let (site, _) = google_site("no-cache").await;
    *site.app.shared::<GoogleKeys>().url.write().unwrap() = "http://127.0.0.1:1/certs".into();
    let r = site.browser().form("/auth/google", &[("credential", &token("k1", &claims("n", json!({}))))]).await;
    assert!(r.status == 503 && r.alert().contains("injoignable"));
    let plain = outils::site().await;
    assert!(!plain.browser().get("/login").await.text.contains("data-client"));
    assert!(plain.browser().form("/auth/google", &[("credential", "x")]).await.alert().contains("configurée"));
}

#[tokio::test]
async fn simultaneous_guesses_do_not_pass_the_limit() {
    let site = Arc::new(site().await);
    site.app.accounts.create("Léa", EMAIL, PASSWORD).unwrap();
    let wrong = Arc::new(Mutex::new(0));
    let tasks: Vec<_> = (0..12).map(|_| { let (s, w) = (site.clone(), wrong.clone()); tokio::spawn(async move { if s.browser().sign_in(EMAIL, &random_token()).await.status == 401 { *w.lock().unwrap() += 1; } }) }).collect();
    for t in tasks { t.await.unwrap(); }
    assert_eq!(*wrong.lock().unwrap(), 5);
}
