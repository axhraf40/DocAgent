import hashlib
import json

import pymupdf
import pytest

from docagent.config import Settings
from docagent.corpus import Corpus
from docagent.library import Library
from docagent.store import Store

from .fakes import FakeLLM

OLD = "À présenter avec sa date : la recommandation y renvoie, mais signale que les seuils ont évolué"


def pdf(*texts):
    doc = pymupdf.open()
    for t in texts:
        doc.new_page().insert_text((72, 72), t)
    return doc.tobytes()


@pytest.fixture
def settings(tmp_path):
    corpus = tmp_path / "corpus"
    corpus.mkdir()
    entries = []
    for name, title, date, status, texts, skip in (
            ("long.pdf", "Guide – complet", "2021-07-01 (mise à jour septembre 2023)", "En vigueur : présent",
             ("depistage du diabete chez les adultes a risque", "bibliographie Dupont et Durand, journal", "metformine en premiere intention chez adulte"), [2]),
            ("court.pdf", "Tension – fiche", "2016-09-07", OLD, ("automesure tensionnelle, regle des trois mesures",), [])):
        data = pdf(*texts)
        (corpus / name).write_bytes(data)
        entries.append({"titre": title, "editeur": "HAS", "date_validation": date, "pages": len(texts), "statut": status,
                        "url_pdf": f"https://exemple.test/{name}", "fichier": name,
                        "sha256": hashlib.sha256(data).hexdigest(), "pages_sans_contenu_medical": skip})
    (corpus / "manifest.json").write_text(json.dumps(entries), encoding="utf-8")
    return Settings(_env_file=None, openrouter_api_key="test", data_dir=tmp_path / "data", corpus_dir=corpus,
                    embedding_dim=64, embedding_model="m", qdrant_url="")


@pytest.fixture
def library(settings):
    llm = FakeLLM(settings, replies=lambda m: {"summary": "page lue", "elements": []})
    store = Store(settings, llm)
    yield Library(settings, llm, store)
    store.close()


def test_corpus_is_added_shortest_first_with_references(library):
    assert [d.file.name for d in library.missing_corpus()] == ["court.pdf", "long.pdf"]
    library.add_corpus()
    assert library.wait() and library.missing_corpus() == []
    short, long = library.documents()
    assert short.label == "Tension – fiche (2016)" and short.date == "7 septembre 2016"
    assert short.note == "Document ancien : les seuils ont évolué"
    assert long.label == "Guide – complet (2021, mise à jour 2023)" and long.note == ""
    assert long.date == "1er juillet 2021, mise à jour septembre 2023"


def test_pages_without_medical_content_are_shown_but_not_read_or_indexed(library):
    library.add_corpus()
    library.wait()
    info = library.documents()[1]
    assert (info.status, info.message) == ("pret", "")
    assert (info.pages, info.useful_pages, info.pages_done, info.pages_read) == (3, 2, 2, 2)
    assert len(library.llm.sent) == 3  # 2 pages utiles et le document court
    assert library.page(info.id, 2).image_path
    assert 2 not in {h.page for h in library.store.search_pages("bibliographie Dupont", 5, [info.id])}
    assert library.store.search_text("bibliographie Dupont Durand journal", 1, [info.id])[0].page != 2


def test_uploaded_copy_is_recognised_by_its_content(library, settings):
    info = library.add("telechargement(1).pdf", (settings.corpus_dir / "court.pdf").read_bytes())
    assert info.publisher == "HAS" and [d.file.name for d in library.missing_corpus()] == ["long.pdf"]
    library.wait()
    assert library.page(info.id, 1).doc_name == "Tension – fiche (2016)"


def test_missing_folder_means_no_corpus(tmp_path):
    assert Corpus(tmp_path / "absent").documents == []


def test_registry_written_before_references_still_loads(library, settings):
    info = library.add("note.pdf", pdf("Une note personnelle sur le diabete de type 2 et son suivi"))
    library.wait()
    file = settings.data_dir / "documents.json"
    raw = json.loads(file.read_text(encoding="utf-8"))
    for key in ("title", "year", "publisher", "date", "url", "note", "skip_pages"):
        del raw[0]["info"][key]
    file.write_text(json.dumps(raw), encoding="utf-8")
    again = Library(settings, library.llm, library.store).documents()[0]
    assert again.id == info.id and again.label == "note"


def test_provided_corpus_matches_its_files():
    corpus = Corpus(Settings(_env_file=None).model_copy().corpus_dir)
    assert len(corpus.documents) == 16
    for d in corpus.documents:
        assert hashlib.sha256(d.file.read_bytes()).hexdigest() == d.sha256
    assert sum(bool(d.note) for d in corpus.documents) == 2
