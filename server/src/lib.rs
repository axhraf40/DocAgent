//! Site DocAgent. Chaque fichier déclare ses tables (SCHEMA) et ses adresses (routes) ; `build` les assemble.
pub mod accounts;
pub mod caller;
pub mod catalog;
pub mod chat;
pub mod compare;
pub mod config;
pub mod connectors;
pub mod db;
pub mod documents;
pub mod error;
pub mod login;
pub mod mcp;
pub mod me;
pub mod notifications;
pub mod pages;
pub mod prompts;
pub mod provenance;
pub mod research;
pub mod security;
pub mod skills;
pub mod spaces;
pub mod suggestions;
pub mod text;
pub mod usage;
pub mod worker;

use std::{ops::Deref, sync::Arc};

use axum::{Router, middleware, routing::any};

pub struct Inner {
    pub config: config::Config,
    pub db: db::Db,
    pub accounts: accounts::Accounts,
    pub worker: worker::Worker,
    /// Messages en direct, partagés par les pages ouvertes : (utilisateur, événement SSE).
    pub live: tokio::sync::broadcast::Sender<(i64, String)>,
    /// Ce que les modules gardent en mémoire (réponses en cours, autorisations attendues…), rangé par type.
    pub memory: std::sync::Mutex<std::collections::HashMap<std::any::TypeId, Arc<dyn std::any::Any + Send + Sync>>>,
}

#[derive(Clone)]
pub struct App(Arc<Inner>);
impl Deref for App { type Target = Inner; fn deref(&self) -> &Inner { &self.0 } }

impl App {
    pub fn new(config: config::Config) -> anyhow::Result<Self> {
        let db = db::Db::open(&config.data_dir.join("docagent.db"), &[
            accounts::SCHEMA, caller::SCHEMA, login::SCHEMA, me::SCHEMA, spaces::SCHEMA, documents::SCHEMA, chat::SCHEMA, research::SCHEMA,
            prompts::SCHEMA, skills::SCHEMA, catalog::SCHEMA, mcp::SCHEMA, mcp::ACCOUNTS, notifications::SCHEMA, compare::SCHEMA, connectors::SCHEMA, suggestions::SCHEMA, usage::SCHEMA])?;
        Ok(App(Arc::new(Inner { accounts: accounts::Accounts::new(db.clone()), worker: worker::Worker::new(&config), db, config,
                                live: tokio::sync::broadcast::channel(256).0, memory: Default::default() })))
    }

    /// Mémoire d'un module, créée au premier appel : `app.shared::<Runs>()`.
    pub fn shared<T: Default + Send + Sync + 'static>(&self) -> Arc<T> {
        let mut memory = self.memory.lock().unwrap_or_else(|e| e.into_inner());
        memory.entry(std::any::TypeId::of::<T>()).or_insert_with(|| Arc::new(T::default())).clone().downcast().expect("type")
    }
}

pub fn build(app: App) -> Router {
    let api = Router::new().merge(me::routes()).merge(spaces::routes()).merge(documents::routes()).merge(chat::routes()).merge(research::routes())
        .merge(prompts::routes()).merge(skills::routes()).merge(catalog::routes()).merge(mcp::routes()).merge(notifications::routes()).merge(compare::routes())
        .merge(connectors::routes()).merge(suggestions::routes()).merge(usage::routes())
        .fallback(any(|| async { error::ApiError::missing("Adresse introuvable.") }));
    Router::new().nest("/api/v1", api).merge(login::routes()).merge(mcp::callback_route()).merge(pages::routes())
        .layer(middleware::from_fn_with_state(app.clone(), security::protect)).with_state(app)
}
