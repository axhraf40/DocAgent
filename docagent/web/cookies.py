"""Cookies posés par le serveur. HttpOnly : aucun script de la page ne peut les lire."""
from __future__ import annotations

import secrets

SESSION_COOKIE = "docagent_session"
GUEST_COOKIE = "docagent_visiteur"
NONCE_COOKIE = "docagent_nonce"


def new_guest_token() -> str:
    return secrets.token_urlsafe(32)


def _name(request, name: str) -> str:
    # Le préfixe « __Host- » interdit à un autre sous-domaine de remplacer le cookie. Il exige HTTPS.
    return f"__Host-{name}" if request.url.scheme in ("https", "wss") else name


def read_cookie(request, name: str) -> str:
    return request.cookies.get(_name(request, name), "")


def set_cookie(response, request, name: str, value: str, seconds: int) -> None:
    response.set_cookie(_name(request, name), value, max_age=seconds, path="/", httponly=True, samesite="lax",
                        secure=request.url.scheme == "https")


def delete_cookie(response, request, name: str) -> None:
    set_cookie(response, request, name, "", 0)


def from_streamlit(cookies, name: str) -> str:
    """Même lecture depuis st.context.cookies."""
    return cookies.get(f"__Host-{name}") or cookies.get(name) or ""
