"""Lecteur de pages : l'image de la page source, à côté de la réponse."""
from __future__ import annotations

from pathlib import Path

import streamlit as st

from ..schemas import DocumentInfo
from . import shell
from . import text as t
from .jobs import Turn

# Écoute les renvois « p. 14 » du texte et transmet le clic à Python sans recharger la page.
_LISTENER_JS = """
let lastTurn = 0;
export default function ({ setTriggerValue, data }) {
  // Une nouvelle question vient en haut du volet.
  if (data && data.turn && data.turn !== lastTurn) {
    setTimeout(() => {
      const target = document.querySelector(".st-key-turn_" + data.turn);
      if (target) target.scrollIntoView({ block: "start" });
    }, 200);
    lastTurn = data.turn;
  }
  const onClick = (event) => {
    const link = event.target.closest && event.target.closest('a[href*="#source-"]');
    if (!link) return;
    const match = link.getAttribute("href").match(/#source-(\\d+)-(\\d+)$/);
    if (!match) return;
    event.preventDefault();
    event.stopPropagation();
    setTriggerValue("open", { turn: Number(match[1]), n: Number(match[2]) });
    const viewer = document.querySelector(".st-key-viewer");
    if (viewer && window.innerWidth <= 800) viewer.scrollIntoView({ behavior: "smooth", block: "start" });
  };
  document.addEventListener("click", onClick, true);
  return () => document.removeEventListener("click", onClick, true);
}
"""


def citation_listener(turns: list[Turn], on_open) -> None:
    """Appelle on_open(source) quand un renvoi est cliqué."""

    def clicked():
        value = st.session_state.get("citations", {}).get("open") or {}
        turn = next((x for x in turns if x.id == value.get("turn")), None)
        source = turn.source(value.get("n", 0)) if turn else None
        if source:
            on_open(source)

    component = st.components.v2.component("docagent_citations", html="<span></span>", js=_LISTENER_JS)
    with st.container(key="citation_listener"):
        last = turns[-1] if turns else None
        component(key="citations", on_open_change=clicked,
                  data={"turn": last.id} if last else {})



def open_page(doc_id: str, page: int) -> None:
    st.session_state["view"] = {"doc": doc_id, "page": page}


def open_source(source) -> None:
    open_page(source.doc_id, source.page)
    st.session_state["opened_source"] = source  # garde le nom du document, qui peut avoir été supprimé


def attribution(doc: DocumentInfo | None) -> None:
    """Source, date et lien : plusieurs éditeurs, dont la HAS, demandent de les afficher avec leurs contenus."""
    if doc is None or not (doc.title or doc.origin or doc.url):
        return
    with st.container(key="attribution", gap="xxsmall"):
        if doc.title:
            st.markdown(t.escape_md(doc.title))
        line = t.escape_md(doc.origin)
        if doc.url:
            line = f"{line}. " if line else ""
            line += f"[Document original]({t.safe_url(doc.url)})"
        if line:
            st.caption(line)
        if doc.reference_from == "lecture":
            st.caption("Source lue sur la première page, à vérifier")
        if doc.note:
            st.caption(f"**{t.escape_md(doc.note)}**")


def reading_details(record, doc: DocumentInfo | None = None) -> None:
    """Ce que le modèle de vision a lu sur la page."""
    if record and doc and record.page in doc.skip_pages:
        st.caption("Page sans contenu médical (bibliographie, participants) : elle n'est pas utilisée pour répondre.")
        return
    if record is None or record.reading is None:
        st.caption("Cette page n'a pas encore été lue par le modèle de vision.")
        return
    reading = record.reading
    if reading.summary:
        st.markdown(t.model_text(reading.summary))
    for element in reading.elements:
        st.markdown(f"**{t.element_title(element)}**")
        st.markdown(t.model_text(element.content))
    if not reading.elements:
        st.caption("Aucun tableau ni figure sur cette page.")


def page_image(library, doc_id: str, name: str, page: int):
    record = library.page(doc_id, page)
    if record is None or not Path(record.image_path).exists():
        st.info("L'image de cette page n'est pas encore disponible.")
        return record
    with st.container(key="paper"):
        st.image(record.image_path, width="stretch", alt=f"{name}, page {page}")
    return record


def _removed(source) -> None:
    """Une réponse de l'historique peut citer un document qui n'est plus là."""
    st.html(Path(__file__).with_name("history.css"))
    with st.container(key="removed", gap="xxsmall"):
        st.markdown(f"{t.escape_md(t.short_title(source.doc_name))}, {t.page_label(source.page)}")
        st.caption("Ce document a été supprimé de la bibliothèque. Ajoutez le même fichier dans la vue Documents pour revoir la page.")


@st.dialog("Page source", width="large")
def page_dialog(library, source) -> None:
    shell.check_session()
    doc = next((d for d in library.documents() if d.id == source.doc_id), None)
    if doc is None:
        _removed(source)
        return
    if not doc.title:
        st.markdown(t.escape_md(source.doc_name))
    st.markdown(t.page_label(source.page))
    attribution(doc)
    record = page_image(library, source.doc_id, source.doc_name, source.page)
    with st.expander("Lecture du modèle de vision"):
        reading_details(record, doc)


def render(library, documents: list[DocumentInfo], turn: Turn | None) -> None:
    docs = {d.id: d for d in documents if d.pages}
    with st.container(key="viewer"):
        view, opened = st.session_state.get("view"), st.session_state.get("opened_source")
        if view and opened and view["doc"] == opened.doc_id and view["doc"] not in docs:
            if docs:
                st.session_state["view_doc"] = None
                with st.container(key="viewer_bar", horizontal=True):
                    st.selectbox("Document affiché", list(docs), key="view_doc", label_visibility="collapsed",
                                 placeholder="Ouvrir un autre document", format_func=lambda i: t.short_title(docs[i].label),
                                 on_change=lambda: open_page(st.session_state["view_doc"], 1))
            _mark_open(turn, view)
            if turn and turn.sources:
                _cited_tabs(turn, view)
            _removed(opened)
            return
        if not docs:
            st.markdown("Les pages citées s'affichent ici")
            return
        if not view or view["doc"] not in docs:
            view = {"doc": next(iter(docs)), "page": 1}
            st.session_state["view"] = view
        doc = docs[view["doc"]]
        view["page"] = min(max(view["page"], 1), doc.pages)

        # Les champs suivent la page ouverte, quelle que soit la façon de l'ouvrir.
        st.session_state["view_doc"], st.session_state["view_page"] = view["doc"], view["page"]
        with st.container(key="viewer_bar", horizontal=True, vertical_alignment="center", gap="small"):
            st.selectbox("Document affiché", list(docs), key="view_doc", label_visibility="collapsed",
                         format_func=lambda i: t.short_title(docs[i].label),
                         on_change=lambda: open_page(st.session_state["view_doc"], 1))
            st.button("Page précédente", icon=":material/chevron_left:", key="previous", type="tertiary",
                      disabled=view["page"] <= 1, on_click=open_page, args=(doc.id, view["page"] - 1))
            st.number_input("Page", 1, doc.pages, key="view_page", label_visibility="collapsed", width=56,
                            on_change=lambda: open_page(doc.id, st.session_state["view_page"]))
            st.markdown(f"sur {doc.pages}")
            st.button("Page suivante", icon=":material/chevron_right:", key="next", type="tertiary",
                      disabled=view["page"] >= doc.pages, on_click=open_page, args=(doc.id, view["page"] + 1))

        _mark_open(turn, view)
        if turn and turn.sources:
            _cited_tabs(turn, view)
        record = page_image(library, doc.id, doc.label, view["page"])
        attribution(doc)
        with st.expander("Lecture du modèle de vision"):
            reading_details(record, doc)


def _mark_open(turn: Turn | None, view: dict) -> None:
    """Remplit les renvois du texte qui mènent à la page affichée."""
    links = [f'.stMarkdown a[href$="#source-{turn.id}-{s.n}"]' for s in turn.sources
             if (s.doc_id, s.page) == (view["doc"], view["page"])] if turn else []
    if links:
        st.html(f"<style>{', '.join(links + [x + ':hover' for x in links])} {{ background: var(--accent); color: #fff; }}</style>")


def shown_sources(turn: Turn) -> list:
    """Les pages citées dans la réponse, ou toutes les pages lues tant que rien n'est cité."""
    cited = [turn.source(n) for n in t.cited_numbers(turn.text)]
    unique = {(s.doc_id, s.page): s for s in cited or turn.sources if s}
    return list(unique.values())


def _cited_tabs(turn: Turn, view: dict) -> None:
    sources = shown_sources(turn)
    if not sources:
        return
    with st.container(key="tabs", horizontal=True, gap="xsmall", vertical_alignment="center"):
        st.markdown("Pages citées" if t.cited_numbers(turn.text) else "Pages lues")
        for s in sources:
            active = (s.doc_id, s.page) == (view["doc"], view["page"])
            st.button(t.page_label(s.page), key=f"tab_{'on' if active else 'off'}_{turn.id}_{s.n}",
                      help=t.escape_md(s.doc_name), on_click=open_source, args=(s,))
