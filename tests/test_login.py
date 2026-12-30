"""Pages /login et /signup, cookies et protections du site, avec une vraie base temporaire et sans réseau."""
import re
import time
from types import SimpleNamespace

import pytest
from google.auth.exceptions import TransportError
from starlette.applications import Starlette
from starlette.responses import PlainTextResponse
from starlette.routing import Route, WebSocketRoute
from starlette.testclient import TestClient
from starlette.websockets import WebSocketDisconnect

from docagent.accounts import MAX_PER_ADDRESS, Accounts
from docagent.history import History
from docagent.ui.jobs import Turn
from docagent.web import login
from docagent.web.cookies import GUEST_COOKIE, SESSION_COOKIE
from docagent.web.login import MAX_BODY, LoginPages
from docagent.web.security import APP_HEADERS, middleware

EMAIL, PASSWORD = "lea@example.com", "correct-horse"
CLIENT = "123-abc.apps.googleusercontent.com"
HTTP, HTTPS = "http://localhost:8501", "https://localhost"


@pytest.fixture
def site(tmp_path):
    """Petit serveur avec les vraies pages de connexion et les vraies protections, sans Streamlit."""
    path = tmp_path / "docagent.db"
    accounts, history = Accounts(path), History(path)

    async def page(request):
        return PlainTextResponse("page")

    async def stream(websocket):
        await websocket.accept()
        await websocket.send_text("bonjour")
        await websocket.close()

    def client(base=HTTP, google="", browser="Firefox"):
        pages = LoginPages(accounts, history, google)
        routes = [*pages.routes(), WebSocketRoute("/_stcore/stream", stream),
                  Route("/{path:path}", page, methods=["GET", "POST", "PUT", "DELETE"])]
        app = Starlette(routes=routes, middleware=middleware(SimpleNamespace(allowed_host_list=["localhost"]), accounts))
        return TestClient(app, base_url=base, follow_redirects=False, headers={"user-agent": browser})

    return SimpleNamespace(accounts=accounts, history=history, client=client)


def send(client, path="/login", origin=None, **form):
    form = {"email": EMAIL, "password": PASSWORD} | form
    return client.post(path, data=form, headers={"origin": origin or str(client.base_url).rstrip("/")})


def cookie(response, name):
    return next((c for c in response.headers.get_list("set-cookie") if c.startswith(name + "=")), "")


def alert(response):
    found = re.search(r'role="alert">([^<]*)<', response.text)
    return found[1] if found else ""


# ---------- connexion ----------
def test_sign_up_opens_member_pages(site):
    client = site.client()
    assert client.get("/documents").headers["location"] == "/login?next=/documents"
    response = send(client, "/signup", name="Léa", next="/documents")
    assert (response.status_code, response.headers["location"]) == (303, "/documents")
    assert client.get("/documents").text == "page"
    assert client.get("/login?next=/history").headers["location"] == "/history"  # déjà connecté


@pytest.mark.parametrize("path", ["/documents", "/documents/", "/history", "/compare", "/%64ocuments"])
@pytest.mark.parametrize("method", ["GET", "HEAD"])
def test_visitor_is_sent_to_the_login_page(site, path, method):
    response = site.client().request(method, path)
    assert response.status_code == 303 and response.headers["location"].startswith("/login?next=/")


def test_home_leads_to_questions_and_gives_a_visitor_cookie(site):
    client = site.client()
    assert client.get("/").headers["location"] == "/ask"
    first = client.get("/ask")
    assert "HttpOnly" in cookie(first, GUEST_COOKIE) and "no-store" in first.headers["cache-control"]
    assert not cookie(client.get("/ask"), GUEST_COOKIE)


def test_wrong_password_and_unknown_address_give_the_same_answer(site):
    site.accounts.create("Léa", EMAIL, PASSWORD)
    known, unknown = send(site.client(), password="mauvais-mot"), send(site.client(), email="max@example.com")
    assert known.status_code == unknown.status_code == 400
    assert alert(known) == alert(unknown) == "Adresse ou mot de passe incorrect."
    assert not cookie(known, SESSION_COOKIE)


def test_five_failures_lock_the_account(site):
    site.accounts.create("Léa", EMAIL, PASSWORD)
    for _ in range(5):
        send(site.client(), password="mauvais-mot")
    assert "Trop d" in alert(send(site.client()))


def test_attempts_are_limited_by_address(site):
    client = site.client()
    for i in range(MAX_PER_ADDRESS):
        assert "incorrect" in alert(send(client, email=f"u{i}@example.com"))
    site.accounts.create("Léa", EMAIL, PASSWORD)
    assert "Trop d" in alert(send(client))


# ---------- cookies ----------
def test_cookie_over_http(site):
    text = cookie(send(site.client(), "/signup", name="Léa"), SESSION_COOKIE)
    assert "HttpOnly" in text and "SameSite=lax" in text and "Path=/" in text and "Secure" not in text


def test_cookie_over_https_is_secure_and_tied_to_the_host(site):
    client = site.client(HTTPS)
    text = cookie(send(client, "/signup", name="Léa"), f"__Host-{SESSION_COOKIE}")
    assert "HttpOnly" in text and "SameSite=lax" in text and "Secure" in text and "Domain" not in text
    assert client.get("/history").text == "page"
    # Sans le préfixe, le même jeton n'est pas lu.
    plain = text.split(";")[0].removeprefix("__Host-")
    assert site.client(HTTPS).get("/history", headers={"cookie": plain}).status_code == 303


def test_login_renews_the_token_and_closes_the_old_one(site):
    client = site.client()
    send(client, "/signup", name="Léa")
    old = client.cookies[SESSION_COOKIE]
    send(client)
    new = client.cookies[SESSION_COOKIE]
    assert new != old
    assert site.accounts.session_user(old, "Firefox") is None and site.accounts.session_user(new, "Firefox").email == EMAIL


def test_token_chosen_before_login_is_never_accepted(site):
    client = site.client()
    client.cookies.set(SESSION_COOKIE, "choisi-par-un-autre")
    send(client, "/signup", name="Léa")
    assert site.accounts.session_user("choisi-par-un-autre", "Firefox") is None


def test_stolen_cookie_is_refused_in_another_browser(site):
    client = site.client()
    send(client, "/signup", name="Léa")
    stolen = {"cookie": f"{SESSION_COOKIE}={client.cookies[SESSION_COOKIE]}"}
    assert site.client().get("/history", headers=stolen).status_code == 200
    assert site.client(browser="Autre").get("/history", headers=stolen).status_code == 303


def test_closed_session_is_refused_and_its_cookie_deleted(site):
    client = site.client()
    send(client, "/signup", name="Léa")
    site.accounts.close_session(client.cookies[SESSION_COOKIE])
    assert client.get("/history").status_code == 303
    assert "Max-Age=0" in cookie(client.get("/ask"), SESSION_COOKIE)


# ---------- requêtes hostiles ----------
@pytest.mark.parametrize("headers", [{}, {"origin": "https://evil.example"}, {"origin": "http://localhost:3000"}, {"origin": "null"},
                                     {"origin": "https://localhost:8501"}, {"sec-fetch-site": "same-site"}])
@pytest.mark.parametrize("path", ["/login", "/signup", "/auth/google"])
def test_form_from_another_site_is_refused(site, headers, path):
    site.accounts.create("Léa", EMAIL, PASSWORD)
    response = site.client().post(path, data={"name": "x", "email": EMAIL, "password": PASSWORD}, headers=headers)
    assert response.status_code == 403 and not cookie(response, SESSION_COOKIE)


@pytest.mark.parametrize("target", ["https://evil.example", "//evil.example", "/\\evil.example", "javascript:alert(1)", "/ask\r\nX: y",
                                    "/documents@evil.example", '"><script>'])
def test_next_only_accepts_pages_of_the_site(site, target):
    client = site.client()
    page = client.get("/login", params={"next": target}).text
    assert "evil" not in page and '"><script>' not in page
    assert send(client, "/signup", name="Léa", next=target).headers["location"] == "/ask"


def test_typed_text_is_escaped(site):
    bad = '"><script>alert(1)</script>'
    page = send(site.client(), "/signup", name=bad, email=bad).text
    assert "<script>alert" not in page and page.count("&quot;&gt;&lt;script&gt;alert(1)") == 2
    assert PASSWORD not in page


def test_wrong_host_is_refused(site):
    for path in ("/login", "/ask"):
        assert site.client().get(path, headers={"host": "evil.example"}).status_code == 400


def test_long_body_is_refused(site):
    assert send(site.client(), name="x" * MAX_BODY).status_code == 413


def test_security_headers(site):
    client = site.client()
    for path in ("/login", "/ask", "/documents", "/auth/login.css"):
        headers = client.get(path).headers
        policy = headers["content-security-policy"]
        assert "frame-ancestors 'none'" in policy and "object-src 'none'" in policy and "form-action 'self'" in policy
        assert (headers["x-frame-options"], headers["x-content-type-options"]) == ("DENY", "nosniff")
        assert "strict-transport-security" not in headers
        scripts = re.search(r"script-src ([^;]*)", policy)[1]
        assert "unsafe" not in scripts and "ws:" not in policy
    assert "max-age=31536000" in site.client(HTTPS).get("/login").headers["strict-transport-security"]
    assert client.get("/login").headers["cache-control"] == "no-store"


def test_streamlit_inline_scripts_are_allowed_by_their_hash():
    """Sans cette empreinte, la page de Streamlit ne démarre pas."""
    assert "'sha256-" in APP_HEADERS.headers["Content-Security-Policy"]


@pytest.mark.parametrize("origin", ["https://evil.example", "http://localhost:3000", "http://127.0.0.1:8501", "null", None])
def test_websocket_from_another_site_is_refused(site, origin):
    headers = {"host": "localhost:8501"} | ({"origin": origin} if origin else {})
    with pytest.raises(WebSocketDisconnect):
        with site.client().websocket_connect("/_stcore/stream", headers=headers):
            pass


def test_websocket_of_the_site_is_accepted(site):
    with site.client().websocket_connect("/_stcore/stream", headers={"host": "localhost:8501", "origin": HTTP}) as ws:
        assert ws.receive_text() == "bonjour"


def test_only_members_can_send_files(site):
    client, path = site.client(), "/_stcore/upload_file/session/fichier"
    assert client.put(path, content=b"x").status_code == 403
    assert client.delete(path).status_code == 403
    send(client, "/signup", name="Léa")
    assert client.put(path, content=b"x").status_code == 200


def test_server_figures_are_not_public(site):
    assert site.client().get("/_stcore/metrics").status_code == 404


# ---------- visiteur ----------
def test_guest_conversation_follows_the_new_account(site):
    client = site.client()
    client.get("/ask")
    guest = site.accounts.use_guest_question(client.cookies[GUEST_COOKIE])
    number = site.history.save(guest.id, None, Turn("Un ?", text="Oui", status="termine"))
    assert send(client, "/signup", name="Léa").headers["location"] == f"/ask?conversation={number}"
    user = site.accounts.session_user(client.cookies[SESSION_COOKIE], "Firefox")
    assert [c.title for c in site.history.list(user.id)] == ["Un ?"] and site.history.list(guest.id) == []
    # Une réponse encore en cours pendant la connexion arrive aussi dans le compte.
    site.history.save(guest.id, None, Turn("Deux ?", text="Oui", status="termine"))
    assert len(site.history.list(user.id)) == 2

    # Une autre personne qui se connecte ensuite dans ce navigateur ne reçoit rien.
    send(client, "/signup", name="Max", email="max@example.com")
    other = site.accounts.session_user(client.cookies[SESSION_COOKIE], "Firefox")
    assert other.id != user.id and site.history.list(other.id) == []


# ---------- Google ----------
CLAIMS = {"email": EMAIL, "email_verified": True, "name": "Léa G.", "nonce": "n1"}


def google(site, monkeypatch, claims=None, error=None):
    """Remplace la vérification faite auprès de Google par une réponse choisie."""
    def verify(credential, request, audience, clock_skew_in_seconds=0):
        assert (credential, audience) == ("jeton", CLIENT)
        if error:
            raise error
        return claims
    monkeypatch.setattr(login.id_token, "verify_oauth2_token", verify)
    return LoginPages(site.accounts, site.history, CLIENT).google_user("jeton", "n1")


def test_google_account_is_separate_from_the_local_one(site, monkeypatch):
    local = site.accounts.create("Léa", EMAIL, PASSWORD)
    user = google(site, monkeypatch, CLAIMS)
    assert user.provider == "google" and user.id != local.id and google(site, monkeypatch, CLAIMS) == user


@pytest.mark.parametrize("change", [{"email_verified": False}, {"email_verified": "true"}, {"email": ""}, {"nonce": "n2"}, {"nonce": None}])
def test_unconfirmed_google_identity_is_refused(site, monkeypatch, change):
    with pytest.raises(ValueError):
        google(site, monkeypatch, CLAIMS | change)


@pytest.mark.parametrize("error, text", [(ValueError("Token expired"), "confirmer votre identité"), (TransportError("réseau"), "injoignable")])
def test_google_errors_are_readable(site, monkeypatch, error, text):
    with pytest.raises(ValueError, match=text):
        google(site, monkeypatch, error=error)


def test_forged_token_is_refused_by_the_real_check(site, monkeypatch):
    """Vraie vérification, avec un jeton signé par une autre clé que celles de Google."""
    from cryptography.hazmat.primitives import serialization
    from cryptography.hazmat.primitives.asymmetric import rsa
    from google.auth import crypt, jwt

    def public(key):
        return key.public_key().public_bytes(serialization.Encoding.PEM, serialization.PublicFormat.SubjectPublicKeyInfo).decode()

    key, other = (rsa.generate_private_key(public_exponent=65537, key_size=2048) for _ in range(2))
    pem = key.private_bytes(serialization.Encoding.PEM, serialization.PrivateFormat.TraditionalOpenSSL, serialization.NoEncryption())
    now = int(time.time())
    claims = CLAIMS | {"iss": "https://accounts.google.com", "aud": CLIENT, "iat": now, "exp": now + 600}
    token = lambda **change: jwt.encode(crypt.RSASigner.from_string(pem, "k1"), claims | change).decode()
    pages = LoginPages(site.accounts, site.history, CLIENT)

    certs = {"k1": public(key)}
    monkeypatch.setattr(login.id_token, "_fetch_certs", lambda request, url: certs)
    assert pages.google_user(token(), "n1").email == EMAIL
    for bad in (token(aud="autre"), token(iss="https://autre.example"), token(iat=now - 900, exp=now - 600), "abc", ""):
        with pytest.raises(ValueError, match="confirmer votre identité"):
            pages.google_user(bad, "n1")
    with pytest.raises(ValueError, match="expiré"):
        pages.google_user(token(), "")  # aucun cookie : la connexion n'a pas commencé dans ce navigateur
    certs["k1"] = public(other)
    with pytest.raises(ValueError, match="confirmer votre identité"):
        pages.google_user(token(), "n1")


def test_google_sign_in_through_the_page(site, monkeypatch):
    client = site.client(google=CLIENT)
    page = client.get("/login")
    nonce = re.search(r'data-nonce="([^"]+)"', page.text)[1]
    assert "HttpOnly" in cookie(page, "docagent_nonce") and f'data-client="{CLIENT}"' in page.text
    monkeypatch.setattr(login.id_token, "verify_oauth2_token", lambda *args, **kwargs: CLAIMS | {"nonce": nonce})
    response = client.post("/auth/google", data={"credential": "jeton", "next": "/history"}, headers={"origin": HTTP})
    assert response.headers["location"] == "/history" and "Max-Age=0" in cookie(response, "docagent_nonce")
    again = client.post("/auth/google", data={"credential": "jeton"}, headers={"origin": HTTP})
    assert again.status_code == 400  # le même jeton ne sert pas deux fois


def test_google_button_needs_a_client_id(site):
    assert "data-client" not in site.client().get("/login").text
    response = site.client().post("/auth/google", data={"credential": "jeton"}, headers={"origin": HTTP})
    assert "configurée" in response.text and response.status_code == 400
