"""Propriétaires des documents : chaque action vérifie le droit du compte."""
import sqlite3

import pytest

from docagent.accounts import GUEST, Accounts
from docagent.owners import Owners
from docagent.schemas import DocumentInfo, Reference

SOURCE = Reference(title="Nouveau titre")


class MemoryLibrary:
    """Même contrat que Library : le contenu du fichier sert d'identifiant."""

    def __init__(self):
        self.docs, self.references, self.resumed = {}, {}, []

    def documents(self):
        return list(self.docs.values())

    def add(self, name, data):
        doc_id = data.decode()
        origin = "corpus" if doc_id.startswith("has") else ""
        return self.docs.setdefault(doc_id, DocumentInfo(id=doc_id, name=name, reference_from=origin))

    def add_corpus(self):
        self.add("has.pdf", b"has")

    def set_reference(self, doc_id, reference):
        self.references[doc_id] = reference.title

    def resume(self, doc_id):
        self.resumed.append(doc_id)

    def remove(self, doc_id):
        self.docs.pop(doc_id, None)


@pytest.fixture
def base(tmp_path):
    path = tmp_path / "docagent.db"
    accounts = Accounts(path)
    accounts.use_guest_question("visiteur")  # un visiteur a le plus petit numéro, sans être administrateur
    users = [accounts.google(f"{name}@exemple.test", name) for name in ("admin", "lea", "omar")]
    return Owners(path, accounts, MemoryLibrary()), *users


def rows(owners):
    db = sqlite3.connect(owners.path)
    try:
        return dict(db.execute("SELECT doc_id, user_id FROM documents"))
    finally:
        db.close()


def refused(owners, user, doc_id):
    with pytest.raises(PermissionError):
        owners.remove(user, doc_id)
    with pytest.raises(PermissionError):
        owners.set_reference(user, doc_id, SOURCE)
    return doc_id in owners.library.docs and doc_id not in owners.library.references


def test_only_the_owner_and_the_administrator_manage_a_document(base):
    owners, admin, lea, omar = base
    owners.add(lea, "a.pdf", b"a")
    owners.add(lea, "b.pdf", b"b")
    assert refused(owners, omar, "a")
    owners.set_reference(lea, "a", SOURCE)
    owners.remove(lea, "a")
    owners.set_reference(admin, "b", SOURCE)
    owners.remove(admin, "b")
    assert owners.library.docs == {} and rows(owners) == {}


def test_documents_without_owner_belong_to_the_administrator(base):
    owners, admin, lea, _ = base
    owners.library.add("ancien.pdf", b"ancien")
    owners.add_corpus(lea)
    owners.add(lea, "autre.pdf", b"has2")  # document du corpus déposé à la main
    owners.add(lea, "ancien.pdf", b"ancien")  # redéposer un document ne le donne pas
    assert rows(owners) == {}
    for doc_id in ("ancien", "has", "has2"):
        assert refused(owners, lea, doc_id)
        owners.remove(admin, doc_id)
    assert owners.library.docs == {}


def test_first_owner_stays_until_the_document_is_deleted(base):
    owners, _, lea, omar = base
    owners.add(lea, "a.pdf", b"a")
    owners.add(omar, "copie.pdf", b"a")
    assert rows(owners) == {"a": lea.id} and refused(owners, omar, "a")
    owners.remove(lea, "a")
    owners.add(omar, "copie.pdf", b"a")
    assert rows(owners) == {"a": omar.id}


def test_everyone_signed_in_resumes_but_a_visitor_changes_nothing(base):
    owners, _, lea, omar = base
    owners.add(lea, "a.pdf", b"a")
    owners.resume(omar, "a")
    assert owners.library.resumed == ["a"]
    for action in (lambda: owners.add(GUEST, "b.pdf", b"b"), lambda: owners.add_corpus(GUEST),
                   lambda: owners.resume(GUEST, "a")):
        with pytest.raises(PermissionError):
            action()
    assert refused(owners, GUEST, "a") and list(owners.library.docs) == ["a"] and owners.library.resumed == ["a"]
