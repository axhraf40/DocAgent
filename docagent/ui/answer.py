"""Affichage d'une réponse et de ses sources."""
from __future__ import annotations

import streamlit as st

from . import models
from . import text as t
from .jobs import Turn
from .viewer import shown_sources


def render(turn: Turn, on_open, prefix: str = "answer") -> None:
    """on_open(source) est appelé quand une page de la liste est choisie."""
    if turn.running:
        st.status(t.current_action(turn.steps, bool(turn.text)), state="running", expanded=False)
    elif turn.mode == "multimodal" and turn.steps:
        with st.expander(t.steps_summary(turn.steps), key=f"{prefix}_steps_{turn.id}"):
            st.markdown("\n".join(f"{i}. {t.describe_step(e)}" for i, e in enumerate(turn.steps, 1)))

    if turn.scope == "cas_patient" and turn.text:
        st.caption("Question sur un patient : la réponse rapporte ce que disent les documents, la décision reste la vôtre.")
    if turn.text:
        st.markdown(t.link_citations(turn.text, turn.sources, turn.id, streaming=turn.running))
    if turn.status == "erreur":
        st.error(t.escape_md(turn.error))
    elif turn.status == "arrete":
        st.caption("Réponse arrêtée avant la fin")
    if turn.problem and not turn.running:
        st.warning(f"À contrôler dans la page source : {t.escape_md(turn.problem)}")

    if turn.running or not turn.text:
        return
    sources = shown_sources(turn)
    if sources and not t.cited_numbers(turn.text):
        st.caption("La réponse ne cite aucune page. Pages lues pour la rédiger :")
    with st.container(key=f"sources_{prefix}_{turn.id}", gap="xxsmall"):
        for s in sources:
            label = f"{t.page_label(s.page)}\u2002{t.escape_md(t.short_title(s.doc_name))}"
            if st.button(label, key=f"{prefix}_source_{turn.id}_{s.n}", type="tertiary"):
                on_open(s)
    caption = models.used_caption(turn)
    if caption:
        st.caption(t.escape_md(caption))
