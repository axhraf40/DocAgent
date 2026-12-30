//! Protections appliquées à toutes les réponses : hôte, origine, politique de contenu, cookie du visiteur.
use axum::{extract::{Request, State}, http::{HeaderMap, HeaderValue, Method, header}, middleware::Next, response::{IntoResponse, Response}};

use crate::{App, accounts::random_token, caller::{GUEST_COOKIE, bearer, cookie, set_cookie}, error::ApiError};

const GOOGLE: &str = "https://accounts.google.com/gsi/";

fn host(headers: &HeaderMap) -> String { headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("").to_lowercase() }

/// Adresse du site vue par le navigateur. L'hôte a déjà été contrôlé par `protect`.
pub fn site(app: &App, headers: &HeaderMap) -> String { format!("{}://{}", if app.config.https { "https" } else { "http" }, host(headers)) }

/// Refuse une requête envoyée depuis un autre site (CSRF).
fn same_origin(headers: &HeaderMap, https: bool) -> bool {
    match headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        Some(origin) if origin != "null" => origin.to_lowercase() == format!("{}://{}", if https { "https" } else { "http" }, host(headers)),
        _ => headers.get("sec-fetch-site").is_some_and(|v| v == "same-origin"),
    }
}

pub fn is_login(path: &str) -> bool { path == "/login" || path == "/signup" || path.starts_with("/auth/") }

fn policy(path: &str) -> String {
    let common = "default-src 'self'; base-uri 'self'; object-src 'none'; frame-ancestors 'none'; form-action 'self'; font-src 'self' data:";
    if is_login(path) {
        format!("{common}; script-src 'self' {GOOGLE}client; style-src 'self' 'unsafe-inline' {GOOGLE}style; frame-src {GOOGLE}; connect-src 'self' {GOOGLE}; img-src 'self' data:")
    } else {
        // Les bibliothèques de l'interface posent des styles sur les éléments ; aucun script en ligne n'est accepté.
        format!("{common}; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self'; worker-src 'self' blob:")
    }
}

pub async fn protect(State(app): State<App>, mut request: Request, next: Next) -> Response {
    let (path, headers) = (request.uri().path().to_string(), request.headers().clone());
    let name = host(&headers);
    let bare = name.rsplit_once(':').map_or(name.as_str(), |(n, port)| if port.bytes().all(|b| b.is_ascii_digit()) { n } else { &name });
    let https = app.config.https;
    // Un autre site ne peut pas ajouter cet en-tête. Les cookies sont retirés : seul le jeton donne un droit.
    let by_token = path.starts_with("/api/") && bearer(&headers).is_some();
    if by_token { request.headers_mut().remove(header::COOKIE); }
    let mut response = if !app.config.allowed_hosts.iter().any(|h| h == bare) {
        ApiError::bad("Adresse du site non autorisée.").into_response()
    } else if !matches!(*request.method(), Method::GET | Method::HEAD) && !by_token && !same_origin(&headers, https) {
        ApiError::forbidden("Cette requête ne vient pas du site.").into_response()
    } else {
        next.run(request).await
    };
    let out = response.headers_mut();
    let mut put = |name: &'static str, value: &str| { if let Ok(v) = HeaderValue::from_str(value) { out.insert(name, v); } };
    put("content-security-policy", &policy(&path));
    put("x-content-type-options", "nosniff");
    put("x-frame-options", "DENY");
    // La fenêtre de Google doit pouvoir répondre, et Google demande l'adresse de la page pour http://localhost.
    put("cross-origin-opener-policy", "same-origin-allow-popups");
    put("referrer-policy", if is_login(&path) { "no-referrer-when-downgrade" } else { "same-origin" });
    put("permissions-policy", "camera=(), microphone=(), geolocation=(), payment=(), usb=()");
    if https { put("strict-transport-security", "max-age=31536000"); }
    if !path.starts_with("/assets/") && !out.contains_key(header::CACHE_CONTROL) { out.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store")); }
    if !path.starts_with("/assets/") && !path.starts_with("/api/") && cookie(&app, &headers, GUEST_COOKIE).is_empty() {
        if let Ok(v) = HeaderValue::from_str(&set_cookie(&app, GUEST_COOKIE, &random_token(), 365 * 86400)) { out.append(header::SET_COOKIE, v); }
    }
    response
}
