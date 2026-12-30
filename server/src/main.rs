use std::net::SocketAddr;

use docagent_site::{App, build, config::Config, worker};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into())).init();
    let config = Config::load();
    let address = format!("{}:{}", config.host, config.port);
    let listener = tokio::net::TcpListener::bind(&address).await
        .map_err(|e| anyhow::anyhow!("Le port {address} est déjà pris ou interdit ({e}). Fermez l'autre fenêtre DocAgent ou changez SITE_PORT."))?;
    worker::supervise(&config);
    let app = App::new(config)?;
    println!("DocAgent : http://localhost:{}", app.config.port);
    axum::serve(listener, build(app).into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
            // Une réponse en cours garde sa connexion ouverte : on ne l'attend pas plus de cinq secondes.
            tokio::spawn(async { tokio::time::sleep(std::time::Duration::from_secs(5)).await; std::process::exit(0) });
        }).await?;
    Ok(())
}
