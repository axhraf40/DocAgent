//! Base SQLite du dossier de données. Les comptes et l'historique déjà enregistrés par la version Streamlit y restent.
use std::{path::{Path, PathBuf}, time::{Duration, SystemTime, UNIX_EPOCH}};

use rusqlite::{Connection, OptionalExtension, Params, Row};
use serde_json::Value;

use crate::error::Result;

#[derive(Clone)]
pub struct Db { path: PathBuf }

/// Heure actuelle, en secondes. Toutes les dates de la base ont ce format.
pub fn now() -> f64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64() }

/// Date au format attendu par l'interface.
pub fn iso(at: f64) -> String {
    chrono::DateTime::from_timestamp_millis((at * 1000.0) as i64).unwrap_or_default().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// Texte JSON gardé dans une colonne.
pub fn parsed(text: &str) -> Value { serde_json::from_str(text).unwrap_or(Value::Null) }

impl Db {
    pub fn open(path: &Path, schemas: &[&str]) -> anyhow::Result<Self> {
        if let Some(folder) = path.parent() { std::fs::create_dir_all(folder)?; }
        let db = Self { path: path.into() };
        let c = db.connect()?;
        c.pragma_update(None, "journal_mode", "WAL")?;
        for schema in schemas { c.execute_batch(schema)?; }
        Ok(db)
    }

    pub fn connect(&self) -> rusqlite::Result<Connection> {
        let c = Connection::open(&self.path)?;
        c.busy_timeout(Duration::from_secs(10))?;
        c.pragma_update(None, "foreign_keys", true)?;
        crate::text::register(&c)?;
        Ok(c)
    }

    pub fn all<T>(&self, sql: &str, args: impl Params, f: impl FnMut(&Row) -> rusqlite::Result<T>) -> Result<Vec<T>> {
        let c = self.connect()?;
        let mut statement = c.prepare(sql)?;
        let rows = statement.query_map(args, f)?.collect::<rusqlite::Result<Vec<T>>>()?;
        Ok(rows)
    }

    pub fn one<T>(&self, sql: &str, args: impl Params, f: impl FnOnce(&Row) -> rusqlite::Result<T>) -> Result<Option<T>> {
        Ok(self.connect()?.query_row(sql, args, f).optional()?)
    }

    /// Une seule écriture ; rend le nombre de lignes changées.
    pub fn run(&self, sql: &str, args: impl Params) -> Result<usize> { Ok(self.connect()?.execute(sql, args)?) }

    /// INSERT ; rend le numéro de la ligne.
    pub fn insert(&self, sql: &str, args: impl Params) -> Result<i64> {
        let c = self.connect()?;
        c.execute(sql, args)?;
        Ok(c.last_insert_rowid())
    }

    /// Plusieurs écritures qui réussissent ou échouent ensemble. Une erreur annule tout.
    pub fn transaction<T>(&self, f: impl FnOnce(&rusqlite::Transaction) -> Result<T>) -> Result<T> {
        let mut c = self.connect()?;
        let t = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let out = f(&t)?;
        t.commit()?;
        Ok(out)
    }
}
