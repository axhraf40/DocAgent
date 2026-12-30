//! Relie chaque nombre d'une réponse à la phrase de la page d'où il vient. Aucun appel au modèle.
//!
//! Même travail que backend/app/services/provenance.py de NexusRAG, avec les nombres écrits à la française
//! (1,30 g/l ; 1 200 ; 30 kg/m²). Les positions rendues comptent des unités UTF-16, comme les chaînes de JavaScript.
use std::{collections::HashSet, sync::LazyLock};

use regex::Regex;
use serde_json::{Value, json};

use crate::text::plain;

const QUOTE: usize = 260; // longueur d'un extrait, en octets

fn re(pattern: &str) -> Regex { Regex::new(pattern).expect("expression régulière") }

/// « 1 200 » (espace simple, insécable ou fine), « 1.234,5 », « 1,234.5 », « 1.234.567 », puis « 1,30 » et « 30 ».
static GROUPED: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:\d{1,3}(?:[ \u{a0}\u{202f}\u{2009}]\d{3})+(?:[.,]\d+)?|\d{1,3}(?:\.\d{3})+,\d+|\d{1,3}(?:,\d{3})+\.\d+|\d{1,3}(?:\.\d{3}){2,}|\d{1,3}(?:,\d{3}){2,})"));
static SIMPLE: LazyLock<Regex> = LazyLock::new(|| re(r"^\d+(?:[.,]\d+)?"));
static UNIT: LazyLock<Regex> = LazyLock::new(|| re(concat!(
    r"(?i)^[ \u{a0}\u{202f}\u{2009}]?(?:%|pour cent|°C|millions?|milliards?|mmHg|cmH2O|mmol|[µμ]mol|nmol|pmol|mol|kcal|kPa|bpm|MUI|mUI|UI|mois|minutes?|min|mg|[µμ]g|mcg|ng|pg|kg|",
    r"ml|cl|dl|mm|cm|m²|m2|ans?|semaines?|jours?|heures?|secondes?|euros?|€|fois|g|l|h|j|m)",
    r"(?:[ \u{a0}]?/[ \u{a0}]?(?:1,73[ \u{a0}]?m[²2]|24[ \u{a0}]?h(?:eures?)?|kg|m²|m2|dl|ml|mmol|mol|mg|jours?|heures?|semaines?|mois|min|ans?|g|l|h|j))*")));
static CITE: LazyLock<Regex> = LazyLock::new(|| re(r"\[(?:IMG-)?([A-Za-z0-9]{4})\]"));
static FENCE: LazyLock<Regex> = LazyLock::new(|| re(r"(?ms)^```[ \t]*(\w*)[^\n]*\n(.*?)^```[ \t]*$"));
static IGNORED: LazyLock<Regex> = LazyLock::new(|| re(r"(?s)`[^`\n]+`|\$\$.*?\$\$|\[(?:IMG-)?[A-Za-z0-9]{4}\]|\]\([^)]*\)|<!--.*?-->"));
static SENTENCE_END: LazyLock<Regex> = LazyLock::new(|| re(r"[.!?;:](?: ?\[(?:IMG-)?[A-Za-z0-9]{4}\])*(?:\s|$)|\n"));
static RULE: LazyLock<Regex> = LazyLock::new(|| re(r"^\s*\|?[\s:\-|]+\|?\s*$"));

/// Un nombre lu dans un texte. Positions en octets.
#[derive(Debug, Clone)]
struct Number { start: usize, end: usize, values: Vec<f64>, decimals: usize, unit: String, shown_unit: String, grouped: bool }

/// Unité ramenée à une seule écriture : « mg / jour », « mg/24 h » et « mg/j » sont la même.
fn unit_key(unit: &str) -> String {
    let unit = unit.to_lowercase().replace([' ', '\u{a0}', '\u{202f}', '\u{2009}'], "").replace('²', "2").replace('μ', "µ").replace("mcg", "µg");
    unit.split('/').map(|part| match part {
        "pourcent" => "%", "jour" | "jours" | "24h" | "24heure" | "24heures" => "j", "heure" | "heures" => "h", "minute" | "minutes" => "min",
        "ans" => "an", "semaines" => "semaine", "euro" | "euros" => "€", "millions" => "million", "milliards" => "milliard", other => other,
    }).collect::<Vec<_>>().join("/")
}

fn readings(core: &str, grouped: bool) -> (Vec<f64>, usize) {
    let parse = |s: String| (s.parse::<f64>().unwrap_or(0.0), s.split_once('.').map_or(0, |(_, d)| d.len()));
    let compact: String = core.chars().filter(|c| c.is_ascii_digit() || *c == '.' || *c == ',').collect();
    if !grouped {
        let (value, decimals) = parse(compact.replace(',', "."));
        let mut values = vec![value];
        // « 1.234 » peut être un millier écrit à l'anglaise.
        if decimals == 3 && !compact.starts_with('0') { values.push(compact.replace(['.', ','], "").parse().unwrap_or(0.0)); }
        return (values, decimals);
    }
    // La virgule ou le point qui n'apparaît qu'une fois, en dernier, sépare les décimales.
    let last = compact.rfind(['.', ',']);
    let decimal = last.filter(|&i| compact.matches(&compact[i..=i]).count() == 1);
    let (value, decimals) = parse(match decimal {
        Some(i) => format!("{}.{}", compact[..i].replace(['.', ','], ""), &compact[i + 1..]),
        None => compact.replace(['.', ','], ""),
    });
    (vec![value], decimals)
}

/// `split` : dans une page, « 30 120 200 » peut aussi être trois colonnes. Les morceaux sont alors ajoutés.
fn numbers(text: &str, split: bool) -> Vec<Number> {
    let mut out = vec![];
    let mut at = 0;
    while let Some(start) = text[at..].find(|c: char| c.is_ascii_digit()).map(|i| at + i) {
        let digits = start + text[start..].find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len() - start);
        let before = &text[..start];
        let mut back = before.chars().rev();
        let (previous, second) = (back.next(), back.next());
        // Pas les chiffres d'un code (HbA1c, DT-2) ni d'un numéro (3.2.1).
        if previous.is_some_and(|c| c.is_alphanumeric() || "_.,".contains(c)) || (previous == Some('-') && second.is_some_and(char::is_alphabetic)) { at = digits; continue; }
        let digit_after = |end: usize| text[end..].starts_with(|c: char| c.is_ascii_digit());
        let grouped = GROUPED.find(&text[start..]).map(|m| start + m.end()).filter(|&end| !digit_after(end));
        let end = grouped.unwrap_or_else(|| start + SIMPLE.find(&text[start..]).expect("chiffre").end());
        let unit = UNIT.find(&text[end..]).map(|m| m.as_str())
            .filter(|u| !text[end + u.len()..].starts_with(|c: char| c == '\'' || c == '’' || (c.is_alphanumeric() && !u.ends_with('%')))).unwrap_or("");
        let after = &text[end + unit.len()..];
        let mut next = after.chars();
        let first = next.next();
        let numbered = unit.is_empty() && first.is_some_and(|c| c == '.' || c == ',') && next.next().is_some_and(|c| c.is_ascii_digit());
        if numbered || (unit.is_empty() && first.is_some_and(|c| c.is_alphanumeric() || c == '_')) { at = end.max(digits); continue; }
        let (values, decimals) = readings(&text[start..end], grouped.is_some());
        out.push(Number { start, end: end + unit.len(), values, decimals, unit: unit_key(unit), shown_unit: unit.trim().into(), grouped: grouped.is_some() });
        if split && text[start..end].contains(' ') {
            let mut from = start;
            for piece in text[start..end].split(' ') {
                let to = from + piece.len();
                let last = to == end;
                if let Some(m) = SIMPLE.find(piece) && m.end() == piece.len() {
                    let (values, decimals) = readings(piece, false);
                    out.push(Number { start: from, end: if last { end + unit.len() } else { to }, values, decimals, grouped: false,
                                      unit: if last { unit_key(unit) } else { String::new() }, shown_unit: String::new() });
                }
                from = to + 1;
            }
        }
        at = end + unit.len();
    }
    out
}

/// Vaut la peine d'être souligné : pas une année, ni un numéro de liste, ni un petit compte.
fn worth_tracing(n: &Number) -> bool {
    !n.unit.is_empty() || n.decimals > 0 || n.grouped || (n.values[0] >= 100.0 && !(1900.0..=2100.0).contains(&n.values[0]))
}

fn compatible(a: &Number, b: &Number) -> bool {
    if a.unit.is_empty() || b.unit.is_empty() || a.unit == b.unit { return true; }
    // « 1 000 mg » et « 1 000 mg/j » : la page ou la réponse peut omettre « par jour ».
    let ((x, per_x), (y, per_y)) = (a.unit.split_once('/').unwrap_or((&a.unit, "")), b.unit.split_once('/').unwrap_or((&b.unit, "")));
    x == y && (per_x.is_empty() || per_y.is_empty())
}

/// La réponse peut arrondir la page (64,96 devient 65,0), jamais l'inverse.
fn matching(answer: &Number, page: &Number) -> Option<&'static str> {
    let pairs = || answer.values.iter().flat_map(|a| page.values.iter().map(move |b| (*a, *b)));
    if pairs().any(|(a, b)| (a - b).abs() < 1e-9) { return Some("exact"); }
    let scale = 10f64.powi(answer.decimals as i32);
    (answer.decimals < page.decimals && pairs().any(|(a, b)| a >= 1.0 && (b * scale).round() == (a * scale).round())).then_some("rounded")
}

fn words(text: &str) -> HashSet<String> {
    plain(text).split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() >= 4 && !w.starts_with(|c: char| c.is_ascii_digit())).map(String::from).collect()
}

fn floor(text: &str, mut at: usize) -> usize { while !text.is_char_boundary(at) { at -= 1; } at }
fn ceil(text: &str, at: usize) -> usize { let mut at = at.min(text.len()); while !text.is_char_boundary(at) { at += 1; } at }

/// Position en octets -> position dans la même chaîne en JavaScript.
fn utf16(text: &str, at: usize) -> usize { text[..at].encode_utf16().count() }

/// Début et fin de la phrase (ou de la ligne de tableau) qui contient [start, end).
fn sentence_around(text: &str, start: usize, end: usize) -> (usize, usize) {
    let line = |at: usize| (text[..at].rfind('\n').map_or(0, |i| i + 1), text[at..].find('\n').map_or(text.len(), |i| at + i));
    let (mut a, mut b) = line(start);
    b = b.max(line(end).1);
    if text[a..b].trim_start().starts_with('|') { return (a, b); }
    // Le texte d'un PDF coupe les phrases à chaque ligne : on les recolle jusqu'à un point, une puce ou un blanc.
    let opens = |l: &str| { let l = l.trim_start(); l.is_empty() || l.starts_with(['|', '#', '•', '●', '▪', '*', '-', '–', '➔', '→']) };
    let closes = |l: &str| l.trim_end().ends_with(['.', '!', '?', ':', ';', '|']) || l.trim().is_empty();
    while a > 0 && !opens(&text[a..b]) && start - a < QUOTE { let (x, y) = line(a - 1); if closes(&text[x..y]) { break; } a = x; }
    while b < text.len() && !closes(&text[a..b]) && b - end < QUOTE { let (x, y) = line(b + 1); if opens(&text[x..y]) { break; } b = y; }
    if let Some(i) = text[a..start].rfind(". ") { a += i + 2; }
    if let Some(i) = text[end..b].find(". ") { b = end + i + 1; }
    if start - a > QUOTE / 2 { a = ceil(text, start - QUOTE / 2); }
    if b - end > QUOTE / 2 { b = floor(text, end + QUOTE / 2); }
    (a, b)
}

/// Extrait sur une ligne, et place du nombre dans l'extrait.
fn quote(text: &str, start: usize, end: usize) -> (String, [usize; 2]) {
    let (a, b) = sentence_around(text, start, end);
    let mut out = String::new();
    let push = |part: &str, out: &mut String| for c in part.chars() {
        if c == '\n' || c == '\r' || c == '\t' || c == ' ' { if !out.is_empty() && !out.ends_with(' ') { out.push(' '); } } else { out.push(c); }
    };
    push(&text[a..start], &mut out);
    let from = out.len();
    out.push_str(&text[start..end]);
    let to = out.len();
    push(&text[end..b], &mut out);
    let mark = [utf16(&out, from), utf16(&out, to)];
    (out.trim_end().to_string(), mark)
}

fn cells(line: &str) -> Vec<String> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = line.strip_suffix('|').filter(|l| !l.ends_with('\\')).unwrap_or(line);
    line.replace("\\|", "\u{1}").split('|').map(|c| c.replace('\u{1}', "|").trim().to_string()).collect()
}

/// En-tête, ligne et colonne de la cellule d'un tableau Markdown.
fn table(content: &str, at: usize) -> Value {
    let lines: Vec<&str> = content.split('\n').collect();
    let row = content[..at].matches('\n').count();
    let is_row = |i: usize| lines[i].trim_start().starts_with('|');
    if !is_row(row) { return Value::Null; }
    let mut top = row;
    while top > 0 && is_row(top - 1) { top -= 1; }
    if row < top + 2 || !RULE.is_match(lines[top + 1]) { return Value::Null; }
    let (header, values) = (cells(lines[top]), cells(lines[row]));
    let before = &content[content[..at].rfind('\n').map_or(0, |i| i + 1)..at];
    let col = (before.matches('|').count() - before.matches("\\|").count()).saturating_sub(1).min(values.len() - 1);
    json!({"header": header, "row": values, "col": col, "row_no": row - top - 1})
}

struct Page<'a> { source: &'a Value, index: String, content: &'a str, numbers: Vec<Number> }

/// Meilleur passage pour ce nombre : même unité, puis le plus de mots en commun avec la phrase de la réponse.
fn evidence(n: &Number, context: &HashSet<String>, pages: &[&Page], cited: bool) -> Option<Value> {
    let mut best: Option<(usize, &Page, &Number, &str)> = None;
    for page in pages {
        for found in page.numbers.iter().filter(|f| compatible(n, f)) {
            let Some(kind) = matching(n, found) else { continue };
            let common = |(a, b): (usize, usize)| words(&page.content[a..b]).intersection(context).count();
            // Ce qui précède compte aussi, un peu moins : le texte d'un tableau y met le nom de la ligne.
            let near = (floor(page.content, found.start.saturating_sub(QUOTE)), found.end);
            let score = if kind == "exact" { 1000 } else { 0 } + if n.unit == found.unit { 40 } else { 0 } + 10 * common(sentence_around(page.content, found.start, found.end)) + 3 * common(near);
            if best.as_ref().is_none_or(|b| score > b.0) { best = Some((score, page, found, kind)); }
        }
    }
    let (_, page, found, kind) = best?;
    let (text, mark) = quote(page.content, found.start, found.end);
    let heading: Vec<&str> = page.source["heading_path"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    Some(json!({"source": page.index, "document_id": page.source["document_id"].as_i64().unwrap_or(0), "page_no": page.source["page_no"].as_i64().unwrap_or(0),
                "heading": heading.join(" > "), "source_type": page.source["source_type"].as_str().unwrap_or("vector"), "cited": cited, "match": kind,
                "found": &page.content[found.start..found.end], "at": [utf16(page.content, found.start), utf16(page.content, found.end)],
                "quote": text, "mark": mark, "table": table(page.content, found.start)}))
}

/// Phrases d'une réponse. Une citation placée après le point reste avec sa phrase.
fn sentences(answer: &str) -> Vec<(usize, usize)> {
    let (mut out, mut at) = (vec![], 0);
    for m in SENTENCE_END.find_iter(answer) { if m.end() > at { out.push((at, m.end())); } at = m.end(); }
    if at < answer.len() { out.push((at, answer.len())); }
    out
}

/// Relie chaque nombre de la réponse à la phrase de la source d'où il vient (type Provenance de l'interface).
/// `answer` est le texte affiché, avec ses citations [S001] ; `sources` est au format ChatSourceChunk.
pub fn trace(answer: &str, sources: &[Value]) -> Value {
    let pages: Vec<Page> = sources.iter().map(|s| {
        let content = s["content"].as_str().unwrap_or("");
        Page { source: s, index: s["index"].as_str().map_or_else(|| s["index"].to_string(), String::from), content, numbers: numbers(content, true) }
    }).collect();
    let (mut ignored, mut analysis) = (vec![], vec![]);
    for m in FENCE.captures_iter(answer) {
        let (all, inner) = (m.get(0).expect("bloc"), m.get(2).expect("contenu"));
        if m[1].eq_ignore_ascii_case("analysis") { analysis.push((inner.start(), inner.end())); } else { ignored.push((all.start(), all.end())); }
    }
    ignored.extend(IGNORED.find_iter(answer).map(|m| (m.start(), m.end())));
    let inside = |n: &Number, areas: &[(usize, usize)]| areas.iter().any(|(a, b)| *a <= n.start && n.end <= *b);

    let sentences = sentences(answer);
    let (mut traces, mut count) = (vec![], 0);
    let mut unsourced: Vec<(usize, usize)> = vec![];
    let mut traced: HashSet<(usize, usize)> = HashSet::new();
    for n in numbers(answer, false).iter().filter(|n| worth_tracing(n) && !inside(n, &ignored)) {
        count += 1;
        let sentence = sentences.iter().copied().find(|(a, b)| *a <= n.start && n.start < *b).unwrap_or((n.start, n.end));
        let line = (answer[..n.start].rfind('\n').map_or(0, |i| i + 1), answer[n.end..].find('\n').map_or(answer.len(), |i| n.end + i));
        // La citation suit souvent la phrase d'après, dans le même paragraphe.
        let cites = |(a, b): (usize, usize)| CITE.captures_iter(&answer[a..b]).map(|c| c[1].to_string()).collect::<Vec<_>>();
        let ids = Some(cites(sentence)).filter(|c| !c.is_empty()).unwrap_or_else(|| cites(line));
        let (cited, others): (Vec<&Page>, Vec<&Page>) = pages.iter().partition(|p| ids.contains(&p.index));
        let context = words(&answer[sentence.0..sentence.1]);
        let Some(found) = evidence(n, &context, &cited, true).or_else(|| evidence(n, &context, &others, false)) else {
            if ids.is_empty() && !inside(n, &analysis) && !unsourced.contains(&sentence) { unsourced.push(sentence); }
            continue;
        };
        traced.insert(sentence);
        traces.push(json!({"id": format!("t{}", traces.len() + 1), "kind": "quote", "start": utf16(answer, n.start), "end": utf16(answer, n.end),
                           "text": &answer[n.start..n.end], "value": n.values[0], "unit": n.shown_unit, "currency": "", "in_analysis": inside(n, &analysis), "evidence": found}));
    }
    unsourced.retain(|s| !traced.contains(s));
    let span = |a: usize, b: usize| (utf16(answer, a), utf16(answer, b));
    let unsourced: Vec<Value> = unsourced.into_iter().map(|(a, b)| { let (start, end) = span(a, b); json!({"start": start, "end": end, "text": answer[a..b].trim().chars().take(300).collect::<String>()}) }).collect();
    let blocks: Vec<Value> = analysis.into_iter().map(|(a, b)| { let (start, end) = span(a, b); json!({"start": start, "end": end}) }).collect();
    json!({"version": 1, "summary": {"numbers": count, "traced": traces.len(), "calculated": 0, "unsourced_statements": unsourced.len() + blocks.len()},
           "traces": traces, "analysis_blocks": blocks, "unsourced": unsourced})
}

/// La réponse ne cite aucune page alors que les documents ont été interrogés : l'interface le dit clairement.
pub fn not_found(answer: &str, sources: &[Value], searched: &[String], still_reading: usize) -> Option<Value> {
    if searched.is_empty() || CITE.captures_iter(answer).any(|c| sources.iter().any(|s| s["index"] == c[1])) { return None; }
    let mut queries: Vec<&String> = vec![];
    for q in searched { if !queries.contains(&q) && queries.len() < 6 { queries.push(q); } }
    Some(json!({"searched": queries, "sources_seen": sources.len(), "indexing_documents": still_reading}))
}
