mod assistant;
use assistant::{document, site};
use serde_json::{Value, json};

#[tokio::test]
async fn statuses_say_what_is_really_read() {
    let s = site().await;
    s.account("admin");
    let mut partial = document("b", "partiel.pdf", "incomplet", 12, 12, 3);
    partial["message"] = "9 pages sans lecture des tableaux et figures. Limite gratuite atteinte.".into();
    let mut dead = document("d", "abime.pdf", "erreur", 0, 0, 0);
    dead["message"] = "L'indexation a échoué.".into();
    s.fake.lock().unwrap().documents = vec![document("a", "guide.pdf", "pret", 5, 5, 5), partial, document("c", "nouveau.PDF", "en_cours", 5, 2, 1), dead];

    let (status, list) = s.get(&s.visitor(), "/documents/workspace/1").await; // un visiteur voit l'espace commun
    assert_eq!(status, 200);
    let seen: Vec<_> = list.as_array().unwrap().iter().rev().map(|d| (d["display_name"].as_str().unwrap(), d["status"].as_str().unwrap(), d["error_message"].as_str())).collect();
    assert_eq!(seen, [
        ("guide", "indexed", None),
        ("partiel", "indexed", Some("3 pages sur 12 lues par le modèle de vision. 9 pages sans lecture des tableaux et figures. Limite gratuite atteinte.")),
        ("nouveau", "indexing", None),
        ("abime", "failed", Some("L'indexation a échoué."))]);
    let d = &list[1];
    assert_eq!((&d["pages_read"], &d["useful_pages"], &d["page_count"], &d["file_type"], &d["can_edit"]), (&json!(1), &json!(5), &json!(5), &json!("pdf"), &json!(false)));
    for field in ["id", "workspace_id", "filename", "original_filename", "file_size", "chunk_count", "created_at", "updated_at", "table_count", "image_count", "access"] { assert!(!d[field].is_null(), "{field}"); }
    assert_eq!(s.get(&s.visitor(), &format!("/documents/{}", d["id"])).await, (200, d.clone()));
}

#[tokio::test]
async fn a_private_document_stays_private() {
    let s = site().await;
    let (_admin, anne, bob) = (s.account("admin"), s.account("anne"), s.account("bob"));
    let ws = s.space(&anne, &[]);
    let (status, d) = s.upload(&anne, ws, "secret.pdf", b"%PDF secret", "workspace").await;
    assert_eq!((status, &d["status"], &d["uploaded_by"]), (200, &json!("indexing"), &json!(anne.user.id)));
    let id = d["id"].as_i64().unwrap();

    for who in [&bob, &s.visitor()] {
        for path in ["", "/markdown", "/file", "/pages/1", "/pages/1/image"] {
            assert_eq!(s.get(who, &format!("/documents/{id}{path}")).await.0, 404, "{path}");
        }
        assert_eq!(s.get(who, &format!("/documents/workspace/{ws}")).await.0, 404);
        assert_eq!(s.get(who, "/documents/workspace/1").await.1, json!([])); // l'espace commun ne l'a pas adopté
    }
    for (method, path, body) in [("DELETE", format!("/documents/{id}"), Value::Null), ("PATCH", format!("/documents/{id}"), json!({"display_name": "x"})),
                                 ("PUT", format!("/documents/{id}/access"), json!({"access": "workspace"})), ("GET", format!("/documents/{id}/access"), Value::Null),
                                 ("POST", format!("/rag/process/{id}"), Value::Null), ("POST", format!("/documents/corpus/{ws}"), Value::Null)] {
        assert_eq!(s.call(&bob, method, &path, body.clone()).await.0, 404, "{method} {path}");
        assert_eq!(s.call(&s.visitor(), method, &path, body).await.0, 401, "{method} {path}");
    }
    assert_eq!(s.upload(&bob, ws, "a.pdf", b"%PDF", "workspace").await.0, 404);
    assert_eq!(s.upload(&s.visitor(), 1, "a.pdf", b"%PDF", "workspace").await.0, 401);
    assert_eq!(s.fake.lock().unwrap().documents.len(), 1);
}

#[tokio::test]
async fn only_the_uploader_the_owner_or_the_admin_changes_a_document() {
    let s = site().await;
    let (admin, anne, bob) = (s.account("admin"), s.account("anne"), s.account("bob"));
    let id = s.upload(&anne, 1, "guide.pdf", b"%PDF guide", "workspace").await.1["id"].as_i64().unwrap();
    let path = format!("/documents/{id}");
    assert_eq!(s.call(&bob, "PATCH", &path, json!({"display_name": "Volé"})).await.0, 403);
    assert_eq!(s.call(&bob, "DELETE", &path, Value::Null).await.0, 403);
    assert_eq!(s.call(&bob, "PUT", &format!("{path}/access"), json!({"access": "restricted"})).await.0, 403);
    assert_eq!(s.get(&bob, &path).await.1["can_edit"], false);

    let (status, d) = s.call(&anne, "PATCH", &path, json!({"display_name": "  Mon   guide "})).await;
    assert_eq!((status, &d["display_name"], &d["original_filename"], &d["can_edit"]), (200, &json!("Mon guide"), &json!("guide.pdf"), &json!(true)));
    let source = json!({"title": "Dépistage", "publisher": "HAS", "url": "https://has.example"});
    let (status, d) = s.call(&anne, "PATCH", &path, source).await;
    assert_eq!((status, &d["title"], &d["publisher"], &d["display_name"]), (200, &json!("Dépistage"), &json!("HAS"), &json!("Mon guide")));
    let (_, d) = s.call(&anne, "PATCH", &path, json!({"date": "mars 2025", "display_name": ""})).await;
    assert_eq!((&d["title"], &d["date"], &d["display_name"]), (&json!("Dépistage"), &json!("mars 2025"), &json!("Dépistage"))); // le reste est gardé
    assert_eq!(s.call(&anne, "PATCH", &path, json!({"url": "javascript:alert(1)"})).await.0, 400);

    assert_eq!(s.call(&anne, "PUT", &format!("{path}/access"), json!({"access": "secret"})).await.0, 400);
    assert_eq!(s.call(&anne, "PUT", &format!("{path}/access"), json!({"access": "restricted"})).await, (200, json!({"document_id": id, "access": "restricted", "user_ids": []})));
    assert_eq!(s.get(&anne, &format!("{path}/access")).await.1["access"], "restricted");
    assert_eq!((s.get(&bob, &path).await.0, s.get(&s.visitor(), &path).await.0, s.get(&anne, &path).await.0, s.get(&admin, &path).await.0), (404, 404, 200, 200));
    // Déposer le même fichier ne donne pas accès au document restreint.
    let (status, refused) = s.upload(&bob, 1, "copie.pdf", b"%PDF guide", "workspace").await;
    assert!(status == 409 && refused["detail"].as_str().unwrap().contains("accès restreint"));
    assert_eq!(s.call(&admin, "DELETE", &path, Value::Null).await.0, 204);
    assert!(s.fake.lock().unwrap().documents.is_empty());
}

#[tokio::test]
async fn a_shared_file_leaves_the_library_with_its_last_space() {
    let s = site().await;
    let (_admin, anne, bob) = (s.account("admin"), s.account("anne"), s.account("bob"));
    let (first, second) = (s.space(&anne, &[]), s.space(&bob, &[]));
    let a = s.upload(&anne, first, "guide.pdf", b"%PDF guide", "workspace").await.1["id"].as_i64().unwrap();
    let b = s.upload(&bob, second, "guide.pdf", b"%PDF guide", "workspace").await.1["id"].as_i64().unwrap();
    assert_ne!(a, b);
    assert_eq!(s.call(&bob, "PATCH", &format!("/documents/{b}"), json!({"title": "Détourné"})).await.0, 403); // la source est commune
    assert_eq!(s.call(&bob, "PATCH", &format!("/documents/{b}"), json!({"display_name": "Chez Bob"})).await.0, 200); // le nom, non
    assert_eq!(s.get(&anne, &format!("/documents/{a}")).await.1["display_name"], "guide");

    assert_eq!(s.call(&anne, "DELETE", &format!("/documents/{a}"), Value::Null).await.0, 204);
    assert_eq!((s.get(&anne, &format!("/documents/{a}")).await.0, s.get(&bob, &format!("/documents/{b}")).await.0), (404, 200));
    assert_eq!(s.fake.lock().unwrap().documents.len(), 1);
    assert_eq!(s.call(&bob, "DELETE", &format!("/documents/{b}"), Value::Null).await.0, 204);
    assert!(s.fake.lock().unwrap().documents.is_empty());
    assert_eq!(s.app.db.one("SELECT COUNT(*) FROM workspace_documents", [], |r| r.get::<_, i64>(0)).unwrap(), Some(0));
}

#[tokio::test]
async fn uploads_are_checked() {
    let s = site().await;
    let (_admin, anne, reader) = (s.account("admin"), s.account("anne"), s.account("lecteur"));
    for (name, data, access, message) in [("notes.docx", &b"PK"[..], "workspace", "Format non pris en charge"), ("vide.pdf", b"", "workspace", "vide"),
                                          ("a.pdf", b"abime", "workspace", "endommagé"), ("a.pdf", b"%PDF", "tous", "accès")] {
        let (status, d) = s.upload(&anne, 1, name, data, access).await;
        assert!(status == 400 && d["detail"].as_str().unwrap().contains(message), "{d}");
    }
    assert_eq!(s.app.db.one("SELECT COUNT(*) FROM workspace_documents", [], |r| r.get::<_, i64>(0)).unwrap(), Some(0)); // rien ne reste d'un refus
    let (status, d) = s.upload(&anne, 1, "gros.pdf", &vec![b'a'; (100 << 20) + 1], "workspace").await;
    assert!(status == 413 && d["detail"].as_str().unwrap().contains("100 Mo"), "{status} {d}");

    let ws = s.space(&anne, &[(&reader, "viewer")]);
    assert_eq!(s.upload(&reader, ws, "a.pdf", b"%PDF", "workspace").await.0, 403);
    let (_, d) = s.upload(&anne, ws, "../../etc/Été.PDF", b"%PDF", "restricted").await;
    assert_eq!((&d["original_filename"], &d["file_type"], &d["access"]), (&json!("Été.PDF"), &json!("pdf"), &json!("restricted")));
    assert_eq!(s.get(&reader, &format!("/documents/{}", d["id"])).await.0, 404);
    let (status, again) = s.upload(&anne, ws, "copie.pdf", b"%PDF", "workspace").await;
    assert_eq!((status, &again["id"], &again["access"]), (200, &d["id"], &json!("restricted")));
}

#[tokio::test]
async fn pages_image_file_and_markdown() {
    let s = site().await;
    s.account("admin");
    s.fake.lock().unwrap().documents = vec![document("a", "Été 2024.pdf", "pret", 2, 2, 1)];
    let who = s.visitor();
    let id = s.get(&who, "/documents/workspace/1").await.1[0]["id"].as_i64().unwrap();
    assert_eq!(s.get(&who, &format!("/documents/{id}/pages/1")).await.1,
               json!({"document_id": id, "page": 1, "pages": 2, "text": "Texte de la page 1.", "visual_text": "**Seuils** (tableau)\n\n| a | b |", "summary": "Résumé", "read": true}));
    assert_eq!(s.get(&who, &format!("/documents/{id}/pages/2")).await.1["read"], false);
    assert_eq!(s.get(&who, &format!("/documents/{id}/pages/9")).await, (404, json!({"detail": "Page introuvable."})));

    let r = s.send(&who, "GET", &format!("/documents/{id}/pages/1/image"), "", "").await;
    assert_eq!((r.headers()["content-type"].to_str().unwrap(), r.headers()["cache-control"].to_str().unwrap()), ("image/jpeg", "private, max-age=300"));
    let r = s.send(&who, "GET", &format!("/documents/{id}/file"), "", "").await;
    assert_eq!(r.headers()["content-type"], "application/pdf");
    assert_eq!(r.headers()["content-disposition"], "inline; filename*=UTF-8''%C3%89t%C3%A9%202024.pdf");
    let r = s.send(&who, "GET", &format!("/documents/{id}/markdown"), "", "").await;
    let text = String::from_utf8(axum::body::to_bytes(r.into_body(), 9999).await.unwrap().to_vec()).unwrap();
    assert_eq!(text, "# Été 2024\n\n## Page 1\n\nTexte de la page 1.\n\n**Seuils** (tableau)\n\n| a | b |\n\n## Page 2\n\nTexte de la page 2.\n");
}

#[tokio::test]
async fn reading_resumes_and_is_watched_until_it_ends() {
    let s = site().await;
    let (_admin, anne) = (s.account("admin"), s.account("anne"));
    s.fake.lock().unwrap().documents = vec![document("a", "guide.pdf", "incomplet", 4, 4, 1)];
    let id = s.get(&anne, "/documents/workspace/1").await.1[0]["id"].as_i64().unwrap();
    assert_eq!(s.post(&s.visitor(), &format!("/rag/process/{id}")).await.0, 401);
    let (status, r) = s.post(&anne, &format!("/rag/process/{id}")).await;
    assert_eq!((status, &r["status"], &r["document_id"]), (200, &json!("indexing"), &json!(id)));
    s.post(&anne, &format!("/rag/process/{id}")).await; // un deuxième clic ne relance rien
    let count = |what: &str| s.fake.lock().unwrap().log.iter().filter(|l| *l == what).count();
    assert_eq!(count("POST /documents/a/resume"), 1);

    s.fake.lock().unwrap().documents[0]["status"] = "pret".into();
    let before = count("GET /documents");
    tokio::time::sleep(std::time::Duration::from_millis(11_500)).await;
    assert_eq!(count("GET /documents") - before, 1); // une seule relecture, puis plus rien
}

#[tokio::test]
async fn the_example_documents_belong_to_nobody() {
    let s = site().await;
    let (_admin, anne) = (s.account("admin"), s.account("anne"));
    let ws = s.space(&anne, &[]);
    assert_eq!(s.post(&anne, &format!("/documents/corpus/{ws}")).await, (200, json!({"added": 1})));
    assert_eq!(s.post(&anne, &format!("/documents/corpus/{ws}")).await, (200, json!({"added": 0})));
    assert_eq!(s.post(&anne, "/documents/corpus/1").await, (200, json!({"added": 1})));
    let d = s.get(&anne, "/documents/workspace/1").await.1[0].clone();
    assert_eq!((&d["example"], &d["uploaded_by"], &d["can_edit"]), (&json!(true), &Value::Null, &json!(false)));
    let mine = s.get(&anne, &format!("/documents/workspace/{ws}")).await.1[0]["id"].clone();
    assert_eq!(s.call(&anne, "PATCH", &format!("/documents/{mine}"), json!({"title": "Autre"})).await.0, 400);
    assert_eq!(s.call(&anne, "PATCH", &format!("/documents/{mine}"), json!({"display_name": "Autre"})).await.0, 200);
}
