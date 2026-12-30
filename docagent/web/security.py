"""Protections appliquées à toutes les réponses du site."""
from __future__ import annotations

import re
from base64 import b64encode
from hashlib import sha256
from pathlib import Path

import streamlit as st
from secure import Secure
from secure.headers import (ContentSecurityPolicy, CrossOriginOpenerPolicy, PermissionsPolicy, ReferrerPolicy,
                            StrictTransportSecurity, XContentTypeOptions, XFrameOptions)
from secure.middleware import SecureASGIMiddleware
from starlette.middleware import Middleware
from starlette.middleware.trustedhost import TrustedHostMiddleware
from starlette.requests import HTTPConnection, Request
from starlette.responses import PlainTextResponse, RedirectResponse
from starlette.websockets import WebSocketClose

from .cookies import GUEST_COOKIE, SESSION_COOKIE, delete_cookie, new_guest_token, read_cookie, set_cookie

GOOGLE = "https://accounts.google.com/gsi/"
MEMBER_PATHS = ("/documents", "/history", "/compare")
PAGES = ("/ask", *MEMBER_PATHS)


def _headers(csp: ContentSecurityPolicy, referrer: ReferrerPolicy) -> Secure:
    return Secure(
        csp=csp.base_uri("'self'").object_src("'none'").frame_ancestors("'none'").form_action("'self'"),
        coop=CrossOriginOpenerPolicy().same_origin_allow_popups(),  # la fenêtre de Google doit pouvoir répondre
        permissions=PermissionsPolicy().camera().microphone().geolocation().payment().usb(),
        referrer=referrer,
        xcto=XContentTypeOptions().nosniff(),
        xfo=XFrameOptions().deny(),
    )


# Pages de connexion : aucun script dans la page, seulement notre fichier et celui de Google.
LOGIN_HEADERS = _headers(ContentSecurityPolicy().default_src("'self'").script_src("'self'", GOOGLE + "client")
                         .style_src("'self'", "'unsafe-inline'", GOOGLE + "style").frame_src(GOOGLE).connect_src("'self'", GOOGLE)
                         .img_src("'self'", "data:"),
                         ReferrerPolicy().no_referrer_when_downgrade())  # demandé par Google pour http://localhost


def _streamlit_scripts() -> list[str]:
    """Empreintes des scripts écrits dans la page de Streamlit : eux seuls sont acceptés, pas un script injecté."""
    page = (Path(st.__file__).parent / "static" / "index.html").read_bytes().decode("utf-8").replace("\r\n", "\n")
    scripts = re.findall(r"<script(?![^>]*\ssrc=)[^>]*>(.*?)</script>", page, re.DOTALL)
    return [f"'sha256-{b64encode(sha256(text.encode()).digest()).decode()}'" for text in scripts]


# Streamlit insère des styles et charge les composants depuis des adresses « blob: ».
APP_HEADERS = _headers(ContentSecurityPolicy().default_src("'self'").script_src("'self'", *_streamlit_scripts(), "blob:")
                       .style_src("'self'", "'unsafe-inline'").img_src("'self'", "data:", "blob:").font_src("'self'", "data:")
                       .connect_src("'self'", "blob:", "data:").worker_src("'self'", "blob:"),
                       ReferrerPolicy().same_origin())
HSTS = StrictTransportSecurity().max_age(31536000)


class SecurityHeaders:
    """Choisit la politique selon la page, et ajoute HSTS en HTTPS."""

    def __init__(self, app):
        self.login = SecureASGIMiddleware(app, secure=LOGIN_HEADERS)
        self.app = SecureASGIMiddleware(app, secure=APP_HEADERS)

    async def __call__(self, scope, receive, send):
        if scope["type"] != "http":
            return await self.app(scope, receive, send)

        async def with_hsts(message):
            if message["type"] == "http.response.start" and scope["scheme"] == "https":
                message["headers"].append((HSTS.header_name.lower().encode(), HSTS.header_value.encode()))
            await send(message)

        chosen = self.login if scope["path"] in ("/login", "/signup") or scope["path"].startswith("/auth/") else self.app
        await chosen(scope, receive, with_hsts)


class Gate:
    """Adresses de l'application : cookie du visiteur, et connexion exigée avant de charger une page réservée.

    La vue vérifie aussi l'utilisateur à chaque affichage : ce filtre n'est qu'une première barrière."""

    def __init__(self, app, accounts):
        self.app, self.accounts = app, accounts

    def _user(self, request: Request):
        return self.accounts.session_user(read_cookie(request, SESSION_COOKIE), request.headers.get("user-agent", ""))

    async def __call__(self, scope, receive, send):
        if scope["type"] == "websocket":
            # Streamlit accepte tout autre site ouvert sur localhost, quel que soit son port : on exige le nôtre.
            origin, host = (HTTPConnection(scope).headers.get(name, "") for name in ("origin", "host"))
            if origin not in (f"http://{host}", f"https://{host}"):
                return await WebSocketClose(1008)(scope, receive, send)
            return await self.app(scope, receive, send)
        if scope["type"] != "http":
            return await self.app(scope, receive, send)
        path = scope["path"].rstrip("/") or "/"
        if path == "/_stcore/metrics":
            return await PlainTextResponse("Page introuvable.", 404)(scope, receive, send)
        if path.startswith("/_stcore/upload_file") and scope["method"] != "OPTIONS" and not self._user(Request(scope)):
            return await PlainTextResponse("Connectez-vous pour ajouter un document.", 403)(scope, receive, send)
        if scope["method"] not in ("GET", "HEAD"):
            return await self.app(scope, receive, send)
        if path == "/":
            return await RedirectResponse("/ask", 303)(scope, receive, send)
        if path not in PAGES:
            return await self.app(scope, receive, send)
        request = Request(scope)
        token = read_cookie(request, SESSION_COOKIE)
        user = self._user(request)
        if user is None and path in MEMBER_PATHS:
            response = RedirectResponse(f"/login?next={path}", 303)
            return await response(scope, receive, send)

        async def with_cookies(message):
            if message["type"] == "http.response.start":
                cookies = PlainTextResponse()
                if token and user is None:
                    delete_cookie(cookies, request, SESSION_COOKIE)
                if not read_cookie(request, GUEST_COOKIE):
                    set_cookie(cookies, request, GUEST_COOKIE, new_guest_token(), 365 * 86400)
                message["headers"] = [*message["headers"], *((k, v) for k, v in cookies.raw_headers if k == b"set-cookie"),
                                      (b"cache-control", b"no-store")]
            await send(message)

        await self.app(scope, receive, with_cookies)


def same_origin(request: HTTPConnection) -> bool:
    """Refuse un formulaire envoyé depuis un autre site (CSRF)."""
    origin = request.headers.get("origin")
    if origin and origin != "null":
        return origin == f"{request.url.scheme}://{request.headers.get('host', '')}"
    return request.headers.get("sec-fetch-site") == "same-origin"


def middleware(settings, accounts) -> list[Middleware]:
    return [Middleware(SecurityHeaders), Middleware(TrustedHostMiddleware, allowed_hosts=settings.allowed_host_list, www_redirect=False),
            Middleware(Gate, accounts=accounts)]
