//! Refus montrés à l'utilisateur, au format attendu par l'interface : {"detail": ...}.
use axum::{Json, http::StatusCode, response::{IntoResponse, Response}};
use serde_json::{Value, json};

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub detail: Value,
}

pub type Result<T, E = ApiError> = std::result::Result<T, E>;

impl ApiError {
    pub fn new(status: u16, detail: impl Into<Value>) -> Self {
        Self { status: StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR), detail: detail.into() }
    }
    pub fn bad(detail: impl Into<Value>) -> Self { Self::new(400, detail) }
    pub fn forbidden(detail: impl Into<Value>) -> Self { Self::new(403, detail) }
    pub fn missing(detail: impl Into<Value>) -> Self { Self::new(404, detail) }
    /// Texte du refus, pour l'afficher ailleurs que dans une réponse JSON.
    pub fn message(&self) -> String { self.detail.as_str().map_or_else(|| self.detail.to_string(), String::from) }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "detail": self.detail }))).into_response()
    }
}

/// Panne inattendue : le détail va dans le journal, jamais à l'écran.
fn internal(e: impl std::fmt::Display) -> ApiError {
    tracing::error!("{e}");
    ApiError::new(500, "Une erreur est survenue. Réessayez.")
}

impl From<rusqlite::Error> for ApiError { fn from(e: rusqlite::Error) -> Self { internal(e) } }
impl From<serde_json::Error> for ApiError { fn from(e: serde_json::Error) -> Self { internal(e) } }
impl From<tokio::task::JoinError> for ApiError { fn from(e: tokio::task::JoinError) -> Self { internal(e) } }
