//! Réglages, lus dans l'environnement puis dans le fichier .env, comme le fait l'assistant en Python.
use std::{collections::HashMap, env, fs, path::PathBuf};

#[derive(Clone, Debug)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub data_dir: PathBuf,
    /// Noms sous lesquels le site répond. Toute autre adresse est refusée.
    pub allowed_hosts: Vec<String>,
    /// Identifiant client Google, public. Vide : pas de bouton « Continuer avec Google ».
    pub google_client_id: String,
    /// Le site est derrière un proxy HTTPS : cookies « Secure » et HSTS.
    pub https: bool,
    /// Commande qui lance l'assistant. Vide : il est déjà lancé ailleurs, à l'adresse worker_url.
    pub worker_command: Option<PathBuf>,
    pub worker_url: String,
    pub worker_key: String,
}

fn dotenv() -> HashMap<String, String> {
    let text = fs::read_to_string(".env").unwrap_or_default();
    text.trim_start_matches('\u{feff}')
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_uppercase(), v.trim().trim_matches(['"', '\'']).to_string()))
        .collect()
}

impl Config {
    pub fn load() -> Self {
        let file = dotenv();
        let get = |name: &str, default: &str| {
            env::var(name).ok().or_else(|| file.get(name).cloned()).filter(|v| !v.is_empty()).unwrap_or_else(|| default.into())
        };
        let python = if cfg!(windows) { ".venv\\Scripts\\python.exe" } else { ".venv/bin/python" };
        let external = get("WORKER_URL", "");
        Config {
            host: get("SITE_HOST", "127.0.0.1"),
            port: get("SITE_PORT", "3000").parse().unwrap_or(3000),
            data_dir: get("DATA_DIR", "data").into(),
            allowed_hosts: get("ALLOWED_HOSTS", "localhost,127.0.0.1").split(',').map(|h| h.trim().to_lowercase()).filter(|h| !h.is_empty()).collect(),
            google_client_id: get("GOOGLE_CLIENT_ID", ""),
            https: get("SITE_HTTPS", "") == "1",
            worker_command: external.is_empty().then(|| get("PYTHON", python).into()),
            worker_url: if external.is_empty() { format!("http://127.0.0.1:{}", get("WORKER_PORT", "8601")) } else { external.trim_end_matches('/').into() },
            worker_key: { let key = get("WORKER_KEY", ""); if key.is_empty() { crate::accounts::random_token() } else { key } },
        }
    }
}
