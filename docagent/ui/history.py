"""Vue Historique : retrouver, rouvrir, renommer ou supprimer une conversation."""
from __future__ import annotations

from datetime import datetime, timedelta
from itertools import groupby
from pathlib import Path
from zoneinfo import ZoneInfo

import streamlit as st

from ..history import Conversation
from . import shell, viewer
from . import text as t
from .jobs import Turn

CSS = Path(__file__).with_name("history.css")
PER_PAGE = 50
DAYS = ("lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche")
MONTHS = ("janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre",
          "décembre")


def user_id() -> int:
    return getattr(st.session_state.get("user"), "id", 0)


def recorder(services, conversation: int | None = None):
    """Rend la fonction à passer à jobs.start(on_done=...). À appeler depuis la page, avant de lancer le fil :
    l'utilisateur et la conversation sont retenus ici, car le fil n'a pas accès à la session."""
    history = getattr(services, "history", None)
    if history is None:
        return None
    user = user_id()
    if conversation and not history.owns(user, conversation):  # supprimée entre-temps dans un autre onglet
        conversation = None

    def record(turn: Turn) -> None:
        nonlocal conversation  # les deux réponses d'une comparaison vont dans la même conversation
        if not turn.forget:
            conversation = history.save(user, conversation, turn) or conversation
            turn.conversation = conversation

    return record


def period(at: datetime, now: datetime) -> str:
    days = (now.date() - at.date()).days
    if days <= 0:
        return "Aujourd'hui"
    if days == 1:
        return "Hier"
    return "7 derniers jours" if days <= 7 else "Plus ancien"


def when(at: datetime, now: datetime) -> str:
    if now.date() - at.date() <= timedelta(days=1):
        return f"{at:%H:%M}"
    day = f"{'1er' if at.day == 1 else at.day} {MONTHS[at.month - 1]}"
    if now.date() - at.date() <= timedelta(days=7):
        return f"{DAYS[at.weekday()]} {day}"
    return f"{day} {at.year}"


def _zone() -> ZoneInfo | None:
    """Fuseau du navigateur. None = celui du serveur."""
    try:
        return ZoneInfo(st.context.timezone)
    except Exception:
        return None


def _forget(conversation_id: int | None = None) -> None:
    """Vide les vues qui affichent ce qui vient d'être supprimé (None = tout), et abandonne la réponse en cours."""
    for key in ("turns", "compare"):
        turns: list[Turn] = st.session_state.get(key, [])
        current = {x.conversation for x in turns}
        if key == "turns":
            current.add(st.session_state.get("conversation"))
        if conversation_id is None or conversation_id in current:
            for turn in turns:
                turn.forget = turn.cancelled = True
            st.session_state[key] = []
            if key == "turns":
                st.session_state["conversation"] = None


def _open(services, conversation: Conversation) -> None:
    current: list[Turn] = st.session_state.get("turns", [])
    if st.session_state.get("conversation") == conversation.id and any(x.running for x in current):
        shell.go_to("questions")  # une réponse est en cours d'écriture : ne pas la remplacer
    turns = services.history.load(user_id(), conversation.id)
    if not turns:  # supprimée dans un autre onglet
        st.rerun()
    if conversation.comparison:
        st.session_state.update(compare=turns, compare_question=turns[0].question)
        shell.go_to("comparaison")
    st.session_state.update(turns=turns, conversation=conversation.id)
    sources = viewer.shown_sources(turns[-1])
    if sources:
        viewer.open_source(sources[0])
    shell.go_to("questions")


@st.dialog("Renommer la conversation")
def _rename(services, conversation: Conversation) -> None:
    shell.check_session()
    with st.form(f"rename_{conversation.id}", border=False):
        title = st.text_input("Titre", conversation.title, max_chars=80)
        if st.form_submit_button("Enregistrer", type="primary"):
            try:
                services.history.rename(user_id(), conversation.id, title)
            except ValueError as e:
                st.error(str(e))
            else:
                st.rerun()


@st.dialog("Supprimer cette conversation ?")
def _confirm_delete(services, conversation: Conversation) -> None:
    shell.check_session()
    st.markdown(f"« {t.escape_md(conversation.title)} » et ses réponses seront effacées. Les documents restent dans la bibliothèque.")
    with st.container(horizontal=True):
        if st.button("Supprimer", key="confirm_delete", type="primary"):
            services.history.delete(user_id(), conversation.id)
            _forget(conversation.id)
            st.rerun()
        if st.button("Annuler"):
            st.rerun()


@st.dialog("Supprimer tout l'historique ?")
def _confirm_delete_all(services, count: int) -> None:
    shell.check_session()
    what = "Votre conversation sera effacée." if count == 1 else f"Vos {count} conversations seront effacées."
    st.markdown(f"{what} Les documents restent dans la bibliothèque.")
    with st.container(horizontal=True):
        if st.button("Tout supprimer", key="confirm_delete_all", type="primary"):
            services.history.delete_all(user_id())
            _forget()
            st.rerun()
        if st.button("Annuler"):
            st.rerun()


def _row(services, conversation: Conversation, at: datetime, now: datetime) -> None:
    with st.container(key=f"conv_{conversation.id}", horizontal=True, vertical_alignment="center", gap="medium"):
        with st.container(key=f"conv_about_{conversation.id}", gap=None):
            if st.button(t.escape_md(conversation.title), key=f"open_conv_{conversation.id}", type="tertiary"):
                _open(services, conversation)
            what = "Comparaison des deux approches" if conversation.comparison else t.plural(conversation.questions, "question")
            st.caption(f"{when(at, now)}, {what[0].lower()}{what[1:]}")
        with st.container(key=f"conv_actions_{conversation.id}", horizontal=True, width="content", gap="small"):
            if st.button("Renommer", key=f"rename_conv_{conversation.id}", type="tertiary"):
                _rename(services, conversation)
            if st.button("Supprimer", key=f"delete_conv_{conversation.id}", type="tertiary", icon=":material/delete:"):
                _confirm_delete(services, conversation)


def render() -> None:
    services = shell.load_services()
    st.html(CSS)
    total = len(services.history.list(user_id()))
    with st.container(key="sheet"):
        st.title("Historique", anchor=False)
        if not total:
            st.markdown("Aucune conversation pour l'instant. Chaque question posée est gardée ici avec sa réponse et ses pages sources.")
            if st.button("Poser une question", type="primary"):
                shell.go_to("questions")
            shell.notice()
            return
        with st.container(key="history_tools", horizontal=True, vertical_alignment="bottom", horizontal_alignment="distribute"):
            search = st.text_input("Rechercher dans les questions et les réponses", key="history_search", width=440)
            if st.button("Tout supprimer", key="delete_all", type="tertiary", icon=":material/delete:"):
                _confirm_delete_all(services, total)

        found = services.history.list(user_id(), search)
        if not found:
            st.markdown(f"Aucune conversation ne contient « {t.escape_md(search.strip())} ».")
        zone = _zone()
        now = datetime.now().astimezone(zone)
        limit = st.session_state.get("history_limit", PER_PAGE)
        dated = [(c, c.updated_at.astimezone(zone)) for c in found[:limit]]
        for n, (label, group) in enumerate(groupby(dated, key=lambda x: period(x[1], now))):
            with st.container(key=f"period_{n}", gap=None):
                st.subheader(label, anchor=False)
                for conversation, at in group:
                    _row(services, conversation, at, now)
        if len(found) > limit and st.button("Afficher plus de conversations"):
            st.session_state["history_limit"] = limit + PER_PAGE
            st.rerun()
        shell.notice()
