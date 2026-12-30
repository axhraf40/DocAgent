//! Pages React construites dans site/dist et incluses dans le programme.
use axum::{Router, extract::Request, http::{StatusCode, header}, response::{IntoResponse, Redirect, Response}, routing::get};
use rust_embed::RustEmbed;

use crate::App;

#[derive(RustEmbed)]
#[folder = "../site/dist"]
#[allow_missing = true]
struct Build;

fn file(name: &str, cache: &'static str) -> Response {
    match Build::get(name) {
        Some(f) => ([(header::CONTENT_TYPE, f.metadata.mimetype().to_string()), (header::CACHE_CONTROL, cache.into())], f.data).into_response(),
        None => (StatusCode::NOT_FOUND, "Fichier introuvable.").into_response(),
    }
}

async fn asset(request: Request) -> Response { file(request.uri().path().trim_start_matches('/'), "public, max-age=31536000, immutable") }

/// Toutes les pages de l'interface partagent le même fichier ; le routeur du navigateur choisit l'écran.
async fn page() -> Response { file("index.html", "no-store") }

pub fn routes() -> Router<App> {
    // Adresses de l'ancien site, gardées pour les liens déjà enregistrés.
    Router::new().route("/", get(page)).route("/w/{*path}", get(page)).route("/assets/{*path}", get(asset))
        .route("/ask", get(|| async { Redirect::to("/w/1") })).route("/history", get(|| async { Redirect::to("/w/1") }))
        .route("/documents", get(|| async { Redirect::to("/w/1/documents") })).route("/compare", get(|| async { Redirect::to("/w/1/compare") }))
}
