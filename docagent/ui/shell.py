"""Éléments communs aux trois vues."""
from __future__ import annotations

import streamlit as st

from .. import services as services_module
from ..accounts import User
from ..web.cookies import SESSION_COOKIE, from_streamlit

NOTICE = ("Assistant documentaire, ne remplace pas le jugement clinique. "
          "N'entrez aucune donnée de patient : les questions sont envoyées à un service externe.")


def notice() -> None:
    with st.container(key="notice"):
        st.caption(NOTICE)


def load_services():
    """Ouvre les services, ou explique pourquoi c'est impossible."""
    try:
        return services_module.get_services()
    except Exception as e:
        st.error("L'application n'a pas pu ouvrir ses données. Vérifiez qu'elle n'est pas déjà lancée "
                 "dans une autre fenêtre et que le serveur Qdrant répond.")
        st.code(str(e), language=None)
        st.stop()


def cookie(name: str) -> str:
    return from_streamlit(st.context.cookies, name)


def signed_in(services) -> User | None:
    """Compte de la session en cours, relu dans la base."""
    return services.accounts.session_user(cookie(SESSION_COOKIE), st.context.headers.get("User-Agent", ""))


def check_session() -> None:
    """À appeler au début d'un fragment ou d'une fenêtre : ils se réaffichent sans repasser par interface.py.

    Si la session a été fermée ailleurs, toute la page est relancée et ne montre plus rien du compte."""
    user = st.session_state.get("user")
    if user and user.provider != "guest" and signed_in(load_services()) != user:
        st.rerun()


def key_warning(services) -> bool:
    """Affiche l'absence de clé API. Rend True si les modèles sont utilisables."""
    if services.llm.ready:
        return True
    st.warning("Clé API absente. Renseignez `OPENROUTER_API_KEY` ou `NVIDIA_API_KEY` dans le fichier `.env`, puis relancez l'application.")
    return False


def go_to(page: str) -> None:
    st.switch_page(st.session_state["pages"][page])
