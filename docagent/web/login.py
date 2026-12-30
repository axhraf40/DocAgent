"""Pages /login et /signup, et connexion avec Google. Elles sont écrites en HTML, en dehors de Streamlit."""
from __future__ import annotations

import hmac
import logging
import secrets
from html import escape
from pathlib import Path
from urllib.parse import parse_qs

from google.auth.exceptions import GoogleAuthError, TransportError
from google.auth.transport.requests import Request as GoogleRequest
from google.oauth2 import id_token
from starlette.concurrency import run_in_threadpool
from starlette.requests import Request
from starlette.responses import FileResponse, HTMLResponse, RedirectResponse, Response
from starlette.routing import Route

from ..accounts import MIN_PASSWORD, SESSION_DAYS, User
from .cookies import GUEST_COOKIE, NONCE_COOKIE, SESSION_COOKIE, delete_cookie, read_cookie, set_cookie
from .security import MEMBER_PATHS, PAGES, same_origin

log = logging.getLogger(__name__)
_HERE = Path(__file__).parent
_UI = _HERE.parent / "ui"
_EXAMPLE = (_HERE / "example.html").read_text(encoding="utf-8")  # fiche mémo de la HAS livrée avec l'application, page 3
MAX_BODY = 16_384
REASONS = {"/documents": "Connectez-vous pour voir et ajouter des documents.",
           "/history": "Connectez-vous pour garder et retrouver vos conversations.",
           "/compare": "Connectez-vous pour comparer les deux approches."}
INTRO = "Interrogez vos documents de santé et retrouvez la page d'où vient chaque réponse."


def _next(value: str) -> str:
    """Page à ouvrir ensuite. Seules celles du site sont acceptées, jamais une adresse extérieure."""
    return value if value in PAGES else "/ask"


class LoginPages:
    def __init__(self, accounts, history, client_id: str = ""):
        self.accounts, self.history, self.client_id = accounts, history, client_id.strip()

    def routes(self) -> list[Route]:
        return [Route("/login", self.login, methods=["GET", "POST"]), Route("/signup", self.signup, methods=["GET", "POST"]),
                Route("/auth/google", self.google, methods=["POST"]),
                Route("/auth/login.css", lambda _: FileResponse(_HERE / "login.css", media_type="text/css")),
                Route("/auth/login.js", lambda _: FileResponse(_HERE / "login.js", media_type="text/javascript")),
                Route("/auth/logo.svg", lambda _: FileResponse(_UI / "logo.svg", media_type="image/svg+xml")),
                Route("/auth/icon.svg", lambda _: FileResponse(_UI / "icon.svg", media_type="image/svg+xml"))]

    async def login(self, request: Request) -> Response:
        if request.method == "GET":
            return await self._show(request)

        def check(form) -> User:
            user = self.accounts.verify(form.get("email", ""), form.get("password", "")[:1024])
            if user is None:
                raise ValueError("Adresse ou mot de passe incorrect.")
            return user

        return await self._submit(request, check)

    async def signup(self, request: Request) -> Response:
        if request.method == "GET":
            return await self._show(request)
        return await self._submit(request, lambda form: self.accounts.create(
            form.get("name", ""), form.get("email", ""), form.get("password", "")[:1024]))

    async def google(self, request: Request) -> Response:
        nonce = read_cookie(request, NONCE_COOKIE)
        return await self._submit(request, lambda form: self.google_user(form.get("credential", ""), nonce))

    def google_user(self, credential: str, nonce: str) -> User:
        """Vérifie le jeton de Google : signature, destinataire, durée, navigateur d'origine et adresse."""
        if not self.client_id:
            raise ValueError("La connexion avec Google n'est pas configurée.")
        try:
            claims = id_token.verify_oauth2_token(credential, GoogleRequest(), self.client_id, clock_skew_in_seconds=10)
        except TransportError:
            raise ValueError("Google est injoignable. Réessayez, ou utilisez votre adresse e-mail.") from None
        except (ValueError, GoogleAuthError) as e:
            log.warning("Jeton Google refusé : %s", type(e).__name__)
            raise ValueError("Google n'a pas pu confirmer votre identité. Réessayez.") from None
        if not nonce or not hmac.compare_digest(str(claims.get("nonce", "")).encode(), nonce.encode()):
            raise ValueError("Cette connexion Google a expiré. Réessayez.")
        if claims.get("email_verified") is not True or not claims.get("email"):
            raise ValueError("Google n'a pas confirmé l'adresse de ce compte. Choisissez-en un autre.")
        return self.accounts.google(claims["email"], claims.get("name") or "")

    async def _submit(self, request: Request, check) -> Response:
        if not same_origin(request):
            return await self._show(request, "Ce formulaire ne vient pas de cette page. Réessayez.", status=403)
        body = b""
        async for part in request.stream():
            body += part
            if len(body) > MAX_BODY:
                return HTMLResponse("Requête trop longue.", 413)
        form = {k: v[0] for k, v in parse_qs(body.decode("utf-8", "replace")).items()}

        def attempt() -> User:
            self.accounts.count_address(request.client.host if request.client else "inconnue")
            return check(form)

        try:
            user = await run_in_threadpool(attempt)
        except ValueError as e:
            return await self._show(request, str(e), form, 400)
        return await run_in_threadpool(self._enter, request, user, _next(form.get("next", "")))

    def _enter(self, request: Request, user: User, target: str) -> Response:
        """Ouvre une session neuve, ferme l'ancienne et reprend la conversation commencée sans compte."""
        self.accounts.close_session(read_cookie(request, SESSION_COOKIE))
        guest = self.accounts.release_guest(read_cookie(request, GUEST_COOKIE))
        if guest:
            conversation = self.history.transfer(guest, user.id)
            if conversation and target == "/ask":
                target = f"/ask?conversation={conversation}"
        response = RedirectResponse(target, 303)
        token = self.accounts.open_session(user, request.headers.get("user-agent", ""))
        set_cookie(response, request, SESSION_COOKIE, token, SESSION_DAYS * 86400)
        delete_cookie(response, request, NONCE_COOKIE)
        return response

    async def _show(self, request: Request, error: str = "", form: dict | None = None, status: int = 200) -> Response:
        form = form or {}
        target = _next(form.get("next") or request.query_params.get("next", ""))
        if status == 200 and self.accounts.session_user(read_cookie(request, SESSION_COOKIE), request.headers.get("user-agent", "")):
            return RedirectResponse(target, 303)
        nonce = secrets.token_urlsafe(24)
        response = HTMLResponse(self._html(request.url.path == "/signup", target, nonce, error, form), status,
                                headers={"cache-control": "no-store"})
        if self.client_id:
            set_cookie(response, request, NONCE_COOKIE, nonce, 3600)
        return response

    def _html(self, creating: bool, target: str, nonce: str, error: str, form: dict) -> str:
        title = "Créer un compte" if creating else "Se connecter"
        hidden = f'<input type="hidden" name="next" value="{target}">'
        google = f"""
      <div class="google" data-client="{escape(self.client_id)}" data-nonce="{nonce}"></div>
      <form id="google" method="post" action="/auth/google" hidden><input type="hidden" name="credential">{hidden}</form>
      <div class="or">ou avec une adresse e-mail</div>""" if self.client_id else ""
        name = f"""
        <label>Nom<input name="name" autocomplete="name" maxlength="80" required value="{escape(form.get('name', ''))}"></label>""" if creating else ""
        password = f"Mot de passe, {MIN_PASSWORD} caractères au moins" if creating else "Mot de passe"
        rules = f'autocomplete="new-password" minlength="{MIN_PASSWORD}"' if creating else 'autocomplete="current-password"'
        hint = ("""
        <p class="hint">Gardez-le bien : DocAgent n'envoie pas d'e-mail et ne peut pas le retrouver.</p>""" if creating else "")
        question, other, label = (("Vous avez déjà un compte ?", "/login", "Se connecter") if creating
                                  else ("Pas encore de compte ?", "/signup", "Créer un compte"))
        suffix = f"?next={target}" if target in MEMBER_PATHS else ""
        alert = f"""
      <p class="error" role="alert">{escape(error)}</p>""" if error else ""
        return f"""<!doctype html>
<html lang="fr">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}, DocAgent</title>
<link rel="icon" href="/auth/icon.svg" type="image/svg+xml">
<link rel="stylesheet" href="/auth/login.css">
<script src="/auth/login.js" defer></script>
</head>
<body>
<header><a href="/ask"><img src="/auth/logo.svg" alt="DocAgent"></a><a href="/ask">Continuer sans compte</a></header>
<main>
  <section class="form">
    <div>
      <h1>{title}</h1>
      <p class="intro">{REASONS.get(target, INTRO)}</p>{alert}{google}
      <form method="post">{hidden}{name}
        <label>Adresse e-mail<input name="email" type="email" autocomplete="username" maxlength="254" required value="{escape(form.get('email', ''))}"></label>
        <label>{password}<input name="password" type="password" maxlength="128" required {rules}></label>{hint}
        <button>{"Créer le compte" if creating else "Se connecter"}</button>
      </form>
      <p class="switch">{question} <a href="{other}{suffix}">{label}</a></p>
    </div>
  </section>
  <section class="example"><div>
{_EXAMPLE}  </div></section>
</main>
</body>
</html>"""
