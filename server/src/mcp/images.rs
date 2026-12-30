//! Images rendues par un outil : contrôlées, rangées dans data/tool-images, puis montrées à la seule personne qui a fait l'appel.
use std::path::PathBuf;

use axum::{body::Body, extract::Path, http::header, response::Response};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

use crate::{App, caller::{Member, Role}, error::{ApiError, Result}};

pub const MAX_IMAGES: usize = 4;
pub const MAX_IMAGE: usize = 8 * 1024 * 1024;

/// Vrai format d'après les premiers octets : (type, extension). Un SVG, qui peut contenir un script, n'est jamais accepté.
fn format_of(data: &[u8]) -> Option<(&'static str, &'static str)> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") { return Some(("image/png", "png")); }
    if data.starts_with(b"\xff\xd8\xff") { return Some(("image/jpeg", "jpg")); }
    if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") { return Some(("image/gif", "gif")); }
    (data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP")).then_some(("image/webp", "webp"))
}

/// Octets d'un contenu MCP de type « image », ou la raison du refus.
pub fn decode(content: &Value) -> Result<Vec<u8>, &'static str> {
    if !["image/png", "image/jpeg", "image/jpg", "image/webp", "image/gif"].contains(&content["mimeType"].as_str().unwrap_or("").to_lowercase().as_str()) { return Err("format non accepté"); }
    let text = content["data"].as_str().unwrap_or("");
    if text.len() > MAX_IMAGE.div_ceil(3) * 4 { return Err("trop lourde"); }
    let data = STANDARD.decode(text).map_err(|_| "illisible")?;
    if data.len() > MAX_IMAGE { return Err("trop lourde"); }
    if format_of(&data).is_some() { Ok(data) } else { Err("format non accepté") }
}

/// Le nom vient du numéro de l'appel, jamais de l'outil.
fn file(app: &App, call: i64, n: usize) -> PathBuf { app.config.data_dir.join("tool-images").join(format!("{call}-{n}")) }

/// Enregistre les images d'un appel et rend leur description pour la page.
pub async fn save(app: &App, ws: i64, call: i64, images: &[Vec<u8>]) -> std::io::Result<Vec<Value>> {
    let mut out = vec![];
    for (n, data) in (1..).zip(images) {
        let path = file(app, call, n);
        if let Some(folder) = path.parent() { tokio::fs::create_dir_all(folder).await?; }
        tokio::fs::write(path, data).await?;
        out.push(json!({"url": format!("/api/v1/workspaces/{ws}/mcp/calls/{call}/images/{n}"), "type": format_of(data).map(|f| f.0), "size": data.len()}));
    }
    Ok(out)
}

pub async fn show(who: Member, Path((ws, call, n)): Path<(i64, i64, usize)>) -> Result<Response> {
    who.require(ws, Role::Viewer)?;
    let missing = || ApiError::missing("Image introuvable.");
    who.app.db.one("SELECT 1 FROM mcp_calls WHERE id = ? AND workspace_id = ? AND user_id = ?", [call, ws, who.user.id], |_| Ok(()))?.ok_or_else(missing)?;
    let data = tokio::fs::read(file(&who.app, call, n)).await.map_err(|_| missing())?;
    let (kind, extension) = format_of(&data).ok_or_else(missing)?;
    Response::builder().header(header::CONTENT_TYPE, kind).header(header::CACHE_CONTROL, "private, max-age=300")
        .header(header::CONTENT_DISPOSITION, format!("inline; filename=\"image-{call}-{n}.{extension}\""))
        .body(Body::from(data)).map_err(|_| ApiError::new(500, "Cette image ne peut pas être affichée."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_images_are_accepted() {
        let image = |kind: &str, data: &[u8]| decode(&json!({"mimeType": kind, "data": STANDARD.encode(data)}));
        for (kind, data) in [("image/png", &b"\x89PNG\r\n\x1a\n..."[..]), ("image/jpeg", b"\xff\xd8\xff\xe0"), ("image/gif", b"GIF89a"), ("image/webp", b"RIFF1234WEBPVP8 ")] { assert_eq!(image(kind, data).unwrap(), data); }
        for (kind, data) in [("image/svg+xml", &b"<svg onload='x'/>"[..]), ("image/png", b"<svg onload='x'/>"), ("image/svg+xml", b"GIF89a"), ("text/html", b"GIF89a"), ("image/webp", b"RIFF1234WAVE"), ("image/png", b"")] {
            assert!(image(kind, data).is_err(), "{kind}");
        }
        assert!(decode(&json!({"mimeType": "image/png", "data": "pas du base64 !"})).is_err());
        let mut big = b"GIF89a".to_vec();
        big.resize(MAX_IMAGE, 0);
        assert!(image("image/gif", &big).is_ok());
        big.push(0);
        assert_eq!(image("image/gif", &big), Err("trop lourde"));
    }
}
