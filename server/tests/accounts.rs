//! Règles des comptes, sessions et visiteurs, sans passer par les pages.
mod outils;
use docagent_site::accounts::User;
use outils::*;

#[tokio::test]
async fn accounts_and_passwords() {
    let site = site().await;
    let a = &site.app.accounts;
    let lea = a.create("  Léa  ", " Lea@Example.com ", "motdepassé").unwrap();
    assert_eq!((lea.name.as_str(), lea.email.as_str()), ("Léa", EMAIL));
    assert_eq!(a.verify(EMAIL, "motdepasse\u{301}").unwrap(), lea); // même accent, codé autrement
    assert!(a.create("Autre", EMAIL, PASSWORD).is_err() && a.create("", "b@c.fr", PASSWORD).is_err() && a.create("x", "pas-une-adresse", PASSWORD).is_err() && a.create("x", "b@c.fr", "court").is_err());
    let stored: Vec<u8> = site.app.db.one("SELECT password FROM users WHERE id = ?", [lea.id], |r| r.get(0)).unwrap().unwrap();
    assert!(stored.len() == 48 && !stored.windows(9).any(|w| w == b"motdepass"));
    assert_eq!(a.change_password(&lea, "faux", PASSWORD).unwrap_err().status, 403);
    a.change_password(&lea, "motdepassé", PASSWORD).unwrap();
    assert!(a.verify(EMAIL, PASSWORD).is_ok());
    assert!(a.change_password(&site.user("g@example.com"), "", PASSWORD).is_err()); // compte Google
}

#[tokio::test]
async fn sessions_expire_and_belong_to_one_browser() {
    let site = site().await;
    let (a, db, user) = (&site.app.accounts, &site.app.db, site.user(EMAIL));
    let open = |t: &str, browser: &str| a.session_user(t, browser).unwrap();
    let token = a.open_session(&user, "Firefox").unwrap();
    assert!(open(&token, "Firefox") == Some(user.clone()) && open(&token, "Chrome").is_none() && open("", "Firefox").is_none() && a.session_open(&token).unwrap());
    let raw: i64 = db.one("SELECT COUNT(*) FROM browser_sessions WHERE token_hash = ?", [&token], |r| r.get(0)).unwrap().unwrap();
    assert_eq!(raw, 0); // seule l'empreinte est gardée
    db.run("UPDATE browser_sessions SET seen_at = seen_at - 43201", []).unwrap(); // douze heures sans activité
    assert!(open(&token, "Firefox").is_none() && !a.session_open(&token).unwrap());
    let token = a.open_session(&user, "Firefox").unwrap();
    db.run("UPDATE browser_sessions SET expires_at = seen_at - 1", []).unwrap();
    assert!(open(&token, "Firefox").is_none() && !a.session_open(&token).unwrap());
}

#[tokio::test]
async fn first_account_is_the_administrator_and_guests_never_are() {
    let site = site().await;
    let a = &site.app.accounts;
    let guest = a.use_guest_question("jeton").unwrap().unwrap();
    let (first, second) = (site.user("a@example.com"), site.user("b@example.com"));
    assert!(guest.id < first.id && !a.is_admin(&guest).unwrap() && a.is_admin(&first).unwrap() && !a.is_admin(&second).unwrap());
    assert!(!a.is_admin(&User::guest()).unwrap());
}

#[tokio::test]
async fn a_guest_has_three_questions() {
    let site = site().await;
    let a = &site.app.accounts;
    for left in [2, 1, 0] { assert!(a.use_guest_question("jeton").unwrap().is_some()); assert_eq!(a.guest_left("jeton").unwrap(), left); }
    assert!(a.use_guest_question("jeton").unwrap().is_none() && a.use_guest_question("").is_err());
    a.return_guest_question("jeton").unwrap();
    assert_eq!(a.guest_left("jeton").unwrap(), 1);
}
