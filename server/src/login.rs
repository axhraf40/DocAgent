//! Pages /login et /signup, et connexion avec Google. Le contrôle de l'origine (CSRF) est fait par security.rs.
use std::{net::SocketAddr, sync::RwLock, time::{Duration, Instant}};

use axum::{Router, body::{Body, to_bytes}, extract::{ConnectInfo, Request, State}, http::{HeaderMap, HeaderValue, StatusCode, header}, response::{Html, IntoResponse, Redirect, Response}, routing::{get, post}};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header, jwk::JwkSet};
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
use subtle::ConstantTimeEq;

use crate::{App, accounts::{MIN_PASSWORD, SESSION_DAYS, User, random_token}, caller::{GUEST_COOKIE, NONCE_COOKIE, SESSION_COOKIE, browser, cookie, set_cookie}, error::{ApiError, Result}};

pub const SCHEMA: &str = "";

const MAX_BODY: usize = 16_384;
const EXAMPLE: &str = include_str!("../assets/example.html"); // fiche mémo de la HAS livrée avec l'application, page 3
const LOGO: &str = include_str!("../assets/logo.svg");

pub fn routes() -> Router<App> {
    let mut routes = Router::new().route("/login", get(show).post(login)).route("/signup", get(show).post(signup)).route("/auth/google", post(google));
    let files: [(&str, &str, &[u8]); 7] = [
        ("/auth/login.css", "text/css", include_bytes!("../assets/login.css")), ("/auth/login.js", "text/javascript", include_bytes!("../assets/login.js")),
        ("/auth/logo.svg", "image/svg+xml", LOGO.as_bytes()), ("/auth/icon.svg", "image/svg+xml", include_bytes!("../assets/icon.svg")),
        ("/auth/dm-sans-400.woff2", "font/woff2", include_bytes!("../assets/dm-sans-400.woff2")),
        ("/auth/dm-sans-500.woff2", "font/woff2", include_bytes!("../assets/dm-sans-500.woff2")),
        ("/auth/dm-sans-600.woff2", "font/woff2", include_bytes!("../assets/dm-sans-600.woff2"))];
    for (path, kind, bytes) in files {
        routes = routes.route(path, get(move || async move { ([(header::CONTENT_TYPE, kind), (header::CACHE_CONTROL, "public, max-age=3600")], bytes) }));
    }
    routes
}

/// Page à ouvrir ensuite. Seules celles du site sont acceptées, jamais une adresse extérieure.
fn next_page(value: &str) -> &str {
    let safe = value.starts_with('/') && !value.contains("//") && !value.contains('\\') && value.len() <= 2000 && value.chars().all(|c| c.is_ascii_graphic());
    let loops = ["/login", "/signup", "/auth/", "/api/"].iter().any(|p| value.starts_with(p));
    if safe && !loops { value } else { "/" }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// Champs d'un formulaire ou d'une adresse. Le premier l'emporte si un nom est répété.
struct Form(Vec<(String, String)>);
impl Form {
    fn parse(bytes: &[u8]) -> Self { Form(url::form_urlencoded::parse(bytes).into_owned().collect()) }
    fn get(&self, name: &str) -> &str { self.0.iter().find(|(k, _)| k == name).map_or("", |(_, v)| v) }
}

async fn show(State(app): State<App>, request: Request) -> Result<Response> {
    let form = Form::parse(request.uri().query().unwrap_or("").as_bytes());
    let headers = request.headers();
    if app.accounts.session_user(&cookie(&app, headers, SESSION_COOKIE), browser(headers))?.is_some() {
        return Ok(Redirect::to(next_page(form.get("next"))).into_response());
    }
    // Un lien ne peut pas remplir le nom ni l'adresse à la place de la personne.
    let next = Form(vec![("next".into(), form.get("next").into())]);
    Ok(page(&app, request.uri().path() == "/signup", "", &next, StatusCode::OK))
}

async fn login(State(app): State<App>, request: Request) -> Response {
    submit(app, request, |app, form, _| async move { blocking(move || app.accounts.verify(form.get("email"), form.get("password"))).await }).await
}

async fn signup(State(app): State<App>, request: Request) -> Response {
    submit(app, request, |app, form, _| async move { blocking(move || app.accounts.create(form.get("name"), form.get("email"), form.get("password"))).await }).await
}

async fn google(State(app): State<App>, request: Request) -> Response {
    submit(app, request, |app, form, nonce| async move { google_user(&app, form.get("credential"), &nonce).await }).await
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> { tokio::task::spawn_blocking(f).await? }

/// Adresse IP de la personne. Derrière le proxy HTTPS, c'est celle que le proxy ajoute en dernier.
fn address(app: &App, request: &Request) -> String {
    let forwarded = request.headers().get_all("x-forwarded-for").iter().next_back().and_then(|v| v.to_str().ok()).and_then(|v| v.rsplit(',').next()).map(|v| v.trim().to_string());
    if let Some(ip) = forwarded.filter(|ip| app.config.https && !ip.is_empty()) { return ip; }
    request.extensions().get::<ConnectInfo<SocketAddr>>().map_or("inconnue".into(), |c| c.0.ip().to_string())
}

/// Lit le formulaire, compte l'essai, vérifie, puis ouvre la session ou montre le refus.
async fn submit<F: Future<Output = Result<User>>>(app: App, request: Request, check: impl FnOnce(App, std::sync::Arc<Form>, String) -> F) -> Response {
    let (creating, from, headers) = (request.uri().path() == "/signup", address(&app, &request), request.headers().clone());
    let Ok(body) = to_bytes(request.into_body(), MAX_BODY).await else { return (StatusCode::PAYLOAD_TOO_LARGE, "Requête trop longue.").into_response() };
    let form = std::sync::Arc::new(Form::parse(&body));
    let checked = match app.accounts.count_address(&from) {
        Ok(()) => check(app.clone(), form.clone(), cookie(&app, &headers, NONCE_COOKIE)).await,
        Err(e) => Err(e),
    };
    match checked.and_then(|user| enter(&app, &headers, &user, next_page(form.get("next")))) {
        Ok(response) => response,
        Err(e) => page(&app, creating, &e.message(), &form, e.status),
    }
}

fn add_cookie(response: &mut Response, text: &str) {
    if let Ok(v) = HeaderValue::from_str(text) { response.headers_mut().append(header::SET_COOKIE, v); }
}

/// Ouvre une session neuve, ferme l'ancienne et reprend la conversation commencée sans compte.
fn enter(app: &App, headers: &HeaderMap, user: &User, target: &str) -> Result<Response> {
    app.accounts.close_session(&cookie(app, headers, SESSION_COOKIE))?;
    let guest = app.accounts.release_guest(&cookie(app, headers, GUEST_COOKIE))?;
    let moved = match guest { Some(guest) => transfer(app, guest, user.id)?, None => None };
    // Une page demandée exprès, par exemple Documents, reste prioritaire sur la conversation.
    let anywhere = target == "/" || target == "/w/1" || target.starts_with("/w/1/c/");
    let target = match moved { Some(id) if anywhere => format!("/w/1/c/{id}"), _ => target.to_string() };
    let mut response = Redirect::to(&target).into_response();
    add_cookie(&mut response, &set_cookie(app, SESSION_COOKIE, &app.accounts.open_session(user, browser(headers))?, SESSION_DAYS * 86400));
    add_cookie(&mut response, &set_cookie(app, NONCE_COOKIE, "", 0));
    Ok(response)
}

/// Donne au compte les conversations du visiteur et rend la dernière. Les tables sont déclarées par chat.rs.
/// Une réponse encore en cours s'enregistrera aussi dans le compte, grâce à la table transfers.
fn transfer(app: &App, guest: i64, user: i64) -> Result<Option<i64>> {
    app.db.transaction(|t| {
        let exists = |name: &str| t.query_row("SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?)", [name], |r| r.get::<_, bool>(0));
        if exists("transfers")? { t.execute("INSERT OR REPLACE INTO transfers (old_user, new_user) VALUES (?, ?)", [guest, user])?; }
        if !exists("conversations")? { return Ok(None); }
        let last = t.query_row("SELECT id FROM conversations WHERE user_id = ? ORDER BY updated_at DESC, id DESC LIMIT 1", [guest], |r| r.get(0)).optional()?;
        t.execute("UPDATE conversations SET user_id = ? WHERE user_id = ?", params![user, guest])?;
        Ok(last)
    })
}

// Google

/// Clés publiques avec lesquelles Google signe ses jetons, gardées le temps qu'il indique. Les tests remplacent `url`.
pub struct GoogleKeys { pub url: RwLock<String>, cache: tokio::sync::Mutex<Option<(Instant, JwkSet)>> }
impl Default for GoogleKeys {
    fn default() -> Self { Self { url: RwLock::new("https://www.googleapis.com/oauth2/v3/certs".into()), cache: Default::default() } }
}

impl GoogleKeys {
    async fn current(&self) -> anyhow::Result<JwkSet> {
        let mut cache = self.cache.lock().await;
        if let Some((until, keys)) = &*cache && Instant::now() < *until { return Ok(keys.clone()); }
        let url = self.url.read().unwrap_or_else(|e| e.into_inner()).clone();
        let response = reqwest::Client::builder().timeout(Duration::from_secs(10)).build()?.get(url).send().await?.error_for_status()?;
        let seconds = response.headers().get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(',').find_map(|p| p.trim().strip_prefix("max-age=")?.parse::<u64>().ok())).unwrap_or(0).min(86400);
        let keys: JwkSet = response.json().await?;
        *cache = Some((Instant::now() + Duration::from_secs(seconds), keys.clone()));
        Ok(keys)
    }
}

#[derive(Deserialize)]
struct Claims { #[serde(default)] nonce: String, #[serde(default)] email: String, #[serde(default)] email_verified: bool, #[serde(default)] name: String }

/// Vérifie le jeton de Google : signature, destinataire, émetteur, durée, navigateur d'origine et adresse.
async fn google_user(app: &App, credential: &str, nonce: &str) -> Result<User> {
    let client = app.config.google_client_id.trim();
    if client.is_empty() { return Err(ApiError::bad("La connexion avec Google n'est pas configurée.")); }
    let refused = || ApiError::bad("Google n'a pas pu confirmer votre identité. Réessayez.");
    let kid = decode_header(credential).ok().and_then(|h| h.kid).ok_or_else(refused)?;
    let keys = app.shared::<GoogleKeys>().current().await.map_err(|e| {
        tracing::warn!("clés de Google : {e}");
        ApiError::new(503, "Google est injoignable. Réessayez, ou utilisez votre adresse e-mail.")
    })?;
    let key = keys.find(&kid).and_then(|k| DecodingKey::from_jwk(k).ok()).ok_or_else(refused)?;
    let mut rules = Validation::new(Algorithm::RS256);
    rules.leeway = 10;
    rules.set_audience(&[client]);
    rules.set_issuer(&["https://accounts.google.com", "accounts.google.com"]);
    rules.set_required_spec_claims(&["exp", "aud", "iss"]);
    let claims = decode::<Claims>(credential, &key, &rules).map_err(|e| { tracing::warn!("jeton Google refusé : {:?}", e.kind()); refused() })?.claims;
    if nonce.is_empty() || !bool::from(claims.nonce.as_bytes().ct_eq(nonce.as_bytes())) { return Err(ApiError::bad("Cette connexion Google a expiré. Réessayez.")); }
    if !claims.email_verified || claims.email.is_empty() { return Err(ApiError::bad("Google n'a pas confirmé l'adresse de ce compte. Choisissez-en un autre.")); }
    app.accounts.google(&claims.email, &claims.name)
}

// Page

fn reason(target: &str) -> &'static str {
    match target.split(['/', '?']).nth(3).unwrap_or("") {
        "documents" => "Connectez-vous pour ajouter vos documents.",
        "compare" => "Connectez-vous pour comparer les deux approches.",
        "settings" => "Connectez-vous pour régler votre compte.",
        _ => "Interrogez vos documents de santé et retrouvez la page d'où vient chaque réponse.",
    }
}

fn page(app: &App, creating: bool, error: &str, form: &Form, status: StatusCode) -> Response {
    let (target, client, nonce) = (next_page(form.get("next")), app.config.google_client_id.trim(), random_token());
    let title = if creating { "Créer un compte" } else { "Se connecter" };
    let hidden = format!(r#"<input type="hidden" name="next" value="{}">"#, escape(target));
    let alert = if error.is_empty() { String::new() } else { format!(r#"<p class="error" role="alert">{}</p>"#, escape(error)) };
    let google = if client.is_empty() { String::new() } else { format!(r#"
      <div class="google" data-client="{}" data-nonce="{nonce}"></div>
      <form id="google" method="post" action="/auth/google" hidden><input type="hidden" name="credential">{hidden}</form>
      <div class="or">ou avec une adresse e-mail</div>"#, escape(client)) };
    let name = if creating { format!(r#"
        <label>Nom<input name="name" autocomplete="name" maxlength="80" required value="{}"></label>"#, escape(form.get("name"))) } else { String::new() };
    let (action, password, rules, hint, question, other, label) = if creating {
        ("/signup", format!("Mot de passe, {MIN_PASSWORD} caractères au moins"), format!(r#"autocomplete="new-password" minlength="{MIN_PASSWORD}""#),
         "<p class=\"hint\">Gardez-le bien : DocAgent n'envoie pas d'e-mail et ne peut pas le retrouver.</p>", "Vous avez déjà un compte ?", "/login", "Se connecter")
    } else {
        ("/login", "Mot de passe".into(), r#"autocomplete="current-password""#.into(), "", "Pas encore de compte ?", "/signup", "Créer un compte")
    };
    let suffix = if target == "/" { String::new() } else { format!("?next={}", url::form_urlencoded::byte_serialize(target.as_bytes()).collect::<String>()) };
    let html = format!(r#"<!doctype html>
<html lang="fr">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}, DocAgent</title>
<link rel="icon" href="/auth/icon.svg" type="image/svg+xml">
<link rel="stylesheet" href="/auth/login.css">
<script src="/auth/login.js"></script>
</head>
<body>
<header><a class="logo" href="/">{LOGO}</a><a href="/">Continuer sans compte</a></header>
<main>
  <section class="form">
    <div>
      <h1>{title}</h1>
      <p class="intro">{}</p>{alert}{google}
      <form method="post" action="{action}">{hidden}{name}
        <label>Adresse e-mail<input name="email" type="email" autocomplete="username" maxlength="254" required value="{}"></label>
        <label>{password}<input name="password" type="password" maxlength="128" required {rules}></label>{hint}
        <button>{}</button>
      </form>
      <p class="switch">{question} <a href="{other}{suffix}">{label}</a></p>
    </div>
  </section>
  <section class="example" aria-label="Exemple de réponse"><div>
{EXAMPLE}  </div></section>
</main>
</body>
</html>"#, reason(target), escape(form.get("email")), if creating { "Créer le compte" } else { "Se connecter" });
    let mut response = (status, [(header::CACHE_CONTROL, "no-store")], Html(Body::from(html))).into_response();
    if !client.is_empty() { add_cookie(&mut response, &set_cookie(app, NONCE_COOKIE, &nonce, 3600)); }
    response
}
