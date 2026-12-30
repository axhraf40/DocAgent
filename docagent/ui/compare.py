"""Vue Comparaison : la même question posée au RAG texte seul et au RAG multimodal agentique."""
from __future__ import annotations

import streamlit as st

from . import answer, history, jobs, models, shell, viewer
from . import text as t
from .jobs import Turn
from .questions import MAX_QUESTION

ABOUT = {
    "texte": ("RAG texte seul", "Une recherche dans le texte extrait du PDF, puis une réponse. Aucune image n'est lue."),
    "multimodal": ("RAG multimodal agentique",
                   "L'agent cherche dans les textes et les images de pages, relit les images, puis vérifie sa réponse."),
}


def _figures(turn: Turn) -> str:
    if turn.status == "attente":
        return "En attente de la première réponse"
    if turn.running:
        return "En cours"
    unit = t.plural(len(turn.sources), "page lue", "pages lues")
    return f"{t.duration(turn.seconds)}, {t.plural(turn.calls, 'appel')} aux modèles, {unit}"


def _results(library, turns: list[Turn]) -> None:
    shell.check_session()
    busy = any(x.running for x in turns)
    for column, turn in zip(st.columns(2, gap="large"), turns):
        title, about = ABOUT[turn.mode]
        with column, st.container(key=f"side_{turn.mode}"):
            st.subheader(title, anchor=False)
            st.caption(about)
            st.markdown(_figures(turn))
            if turn.status != "attente":
                answer.render(turn, lambda s: viewer.page_dialog(library, s), prefix=turn.mode)
    if st.session_state.get("compare_busy") and not busy:
        st.session_state["compare_busy"] = False
        st.rerun()


def render() -> None:
    services = shell.load_services()
    turns: list[Turn] = st.session_state.setdefault("compare", [])
    busy = any(x.running for x in turns)
    viewer.citation_listener(turns, lambda s: st.session_state.update(compare_page=s))

    with st.container(key="wide_sheet"):
        st.title("Comparaison", anchor=False)
        st.markdown("La même question est posée aux deux approches, l'une après l'autre, pour mesurer ce qu'apporte la lecture des images.")
        usable = shell.key_warning(services)
        if not any(d.pages_done for d in services.library.documents()):
            st.markdown("Aucun document indexé. Ajoutez-en un dans la vue Documents.")
            usable = False
        model = models.picker(services, "compare_model")  # le même pour les deux approches
        with st.form("compare_form", border=False):
            with st.container(horizontal=True, vertical_alignment="bottom"):
                question = st.text_input("Question", key="compare_question", max_chars=MAX_QUESTION)
                sent = st.form_submit_button("Comparer", type="primary", disabled=not usable or busy)
        if sent and question.strip():
            turns = [Turn(question=question.strip()[:MAX_QUESTION], mode=m, model=model) for m in ("texte", "multimodal")]
            st.session_state.update(compare=turns, compare_busy=True)
            jobs.start(services.agent, turns, on_done=history.recorder(services))
            st.rerun()
        if turns:
            st.fragment(_results, run_every=0.5 if busy else None)(services.library, turns)
        shell.notice()

    source = st.session_state.pop("compare_page", None)
    if source:
        viewer.page_dialog(services.library, source)
