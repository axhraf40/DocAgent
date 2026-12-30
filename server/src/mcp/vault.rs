//! Clés des serveurs extérieurs, chiffrées dans la base. La clé de chiffrement est un fichier du dossier de données.
use std::{fs, io::{ErrorKind, Write}, sync::Mutex};

use chacha20poly1305::{KeyInit, XChaCha20Poly1305, XNonce, aead::Aead};

use crate::{App, accounts::random_bytes, error::{ApiError, Result}};

const NONCE: usize = 24;

fn failed(e: impl std::fmt::Display) -> ApiError {
    tracing::error!("clé de chiffrement : {e}");
    ApiError::new(500, "La clé de chiffrement du site est illisible. Prévenez l'administrateur.")
}

/// Clé du fichier mcp.key, créée au premier usage et lisible seulement par le compte qui lance le site.
fn cipher(app: &App) -> Result<XChaCha20Poly1305> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let path = app.config.data_dir.join("mcp.key");
    let key = match fs::read(&path) {
        Ok(key) => key,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let key = random_bytes::<32>();
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            options.open(&path).and_then(|mut f| { f.write_all(&key)?; f.sync_all() }).map_err(failed)?;
            key.to_vec()
        }
        Err(e) => return Err(failed(e)),
    };
    XChaCha20Poly1305::new_from_slice(&key).map_err(failed)
}

pub fn seal(app: &App, secret: &str) -> Result<Vec<u8>> {
    let nonce = random_bytes::<NONCE>();
    let hidden = cipher(app)?.encrypt(XNonce::from_slice(&nonce), secret.as_bytes()).map_err(failed)?;
    Ok([nonce.as_slice(), &hidden].concat())
}

/// None : la valeur a été modifiée, ou le fichier mcp.key a changé.
pub fn open(app: &App, sealed: &[u8]) -> Result<Option<String>> {
    if sealed.len() <= NONCE { return Ok(None); }
    let (nonce, hidden) = sealed.split_at(NONCE);
    Ok(cipher(app)?.decrypt(XNonce::from_slice(nonce), hidden).ok().and_then(|b| String::from_utf8(b).ok()))
}
