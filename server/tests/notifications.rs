//! Cloche, préférences par genre et flux en direct.
mod outils;
use std::time::Duration;

use axum::body::{Body, BodyDataStream};
use docagent_site::{App, notifications::Notice};
use futures::StreamExt;
use outils::*;
use serde_json::{Value, json};

const N: Value = Value::Null;

fn tell(app: &App, users: &[i64], kind: &str, title: &str, ws: Option<i64>, key: &str) {
    app.notify(users, Notice { kind, title: title.into(), body: "Détail".into(), workspace_id: ws, link: "/w/1/documents".into(), key: key.into(), ..Default::default() }).unwrap();
}
fn titles(v: &Value) -> Vec<String> { v["items"].as_array().unwrap().iter().map(|n| n["title"].as_str().unwrap().into()).collect() }

#[tokio::test]
async fn bell_from_arrival_to_deletion() {
    let site = site().await;
    let user = site.user(EMAIL);
    let mut b = site.signed_in(&user);
    assert_eq!(b.api("GET", "/notifications", N).await.json(), json!({"items": [], "more": false, "unread": 0, "unseen": 0}));
    tell(&site.app, &[user.id, user.id], "ingest.done", "a.pdf est prêt", Some(1), "");
    tell(&site.app, &[user.id], "ingest.failed", "b.pdf est illisible", Some(1), "");
    let r = b.api("GET", "/notifications", N).await.json();
    assert_eq!(titles(&r), ["b.pdf est illisible", "a.pdf est prêt"]);
    let first = &r["items"][0];
    assert!(first["level"] == "error" && first["read"] == false && first["count"] == 1 && first["body"] == "Détail" && first["link"] == "/w/1/documents" && first["workspace_id"] == 1 && first["data"] == json!({}));
    assert_eq!(b.api("GET", "/notifications/counts", N).await.json(), json!({"unread": 2, "unseen": 2}));
    assert_eq!(b.api("POST", "/notifications/seen", N).await.json(), json!({"unread": 2, "unseen": 0}));
    assert_eq!(b.api("POST", "/notifications/read", json!({"ids": [first["id"]], "read": true})).await.json(), json!({"changed": 1, "unread": 1, "unseen": 0}));
    assert_eq!(titles(&b.api("GET", "/notifications?unread=true", N).await.json()), ["a.pdf est prêt"]);
    assert_eq!(b.api("POST", "/notifications/read", json!({"ids": [first["id"]], "read": false})).await.json()["unread"], 2);
    assert_eq!(b.api("POST", "/notifications/read", json!({"ids": [], "read": true})).await.json()["changed"], 0);
    assert_eq!(b.api("POST", "/notifications/read", json!({"ids": null, "read": true})).await.json()["changed"], 2);
    let path = format!("/notifications/{}", first["id"]);
    assert_eq!((b.api("DELETE", &path, N).await.status, b.api("DELETE", &path, N).await.status), (204, 404));
}

#[tokio::test]
async fn pages_of_older_notifications() {
    let site = site().await;
    let user = site.user(EMAIL);
    let mut b = site.signed_in(&user);
    for i in 0..5 { tell(&site.app, &[user.id], "research.done", &format!("n{i}"), None, ""); }
    let one = b.api("GET", "/notifications?limit=3", N).await.json();
    assert_eq!((titles(&one), &one["more"]), (vec!["n4".into(), "n3".into(), "n2".into()], &json!(true)));
    let two = b.api("GET", &format!("/notifications?limit=3&before={}", one["items"][2]["id"]), N).await.json();
    assert_eq!((titles(&two), &two["more"]), (vec!["n1".into(), "n0".into()], &json!(false)));
}

#[tokio::test]
async fn same_key_makes_one_notification() {
    let site = site().await;
    let user = site.user(EMAIL);
    let mut b = site.signed_in(&user);
    tell(&site.app, &[user.id], "ingest.done", "a.pdf est prêt", Some(1), "ingest:1");
    tell(&site.app, &[user.id], "research.done", "Recherche terminée", None, "");
    tell(&site.app, &[user.id], "ingest.done", "b.pdf est prêt", Some(1), "ingest:1");
    let r = b.api("GET", "/notifications", N).await.json();
    assert_eq!(titles(&r), ["2 documents sont prêts", "Recherche terminée"]);
    assert_eq!(r["items"][0]["count"], 2);
    // Après lecture, une nouvelle série commence ; une limite du jour n'est annoncée qu'une fois.
    b.api("POST", "/notifications/read", json!({})).await;
    tell(&site.app, &[user.id], "ingest.done", "c.pdf est prêt", Some(1), "ingest:1");
    assert_eq!(titles(&b.api("GET", "/notifications?unread=true", N).await.json()), ["c.pdf est prêt"]);
    for _ in 0..2 { tell(&site.app, &[user.id], "budget", "Presque à la limite", None, "jour:80"); b.api("POST", "/notifications/read", json!({})).await; }
    assert_eq!(titles(&b.api("GET", "/notifications", N).await.json()).iter().filter(|t| *t == "Presque à la limite").count(), 1);
}

#[tokio::test]
async fn preferences_choose_what_arrives() {
    let site = site().await;
    let user = site.user(EMAIL);
    let mut b = site.signed_in(&user);
    b.api("PATCH", "/me/preferences", json!({"notify": {"ingest.done": false, "budget": false}})).await;
    tell(&site.app, &[user.id], "ingest.done", "a", None, "");
    tell(&site.app, &[user.id], "budget", "b", None, "");
    tell(&site.app, &[user.id], "genre.inconnu", "c", None, "");
    // Une limite atteinte est toujours signalée.
    site.app.notify(&[user.id], Notice { kind: "budget", title: "Limite atteinte".into(), data: json!({"level": "error"}), ..Default::default() }).unwrap();
    assert_eq!(titles(&b.api("GET", "/notifications", N).await.json()), ["Limite atteinte"]);
}

#[tokio::test]
async fn nobody_reads_the_notifications_of_another() {
    let site = site().await;
    let (_admin, lea, max) = (site.user("admin@example.com"), site.user(EMAIL), site.user("max@example.com"));
    let (mut l, mut m) = (site.signed_in(&lea), site.signed_in(&max));
    l.api("POST", "/workspaces", json!({"name": "Privé"})).await;
    l.api("POST", "/workspaces/2/members", json!({"email": "max@example.com"})).await;
    tell(&site.app, &[lea.id, max.id], "mcp.changed", "Outil modifié", Some(2), "");
    let id = l.api("GET", "/notifications", N).await.json()["items"][0]["id"].clone();
    assert_eq!(m.api("DELETE", &format!("/notifications/{id}"), N).await.status, 404);
    assert_eq!(m.api("POST", "/notifications/read", json!({"ids": [id]})).await.json()["changed"], 0);
    assert_eq!(l.api("GET", "/notifications/counts", N).await.json()["unread"], 1);
    // Retiré de l'espace : ses notifications disparaissent et les suivantes n'arrivent pas.
    l.api("DELETE", &format!("/workspaces/2/members/{}", max.id), N).await;
    assert_eq!(m.api("GET", "/notifications", N).await.json(), json!({"items": [], "more": false, "unread": 0, "unseen": 0}));
    tell(&site.app, &[max.id], "mcp.changed", "Secret", Some(2), "");
    let rows: i64 = site.app.db.one("SELECT COUNT(*) FROM notifications WHERE title = 'Secret'", [], |r| r.get(0)).unwrap().unwrap();
    assert_eq!(rows, 0);
    for (method, path) in [("GET", "/notifications"), ("GET", "/notifications/counts"), ("GET", "/notifications/stream"), ("POST", "/notifications/seen"), ("POST", "/notifications/read"), ("DELETE", "/notifications/1")] {
        assert_eq!(site.browser().api(method, path, json!({})).await.status, 401);
    }
}

async fn next(s: &mut BodyDataStream) -> Option<String> {
    tokio::time::timeout(Duration::from_secs(5), s.next()).await.expect("rien reçu").map(|b| String::from_utf8(b.unwrap().to_vec()).unwrap())
}

#[tokio::test]
async fn live_stream() {
    let site = site().await;
    let (lea, max) = (site.user(EMAIL), site.user("max@example.com"));
    let mut b = site.signed_in(&lea);
    let r = b.raw("GET", "/api/v1/notifications/stream", &[], Body::empty()).await;
    assert_eq!(r.headers()["content-type"], "text/event-stream");
    let mut s = r.into_body().into_data_stream();
    assert_eq!(next(&mut s).await.unwrap(), "event: hello\ndata: {\"live\":true,\"unread\":0,\"unseen\":0}\n\n");
    tell(&site.app, &[max.id], "research.done", "Pour Max", None, "");
    tell(&site.app, &[lea.id], "research.done", "Ligne 1\nevent: faux", None, "");
    let text = next(&mut s).await.unwrap();
    assert!(text.starts_with("event: notification\ndata: {") && text.contains("Ligne 1 event: faux") && text.matches('\n').count() == 3);
    assert!(next(&mut s).await.unwrap().contains("\"unread\":1"));
}

#[tokio::test(start_paused = true)]
async fn live_stream_ends_with_the_session() {
    let site = site().await;
    let mut b = site.signed_in(&site.user(EMAIL));
    let mut s = b.raw("GET", "/api/v1/notifications/stream", &[], Body::empty()).await.into_body().into_data_stream();
    assert!(s.next().await.unwrap().unwrap().starts_with(b"event: hello"));
    assert!(s.next().await.unwrap().unwrap().starts_with(b"event: counts")); // signe de vie
    site.app.accounts.close_session(&b.jar[docagent_site::caller::SESSION_COOKIE]).unwrap();
    assert!(s.next().await.is_none());
}
