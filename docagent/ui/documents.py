"""Vue Documents : ajout, suivi de la lecture, reprise et suppression."""
from __future__ import annotations

from pathlib import Path

import streamlit as st

from ..accounts import GUEST, User
from ..schemas import DocumentInfo, Reference
from . import shell, viewer
from . import text as t


def _user() -> User:
    return st.session_state.get("user", GUEST)


def _upload(owners) -> None:
    # Un nouveau champ après chaque ajout, sinon les mêmes fichiers seraient renvoyés.
    version = st.session_state.setdefault("upload_version", 0)
    files = st.file_uploader("Ajouter des documents de santé (PDF ou image)", type=["pdf", "png", "jpg", "jpeg", "webp"],
                             accept_multiple_files=True, key=f"upload_{version}")
    if not files:
        return
    errors = []
    for f in files:
        try:
            owners.add(_user(), f.name, f.getvalue())
        except Exception as e:
            errors.append(f"{f.name} : {e}")
    st.session_state["upload_errors"] = errors
    st.session_state["upload_version"] = version + 1
    st.rerun()


def _corpus(owners) -> None:
    missing = owners.library.missing_corpus()
    if not missing:
        return
    pages = sum(d.pages_to_read for d in missing)
    with st.container(key="corpus", gap="xsmall"):
        label = "Ajouter le document d'exemple" if len(missing) == 1 else f"Ajouter les {len(missing)} documents d'exemple"
        if st.button(label):
            owners.add_corpus(_user())
            st.rerun()
        st.caption(f"Recommandations de la HAS sur le diabète et le risque cardiovasculaire, {t.plural(pages, 'page')} à lire, en commençant par les documents les plus courts. Les modèles gratuits "
                   "limitent le nombre d'appels par jour : la lecture s'arrête à la limite et se reprend le lendemain.")


@st.dialog("Source du document")
def _edit_reference(owners, doc: DocumentInfo) -> None:
    shell.check_session()
    st.markdown("Ces informations s'affichent sous chaque page citée.")
    with st.form(f"reference_{doc.id}", border=False):
        title = st.text_input("Titre", doc.title or doc.label)
        publisher = st.text_input("Organisme ou revue", doc.publisher)
        date = st.text_input("Date de publication ou de validation", doc.date)
        url = st.text_input("Lien vers l'original", doc.url)
        if st.form_submit_button("Enregistrer", type="primary"):
            try:
                owners.set_reference(_user(), doc.id, Reference(title=title, publisher=publisher, date=date, url=url))
            except (ValueError, PermissionError) as e:
                st.error(str(e))
            else:
                st.rerun()


@st.dialog("Supprimer ce document ?")
def _confirm_removal(owners, doc: DocumentInfo) -> None:
    shell.check_session()
    st.markdown(f"{t.escape_md(doc.label)} et les lectures de ses {t.plural(doc.pages, 'page')} seront effacés. "
                "Il faudra relire le document pour l'utiliser à nouveau.")
    refused = ""
    with st.container(horizontal=True):
        if st.button("Supprimer", type="primary"):
            try:
                owners.remove(_user(), doc.id)
            except PermissionError as e:
                refused = str(e)
            else:
                st.rerun()
        if st.button("Annuler"):
            st.rerun()
    if refused:
        st.error(refused)


def _state(doc: DocumentInfo) -> None:
    if doc.status == "en_cours":
        done = doc.pages_done / doc.useful_pages if doc.useful_pages else 0.0
        label = f"{doc.pages_done} pages sur {doc.useful_pages}" if doc.pages else "Ouverture du fichier"
        st.progress(min(done, 1.0), text=label)
    elif doc.status == "pret":
        st.markdown("Prêt")
    elif doc.status == "incomplet":
        st.markdown(f"{t.plural(doc.useful_pages - doc.pages_read, 'page')} à relire")
    else:
        st.markdown("Échec de la lecture")
    if doc.message and doc.status != "pret":
        st.caption(t.escape_md(doc.message))


def _resume_all(owners, documents: list[DocumentInfo]) -> None:
    waiting = [d for d in documents if d.status == "incomplet"]
    if len(waiting) > 1 and st.button(f"Reprendre les {len(waiting)} documents incomplets"):
        for doc in sorted(waiting, key=lambda d: d.useful_pages - d.pages_read):
            owners.resume(_user(), doc.id)
        st.rerun()


def _row(owners, doc: DocumentInfo, manageable: bool) -> None:
    library = owners.library
    with st.container(key=f"row_{doc.id}"):
        cover, about, state, actions = st.columns([1, 6, 3, 5], vertical_alignment="center")
        record = library.page(doc.id, 1) if doc.pages else None
        if record and Path(record.image_path).exists():
            cover.image(record.image_path, width=64, alt="")
        with about:
            st.markdown(f"**{t.escape_md(doc.title or doc.label)}**")
            if doc.origin:
                check = ", à vérifier" if doc.reference_from == "lecture" else ""
                st.caption(t.escape_md(doc.origin) + check)
            elif doc.status != "en_cours":
                st.caption("Source non renseignée")
            if doc.pages:
                skipped = doc.pages - doc.useful_pages
                aside = f" dont {skipped} sans contenu médical" if skipped else ""
                st.caption(f"{t.plural(doc.pages, 'page')}{aside}, {t.plural(doc.tables, 'tableau', 'tableaux')}, "
                           f"{t.plural(doc.figures, 'figure')}")
            if doc.note:
                st.caption(f"**{t.escape_md(doc.note)}**")
        with state:
            _state(doc)
        with actions, st.container(horizontal=True, horizontal_alignment="right", gap="xsmall"):
            if doc.status in ("incomplet", "erreur") and st.button("Reprendre", key=f"resume_{doc.id}"):
                try:
                    owners.resume(_user(), doc.id)
                except Exception as e:
                    st.session_state["upload_errors"] = [f"{doc.name} : {e}"]
                st.rerun()
            if record and st.button("Ouvrir", key=f"open_{doc.id}", type="tertiary"):
                viewer.open_page(doc.id, 1)
                shell.go_to("questions")
            if manageable and doc.reference_from != "corpus" and st.button("Source", key=f"reference_{doc.id}", type="tertiary"):
                _edit_reference(owners, doc)
            if manageable and st.button("Supprimer", key=f"remove_{doc.id}", type="tertiary", icon=":material/delete:"):
                _confirm_removal(owners, doc)


def _list(owners, was_busy: bool) -> None:
    shell.check_session()
    documents = owners.library.documents()
    if was_busy and not any(d.status == "en_cours" for d in documents):
        st.rerun()  # arrête le rafraîchissement automatique
    if not documents:
        st.markdown("Aucun document. Les pages sont lues une par une par le modèle de vision : "
                    "comptez quelques secondes par page.")
        return
    manageable = owners.manageable(_user(), [d.id for d in documents])
    for doc in documents:
        _row(owners, doc, doc.id in manageable)


def render() -> None:
    services = shell.load_services()
    owners = services.owners
    documents = owners.library.documents()
    with st.container(key="sheet"):
        st.title("Documents", anchor=False)
        if documents:
            st.markdown(f"{t.plural(len(documents), 'document')}, {t.plural(sum(d.pages for d in documents), 'page')}, "
                        f"dont {sum(d.pages_read for d in documents)} lues par le modèle de vision")
        if shell.key_warning(services):
            _upload(owners)
            _corpus(owners)
            _resume_all(owners, documents)
        for error in st.session_state.pop("upload_errors", []):
            st.error(t.escape_md(error))
        busy = any(d.status == "en_cours" for d in documents)
        st.fragment(_list, run_every=1.5 if busy else None)(owners, busy)
        shell.notice()
