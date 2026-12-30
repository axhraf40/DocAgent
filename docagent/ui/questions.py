"""Vue Questions : la conversation à gauche, la page source à droite."""
from __future__ import annotations

import streamlit as st

from . import account, answer, history, jobs, models, shell, viewer
from . import text as t
from .jobs import Turn

# Question, puis fichier du corpus qui y répond : elle n'est proposée qu'une fois ce fichier indexé.
EXAMPLES = [
    ("Quelle classe ajouter à la metformine quand l'IMC est de 30 kg/m² ou plus ?", "has-2024-dt2-synthese"),  # schéma p. 4
    ("Quelles statines ont fait leurs preuves en prévention secondaire ?", "has-2026-rcv-synthese"),  # p. 2
    ("Une première glycémie à jeun est à 1,30 g/l, la seconde à 1,18 g/l : que conclure ?",
     "has-2025-dt2-parcours-guide"),  # schéma p. 14
    ("Comment répartir les mesures d'automesure tensionnelle ?", "has-2016-hta-fiche-memo"),  # p. 3
]
MODEL_KEY = "question_model"



MAX_QUESTION = 4000  # caractères, vérifiés aussi par le serveur


def _ask(services, question: str, doc_ids: list[str] | None, model: str) -> None:
    question = question[:MAX_QUESTION]
    allowed, on_done = account.start_question(services, st.session_state.get("conversation"))
    if not allowed:  # limite atteinte dans un autre onglet
        return
    turns: list[Turn] = st.session_state["turns"]
    turn = Turn(question=question, doc_ids=doc_ids or None, model=model)
    previous = jobs.history_of(turns)
    turns.append(turn)
    jobs.start(services.agent, [turn], previous, on_done)


def _open_and_refresh(source) -> None:
    viewer.open_source(source)
    st.rerun()


def _live(turn: Turn) -> None:
    """Rafraîchit la réponse en cours sans redessiner le reste de la page."""
    shell.check_session()
    answer.render(turn, _open_and_refresh)
    if turn.running:
        if st.button("Arrêter", key="stop", type="tertiary", icon=":material/stop_circle:"):
            turn.cancelled = True
    if not turn.running or (turn.sources and not turn.shown):
        st.rerun()


def _examples(library, documents) -> list[str]:
    files = {d.id: d.file.stem for d in library.corpus.documents}
    ready = {files.get(d.id) for d in documents if d.pages and d.pages_done == d.useful_pages}
    return [question for question, file in EXAMPLES if file in ready][:3]


def _empty(services, documents, ready: bool) -> None:
    with st.container(key="intro"):
        st.title("Vos documents de santé", anchor=False)
        if not documents:
            st.markdown("Aucun document pour l'instant. Ajoutez une recommandation, un guide, une fiche ou un article, "
                        "quel que soit le sujet médical.")
            if st.button("Ajouter des documents", type="primary"):
                shell.go_to("documents")
            return
        if not ready:
            st.markdown("Les documents sont en cours de lecture. Les questions seront possibles dès la première page indexée.")
            return
        st.markdown("Chaque réponse renvoie à la page du document d'où elle vient, avec ses tableaux et ses schémas.")
        examples = _examples(services.library, documents)
        if not examples:
            return
        with st.container(key="examples", gap="xxsmall"):
            for i, question in enumerate(examples):
                if st.button(question, key=f"example_{i}", type="tertiary",
                             disabled=not services.llm.ready or account.questions_left(services) == 0):
                    _ask(services, question, None, models.chosen(services, MODEL_KEY))
                    st.rerun()


def _composer(services, documents, usable: bool, busy: bool) -> None:
    with st.container(key="composer", gap="xsmall"):
        names = {d.id: t.short_title(d.label) for d in documents if d.pages_done}
        chosen = [i for i in st.session_state.get("filter", []) if i in names]
        with st.container(key="tools", horizontal=True, horizontal_alignment="distribute"):
            if len(names) > 1:
                label = "Tous les documents" if not chosen else t.plural(len(chosen), "document choisi", "documents choisis")
                with st.popover(label, icon=":material/filter_list:", type="tertiary"):
                    chosen = st.multiselect("Chercher seulement dans", list(names), default=chosen,
                                            format_func=names.get, placeholder="Tous les documents")
                    st.session_state["filter"] = chosen
            model = models.picker(services, MODEL_KEY)
            if st.session_state["turns"] and not busy:
                if st.button("Nouvelle conversation", key="reset", type="tertiary", icon=":material/restart_alt:"):
                    st.session_state.update(turns=[], conversation=None)
                    st.rerun()
        if account.questions_left(services) == 0 and not busy:
            account.guest_notice(services)
            shell.notice()
            return
        question = st.chat_input("Poser une question", key="question", max_chars=MAX_QUESTION, disabled=not usable or busy)
        if question and question.strip():
            _ask(services, question.strip(), chosen, model)
            st.rerun()
        account.guest_notice(services)
        shell.notice()


def render() -> None:
    services = shell.load_services()
    turns: list[Turn] = st.session_state.setdefault("turns", [])
    documents = services.library.documents()
    indexed = any(d.pages_done for d in documents)
    wanted = st.query_params.pop("conversation", "")
    if wanted.isdecimal() and len(wanted) < 19 and not turns:  # conversation commencée sans compte, reprise après la connexion
        turns += services.history.load(history.user_id(), int(wanted))
        if turns:
            st.session_state["conversation"] = int(wanted)
            turns[-1].shown = False  # rouvre la page citée
    viewer.citation_listener(turns, viewer.open_source)

    last = turns[-1] if turns else None
    if last and last.conversation:
        st.session_state["conversation"] = last.conversation
    if last and last.sources and not last.shown:
        last.shown = True
        viewer.open_source(last.sources[0])

    left, right = st.columns([1, 1], gap="large")
    with left:
        with st.container(key="conversation"):
            has_key = shell.key_warning(services)
            if not turns:
                _empty(services, documents, indexed)
            if len(turns) > 1:  # la dernière question peut ainsi remonter en haut du volet
                st.html(f"<style>.st-key-turn_{last.id} {{ min-height: calc(100dvh - 280px); }}</style>")
            for turn in turns:
                with st.container(key=f"turn_{turn.id}"):
                    st.markdown(f"## {t.escape_md(' '.join(turn.question.split()))}")
                    if turn.running:
                        st.fragment(_live, run_every=0.4)(turn)
                    else:
                        answer.render(turn, _open_and_refresh)
        _composer(services, documents, indexed and has_key, bool(last and last.running))
    with right:
        viewer.render(services.library, documents, last)
