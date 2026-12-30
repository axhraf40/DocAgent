mod skills_common;
use docagent_site::skills::{lint, parse_md};
use serde_json::{Value, json};
use skills_common::{Person, Site, skill};

async fn submit(site: &Site, p: &Person, ws: i64, skill: &Value) -> (u16, Value) {
    site.call(p, "POST", "/catalog/submissions", json!({"workspace_id": ws, "skill_id": skill["id"], "note": "Première version"})).await
}

#[tokio::test]
async fn included_skills_are_published_and_valid() {
    let site = Site::new().await;
    let (admin, lea) = (site.person("admin"), site.person("lea"));
    let (status, out) = site.get(&lea, "/catalog/skills?workspace_id=1").await;
    let items = out["items"].as_array().unwrap();
    assert_eq!((status, items.len(), &out["is_admin"]), (200, 9, &json!(false)));
    for item in items {
        let (_, full) = site.get(&lea, &format!("/catalog/skills/{}", item["id"])).await;
        let content = parse_md(full["published"]["skill_md"].as_str().unwrap()).unwrap().0;
        let checks = lint(&content);
        assert!(checks.errors.is_empty() && checks.warnings.is_empty(), "{} : {checks:?}", content.name);
        assert_eq!(json!(content), full["published"]["snapshot"]);
        assert_eq!((&item["mine"], &item["installed"], &item["installs"]), (&json!(false), &json!(null), &json!(0)));
    }
    assert_eq!(site.get(&lea, "/catalog/skills?q=REVISION").await.1["items"][0]["name"], "plan-de-revision");
    assert_eq!(site.get(&admin, "/catalog/submissions?scope=all").await.1["submissions"], json!([]));
    assert_eq!(site.raw(None, "GET", "/catalog/skills", "application/json", vec![]).await.0, 401);
}

#[tokio::test]
async fn submission_review_install_update_takedown() {
    let site = Site::new().await;
    let (admin, lea, tom, vic) = (site.person("admin"), site.person("lea"), site.person("tom"), site.person("vic"));
    let ws = site.space(&[(&lea, "editor"), (&vic, "viewer")]);
    let other = site.space(&[(&tom, "owner"), (&vic, "viewer")]);
    let (_, s) = site.call(&lea, "POST", &format!("/workspaces/{ws}/skills"), skill("tri-des-effets", "personal")).await;
    assert_eq!(submit(&site, &vic, ws, &s).await.0, 403);
    assert_eq!(submit(&site, &tom, ws, &s).await.0, 404);
    let (status, v1) = submit(&site, &lea, ws, &s).await;
    assert_eq!((status, &v1["number"], &v1["status"]), (201, &json!(1), &json!("pending")));
    assert_eq!(submit(&site, &lea, ws, &s).await.0, 409, "même contenu déjà en attente");
    let (item, version) = (format!("/catalog/skills/{}", v1["item_id"]), format!("/catalog/versions/{}", v1["id"]));
    // En attente : visible de son auteur et de l'administrateur seulement.
    for (p, expected) in [(&lea, 200), (&admin, 200), (&tom, 404)] {
        assert_eq!(site.get(p, &version).await.0, expected);
        assert_eq!(site.get(p, &item).await.0, expected);
    }
    assert!(!site.get(&tom, "/catalog/skills").await.1.to_string().contains("tri-des-effets"));
    assert_eq!(site.get(&tom, "/catalog/submissions").await.1["submissions"], json!([]));
    assert_eq!(site.get(&lea, "/catalog/submissions?scope=all").await.0, 403);
    assert_eq!(site.get(&admin, "/catalog/submissions?scope=all&status=pending").await.1["submissions"].as_array().unwrap().len(), 1);
    // Seul l'administrateur décide.
    for action in ["publish", "reject"] { assert_eq!(site.call(&lea, "POST", &format!("{version}/{action}"), json!({"reason": "x"})).await.0, 403); }
    assert_eq!(site.call(&tom, "POST", &format!("{version}/withdraw"), json!({})).await.0, 404);
    let install = format!("/workspaces/{other}/catalog/skills/{}/install", v1["item_id"]);
    assert_eq!(site.call(&tom, "POST", &install, json!({})).await.0, 404, "pas encore publiée");
    let (_, seen) = site.get(&admin, &version).await;
    assert_eq!((&seen["hash_ok"], &seen["changes"][0]["change"], &seen["checks"]["errors"]), (&json!(true), &json!("added"), &json!([])));
    assert_eq!(site.call(&admin, "POST", &format!("{version}/reject"), json!({"reason": " "})).await.0, 422);
    assert_eq!(site.call(&admin, "POST", &format!("{version}/publish"), json!({"note": null})).await.1["status"], "published");
    assert_eq!(site.call(&admin, "POST", &format!("{version}/reject"), json!({"reason": "x"})).await.0, 409);
    // Le nom est à son auteur.
    let (_, same) = site.call(&tom, "POST", &format!("/workspaces/{other}/skills"), skill("tri-des-effets", "personal")).await;
    assert_eq!(submit(&site, &tom, other, &same).await.0, 409);
    // Installation.
    assert_eq!(site.call(&vic, "POST", &install, json!({})).await.0, 403);
    assert_eq!(site.call(&lea, "POST", &install, json!({})).await.0, 404);
    let (status, copy) = site.call(&tom, "POST", &install, json!({})).await;
    assert_eq!((status, &copy["source"], &copy["scope"], &copy["catalog"]["modified"]), (201, &json!("catalog"), &json!("workspace"), &json!(false)));
    assert_eq!(site.call(&tom, "POST", &install, json!({})).await.0, 409);
    // Nouvelle version : proposée, jamais appliquée seule.
    let mine = format!("/workspaces/{ws}/skills/{}", s["id"]);
    site.call(&lea, "PATCH", &mine, json!({"body": "1. Classe par fréquence.\n2. Ajoute la gravité."})).await;
    let (_, v2) = submit(&site, &lea, ws, &s).await;
    assert_eq!(site.call(&admin, "POST", &format!("/catalog/versions/{}/publish", v2["id"]), Value::Null).await.0, 200);
    let update = format!("/workspaces/{other}/skills/{}/catalog-update", copy["id"]);
    let (_, preview) = site.get(&vic, &update).await;
    assert_eq!((&preview["update_available"], &preview["version"], &preview["latest"]["number"], &preview["local_changes"]), (&json!(true), &json!(1), &json!(2), &json!([])));
    assert!(preview["changes"][0]["diff"].as_str().unwrap().contains("\n+2. Ajoute la gravité."), "{preview}");
    assert_eq!(site.call(&vic, "POST", &update, json!({"version_id": v2["id"]})).await.0, 403);
    assert_eq!(site.call(&lea, "POST", &update, json!({"version_id": v2["id"]})).await.0, 404);
    let (status, out) = site.call(&tom, "POST", &update, json!({"version_id": v1["id"]})).await;
    assert_eq!((status, &out["detail"]["code"]), (409, &json!("stale")));
    site.call(&tom, "PATCH", &format!("/workspaces/{other}/skills/{}", copy["id"]), json!({"body": "Ma version."})).await;
    assert_eq!(site.call(&tom, "POST", &update, json!({"version_id": v2["id"]})).await.1["detail"]["code"], "modified");
    let (status, out) = site.call(&tom, "POST", &update, json!({"version_id": v2["id"], "overwrite": true})).await;
    assert_eq!((status, &out["catalog"]["version"], &out["catalog"]["modified"]), (200, &json!(2), &json!(false)));
    assert_eq!(site.call(&tom, "POST", &update, json!({"version_id": v2["id"]})).await.0, 409);
    // Retrait et retour.
    assert_eq!(site.call(&lea, "POST", &format!("{item}/takedown"), json!({"reason": "x"})).await.0, 403);
    assert_eq!(site.call(&admin, "POST", &format!("{item}/takedown"), json!({"reason": "Erreur de dose"})).await.0, 200);
    assert_eq!(site.get(&tom, &item).await.0, 404);
    let (_, list) = site.get(&vic, &format!("/workspaces/{other}/catalog/installed")).await;
    assert_eq!((&list["installed"][0]["taken_down"], &list["installed"][0]["takedown_reason"], &list["installed"][0]["latest_version"]), (&json!(true), &json!("Erreur de dose"), &json!(null)));
    assert_eq!(site.get(&lea, &format!("/workspaces/{other}/catalog/installed")).await.0, 404);
    assert_eq!(submit(&site, &lea, ws, &s).await.0, 409);
    assert_eq!(site.call(&admin, "POST", &format!("{item}/restore"), json!({})).await.0, 200);
    assert_eq!(site.get(&tom, &item).await.0, 200);
}

#[tokio::test]
async fn common_space_installs_for_oneself() {
    let site = Site::new().await;
    let (admin, lea, tom) = (site.person("admin"), site.person("lea"), site.person("tom"));
    let id = site.get(&lea, "/catalog/skills").await.1["items"][0]["id"].clone();
    let install = format!("/workspaces/1/catalog/skills/{id}/install");
    assert_eq!(site.call(&lea, "POST", &install, json!({})).await.1["scope"], "personal");
    assert_eq!(site.call(&lea, "POST", &install, json!({})).await.0, 409);
    let installed = async |p: &Person| site.get(p, "/catalog/skills?workspace_id=1").await.1["items"][0]["installed"].is_object();
    assert!(installed(&lea).await && !installed(&tom).await && !installed(&admin).await);
    assert_eq!(site.call(&admin, "POST", &install, json!({})).await.1["scope"], "workspace");
    assert!(installed(&tom).await);
    // La copie partagée ne se met à jour que par l'administrateur.
    let can_edit = async |p: &Person| site.get(p, "/catalog/skills?workspace_id=1").await.1["items"][0]["installed"]["can_edit"].clone();
    assert_eq!((can_edit(&tom).await, can_edit(&lea).await, can_edit(&admin).await), (json!(false), json!(true), json!(true)));
    assert_eq!(site.get(&tom, &format!("/catalog/skills/{id}")).await.1["installs"], 2);
}

#[tokio::test]
async fn tampered_content_is_refused_and_withdraw_works() {
    let site = Site::new().await;
    let (admin, lea) = (site.person("admin"), site.person("lea"));
    let (_, s) = site.call(&lea, "POST", "/workspaces/1/skills", skill("essai-un", "personal")).await;
    let (_, v) = submit(&site, &lea, 1, &s).await;
    site.app.db.run("UPDATE catalog_skill_versions SET content = replace(content, 'fréquence', 'hasard') WHERE id = ?", [v["id"].as_i64()]).unwrap();
    let path = format!("/catalog/versions/{}", v["id"]);
    assert_eq!(site.get(&admin, &path).await.1["hash_ok"], false);
    assert_eq!(site.call(&admin, "POST", &format!("{path}/publish"), json!({})).await.0, 409);
    assert_eq!(site.call(&lea, "POST", &format!("{path}/withdraw"), json!({})).await.1["status"], "withdrawn");
    // Les connecteurs installés viennent de la table de mcp.rs.
    site.app.db.run("INSERT INTO mcp_servers (id, workspace_id, name, url, connector_id, created_at) VALUES (5, 1, 'pubmed', 'https://exemple.fr/mcp', 9, 0)", []).unwrap();
    assert_eq!(site.get(&lea, "/workspaces/1/catalog/installed").await.1["connectors"], json!([{"server_id": 5, "name": "pubmed", "item_id": 9}]));
}

#[tokio::test]
async fn the_canva_skill_is_withdrawn_from_an_older_site() {
    let site = Site::new().await;
    let (_, lea) = (site.person("admin"), site.person("lea"));
    let add = "INSERT INTO catalog_skills (name, submitted_by, created_at) VALUES (?, ?, 0)";
    site.app.db.run(add, rusqlite::params!["illustration", None::<i64>]).unwrap();
    assert_eq!(site.get(&lea, "/catalog/skills?workspace_id=1").await.1["items"].as_array().unwrap().len(), 9);
    let down: bool = site.app.db.one("SELECT taken_down_at IS NOT NULL FROM catalog_skills WHERE name = 'illustration'", [], |r| r.get(0)).unwrap().unwrap();
    assert!(down);
}
