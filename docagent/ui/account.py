"""Utilisateur de la page : compte connecté ou visiteur sans compte. Les formulaires sont dans docagent/web/login.py."""
from __future__ import annotations

from pathlib import Path

import streamlit as st

from ..accounts import GUEST, GUEST_QUESTIONS, User
from ..web.cookies import GUEST_COOKIE, SESSION_COOKIE
from . import history, shell
from . import text as t
from .jobs import Turn

_CSS = Path(__file__).with_name("account.css")


def current_user(services) -> User:
    """Relu à chaque affichage : une session fermée ailleurs ne laisse rien à l'écran."""
    st.html(_CSS)
    state = st.session_state
    user = shell.signed_in(services)
    before = state.get("user")
    if before and before.provider != "guest" and before != user:
        state.clear()
    if user:
        state["user"] = user
    return state.setdefault("user", GUEST)


def is_guest() -> bool:
    return getattr(st.session_state.get("user"), "provider", "") == "guest"


def _links(target: str = "") -> str:
    suffix = f"?next={target}" if target else ""
    return (f'<div class="links"><a class="link main" target="_self" href="/login{suffix}">Se connecter</a>'
            f'<a class="link" target="_self" href="/signup{suffix}">Créer un compte</a></div>')


def menu(services, user: User) -> None:
    with st.container(key="account"):
        if user.provider == "guest":
            st.html('<a class="link" target="_self" href="/login">Se connecter</a>')
            return
        with st.popover(t.escape_md(user.name), type="tertiary", icon=":material/account_circle:"):
            with st.container(key="account_details", gap=None):
                st.text(user.name)
                st.text(user.email)  # en Markdown, l'adresse deviendrait un lien
                if user.provider == "google":
                    st.text("Compte Google")
            st.button("Se déconnecter", key="sign_out", icon=":material/logout:", on_click=_sign_out, args=(services.accounts,))
            st.button("Se déconnecter partout", key="sign_out_all", icon=":material/devices:", type="tertiary",
                      on_click=_sign_out, args=(services.accounts, user))


def _sign_out(accounts, everywhere: User | None = None) -> None:
    """Ferme la session sur le serveur. Le cookie, devenu inutile, est effacé au prochain chargement."""
    if everywhere:
        accounts.close_all_sessions(everywhere)
    accounts.close_session(shell.cookie(SESSION_COOKIE))
    st.session_state.clear()


def members_only(render_page, title: str, reason: str, path: str):
    """Rend la vue pour un utilisateur connecté, et une invitation à se connecter pour un visiteur."""
    def render() -> None:
        if not is_guest():
            render_page()
            return
        with st.container(key="sheet"):
            st.title(title, anchor=False)
            st.markdown(reason)
            st.html(_links(path))
    return render


# Visiteur sans compte

def questions_left(services) -> int | None:
    """Questions encore possibles sans compte, ou None pour un utilisateur connecté."""
    return services.accounts.guest_left(shell.cookie(GUEST_COOKIE)) if is_guest() else None


def start_question(services, conversation: int | None):
    """À appeler avant de poser une question. Rend (autorisée, fonction à appeler quand la réponse est finie)."""
    if not is_guest():
        return True, history.recorder(services, conversation)
    token = shell.cookie(GUEST_COOKIE)
    guest = services.accounts.use_guest_question(token) if token else None
    if guest is None:
        return False, None
    st.session_state["user"] = guest
    record = history.recorder(services, conversation)

    def done(turn: Turn) -> None:
        if turn.status == "erreur":
            services.accounts.return_guest_question(token)
        record(turn)

    return True, done


def guest_notice(services) -> None:
    """Sous la zone de saisie : ce qui reste sans compte, ou l'invitation à se connecter."""
    left = questions_left(services)
    if left is None:
        return
    if left:
        with st.container(key="guest_left"):
            st.caption(f"Sans compte, il vous reste {t.plural(left, 'question')} sur {GUEST_QUESTIONS}.")
        return
    with st.container(key="guest_end", gap="small"):
        st.markdown(f"**Vous avez posé vos {GUEST_QUESTIONS} questions sans compte.** Connectez-vous pour continuer. "
                    "Cette conversation sera gardée dans votre historique.")
        st.html(_links())
