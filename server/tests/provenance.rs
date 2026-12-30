mod chat_support;
use chat_support::slice;
use docagent_site::provenance::{not_found, trace};
use serde_json::{Value, json};

fn page(index: &str, n: i64, content: &str) -> Value { json!({"index": index, "content": content, "document_id": 7, "page_no": n, "heading_path": [], "source_type": "vector"}) }

/// (texte du nombre, page, passage cité) de chaque nombre relié, en vérifiant toutes les positions comme le ferait JavaScript.
fn found(answer: &str, sources: &[Value]) -> Vec<(String, i64, String)> {
    let proof = trace(answer, sources);
    proof["traces"].as_array().unwrap().iter().map(|t| {
        let e = &t["evidence"];
        assert_eq!(slice(answer, &t["start"], &t["end"]), t["text"].as_str().unwrap());
        let content = sources.iter().find(|s| s["index"] == e["source"]).unwrap()["content"].as_str().unwrap();
        assert_eq!(slice(content, &e["at"][0], &e["at"][1]), e["found"].as_str().unwrap());
        assert_eq!(slice(e["quote"].as_str().unwrap(), &e["mark"][0], &e["mark"][1]), e["found"].as_str().unwrap());
        (t["text"].as_str().unwrap().into(), e["page_no"].as_i64().unwrap(), e["quote"].as_str().unwrap().into())
    }).collect()
}

#[test]
fn french_numbers_and_units() {
    let content = "🩺 Seuils.\nGlycémie à jeun ≥ 1,30 g/l.\nDose maximale : 1\u{202f}200 mg/jour.\nObésité : IMC ≥ 30 kg/m².\nDurée de 7 jours. Coût de 12,5 %.";
    let sources = [page("S001", 4, content)];
    let answer = "😀 Glycémie de 1,3 g/l, dose de 1 200 mg/j, IMC de 30 kg/m2, durée de 7 jours, 12,5 % [S001].";
    let texts: Vec<String> = found(answer, &sources).into_iter().map(|f| f.0).collect();
    assert_eq!(texts, ["1,3 g/l", "1 200 mg/j", "30 kg/m2", "7 jours", "12,5 %"]);
    // Une autre unité ou une autre valeur n'est pas une preuve.
    assert!(found("Dose de 1 200 µg [S001].", &sources).is_empty());
    assert!(found("Glycémie de 1,26 g/l [S001].", &sources).is_empty());
    assert_eq!(trace("Glycémie de 1,31 g/l.", &sources)["summary"], json!({"numbers": 1, "traced": 0, "calculated": 0, "unsourced_statements": 1}));
}

#[test]
fn picks_the_sentence_that_speaks_of_the_same_thing() {
    let content = "Le contrôle du poids est revu à 30 jours.\nLa surveillance de la créatinine\nest faite à 30 jours après le début du traitement.\nAutre sujet.";
    let f = found("La créatinine est contrôlée 30 jours après le début du traitement [S001].", &[page("S001", 1, content)]);
    assert_eq!(f[0].2, "La surveillance de la créatinine est faite à 30 jours après le début du traitement.");
}

#[test]
fn cited_page_first_then_the_others() {
    let sources = [page("S001", 1, "Dose de 500 mg."), page("S002", 2, "Dose de 500 mg."), page("S003", 3, "Dose de 850 mg.")];
    assert_eq!(found("La dose est de 500 mg [S002].", &sources)[0].1, 2);
    let proof = trace("La dose est de 850 mg [S001].", &sources);
    assert_eq!((&proof["traces"][0]["evidence"]["page_no"], &proof["traces"][0]["evidence"]["cited"]), (&json!(3), &json!(false)));
}

#[test]
fn table_cell_with_its_header() {
    let content = "Texte\n\n| Classe | Débit | Dose |\n|---|---|---|\n| Metformine | 45 ml/min | 1 000 mg |\n| Autre | 30 ml/min | 2 000 mg |";
    let e = trace("Metformine : 1 000 mg [S001].", &[page("S001", 1, content)])["traces"][0]["evidence"].clone();
    assert_eq!(e["table"], json!({"header": ["Classe", "Débit", "Dose"], "row": ["Metformine", "45 ml/min", "1 000 mg"], "col": 2, "row_no": 1}));
}

#[test]
fn ignores_codes_years_citations_and_accepts_columns_and_rounding() {
    let sources = [page("S001", 1, "Résultats 120 250 340\nTaux de 64,96 %. En 2024, HbA1c 100.")];
    assert_eq!(found("En 2024, la section 3.2.1 cite HbA1c [S001] et `450 mg`.", &sources), []);
    assert_eq!(found("Le deuxième groupe compte 250 patients [S001].", &sources).len(), 1);
    assert_eq!(trace("Un taux de 65,0 % [S001].", &sources)["traces"][0]["evidence"]["match"], "rounded");
    assert_eq!(found("Tension de 140/90 mmHg [S001].", &[page("S001", 1, "TA < 140/90 mmHg")]).len(), 2);
}

#[test]
fn strange_texts_do_not_break_it() {
    for text in ["", "|", "1", "1,", "[S001]", "```analysis\n12 %\n```", "9".repeat(400).as_str(), "é1 200é", "1\u{a0}200\u{a0}mg", "| 5 % |\n|--|\n| 5 % |", "%%% 5 %5 %"] {
        found(text, &[page("S001", 1, text)]);
        trace(text, &[Value::Null, json!({"index": 3})]);
    }
    assert_eq!(trace("```analysis\nSoit 12 %.\n```\n", &[])["analysis_blocks"], json!([{"start": 12, "end": 23}]));
}

#[test]
fn says_when_no_page_is_cited() {
    let sources = [page("S001", 1, "x")];
    assert!(not_found("Réponse [S001].", &sources, &["q".into()], 0).is_none());
    assert!(not_found("Hors sujet.", &[], &[], 0).is_none());
    assert_eq!(not_found("Rien.", &sources, &["q".into(), "q".into()], 2), Some(json!({"searched": ["q"], "sources_seen": 1, "indexing_documents": 2})));
}
