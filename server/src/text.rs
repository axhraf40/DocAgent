//! Petits outils de texte.
use rusqlite::{Connection, functions::FunctionFlags};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// Texte sans accents ni majuscules, pour la recherche.
pub fn plain(text: &str) -> String {
    text.to_lowercase().replace('œ', "oe").replace('æ', "ae").replace('’', "'").nfkd().filter(|c| !is_combining_mark(*c)).collect()
}

/// Espaces réduits, puis coupe à `limit` caractères avec « … ».
pub fn clip(text: &str, limit: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= limit { return text; }
    let cut: String = text.chars().take(limit - 1).collect();
    format!("{}…", cut.trim_end())
}

/// Rend plain() disponible dans les requêtes SQL.
pub fn register(c: &Connection) -> rusqlite::Result<()> {
    c.create_scalar_function("plain", 1, FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC, |x| {
        Ok(plain(&x.get::<Option<String>>(0)?.unwrap_or_default()))
    })
}
