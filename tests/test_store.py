import pymupdf
import pytest

from docagent.config import Settings
from docagent.llm import LLMError
from docagent.schemas import PageElement, PageReading, PageRecord
from docagent.store import Store, _document_words, split_text, tokenize

from .fakes import FakeLLM


@pytest.fixture
def settings(tmp_path):
    return Settings(_env_file=None, openrouter_api_key="test", data_dir=tmp_path / "data", embedding_dim=512,
                    embedding_model="modele-a", qdrant_url="")


@pytest.fixture
def record(settings):
    def make(page, text="", reading=None, doc_id="d1"):
        folder = settings.pages_dir / doc_id
        folder.mkdir(parents=True, exist_ok=True)
        path = folder / f"{page:04d}.jpg"
        pix = pymupdf.Pixmap(pymupdf.csRGB, pymupdf.IRect(0, 0, 8, 8), False)
        pix.clear_with(255)
        path.write_bytes(pix.tobytes("jpeg"))
        return PageRecord(doc_id=doc_id, doc_name=f"{doc_id}.pdf", page=page, image_path=str(path),
                          text=text, reading=reading)
    return make


TABLE = PageReading(summary="Posologie selon la fonction rénale", elements=[
    PageElement(kind="tableau", title="Metformine", content="| DFG | dose |\n|---|---|\n| 30-44 | 1000 mg |")])


def test_page_found_by_its_image_alone(settings, record):
    llm = FakeLLM(settings, image_texts={"0002.jpg": "algorithme insuline basale"})
    store = Store(settings, llm)
    store.add_page(record(1, "Texte sur la tension artérielle et le tabac."))
    store.add_page(record(2))  # ni texte ni lecture : seule l'image parle
    hits = {h.page: h for h in store.search_pages("algorithme insuline basale", 2)}
    assert hits[2].found_by == ["image"]
    assert store.search_text("algorithme insuline basale", 5)[0].page == 1  # le RAG texte ne la voit pas


def test_vision_content_is_found_by_pages_but_not_by_text_baseline(settings, record):
    store = Store(settings, FakeLLM(settings))
    store.add_page(record(1, "Introduction du guide de bonnes pratiques."))
    store.add_page(record(2, "Voir le tableau ci-dessous.", TABLE))
    hit = store.search_pages("dose metformine DFG", 1)[0]
    assert hit.page == 2 and hit.kinds == ["tableau"] and "1000 mg" in hit.visual_text
    assert {"texte", "mots-clés"} <= set(hit.found_by)
    assert not any("1000 mg" in t.text for t in store.search_text("dose metformine DFG", 5))


def test_text_baseline_finds_native_text(settings, record):
    store = Store(settings, FakeLLM(settings))
    store.add_page(record(1, "L'objectif d'HbA1c est de 7 % pour la plupart des patients."))
    store.add_page(record(2, "Le tabac augmente le risque cardiovasculaire."))
    assert store.search_text("objectif HbA1c", 1)[0].page == 1


@pytest.mark.parametrize("off", ["disabled", "failing"])
def test_keywords_only(settings, record, off):
    llm = FakeLLM(settings)
    if off == "disabled":
        llm.with_embeddings = False
    else:
        llm.embed_error = LLMError("plus de crédit")
    store = Store(settings, llm)
    problem = store.add_page(record(1, "Les statines réduisent le LDL cholestérol."))
    assert problem == ("" if off == "disabled" else "plus de crédit")
    assert store.search_pages("statine", 3)[0].found_by == ["mots-clés"]
    assert store.search_text("statine", 3)[0].page == 1


def test_add_page_replaces_previous_version(settings, record):
    store = Store(settings, FakeLLM(settings))
    store.add_page(record(1, "ancien contenu " * 200))
    store.add_page(record(1, "nouveau texte"))
    assert store.client.count("passages").count == 1 and store.client.count("pages").count == 1


def test_document_filter_and_delete(settings, record):
    store = Store(settings, FakeLLM(settings))
    store.add_page(record(1, "insuline", doc_id="d1"))
    store.add_page(record(1, "insuline", doc_id="d2"))
    assert {h.doc_id for h in store.search_pages("insuline", 5, ["d2"])} == {"d2"}
    assert store.search_pages("insuline", 5, []) == []
    store.delete_document("d2")
    assert {h.doc_id for h in store.search_pages("insuline", 5)} == {"d1"}


def test_survives_restart_and_ignores_vectors_of_another_model(settings, record):
    store = Store(settings, FakeLLM(settings, image_texts={"0001.jpg": "courbe glycémie"}))
    store.add_page(record(1))
    store.close()
    other = settings.model_copy(update={"embedding_model": "modele-b"})
    store = Store(other, FakeLLM(other))
    assert store.search_pages("courbe glycémie", 3) == []
    store.close()
    store = Store(settings, FakeLLM(settings))
    hit = store.search_pages("courbe glycémie", 3)[0]
    assert hit.image_path == str(settings.pages_dir / "d1" / "0001.jpg")
    store.close()
    with pytest.raises(RuntimeError, match="EMBEDDING_DIM"):
        bad = settings.model_copy(update={"embedding_dim": 64})
        Store(bad, FakeLLM(bad))


def test_tokenize():
    assert tokenize("Les HbA1c à 7,5 % des diabétiques") == ["hba1c", "7.5", "diabetique"]
    assert tokenize("SGLT2 et GLP-1") == ["sglt2", "glp", "1"]
    assert tokenize("statines") == tokenize("Statine")


def test_split_text_covers_everything():
    text = " ".join(f"mot{i}" for i in range(2000))
    pieces = split_text(text, 1200, 200)
    assert all(len(p) <= 1200 for p in pieces)
    assert all(f"mot{i}" in " ".join(pieces) for i in range(2000))


def test_word_split_at_end_of_line():
    assert "creatinine" in _document_words("la créati-\nnine et le DFG")
    assert {"cardio", "vasculaire", "cardiovasculaire"} <= set(_document_words("risque cardio-\nvasculaire"))


def test_page_with_only_header_and_caption_is_transcribed():
    from docagent.ingestion import has_text_layer
    header = "HAS • Parcours de soins du patient adulte vivant avec un diabète de type 2 • juin 2025 \n14\n"
    assert not has_text_layer(header + "Figure 1. Repérage, dépistage et diagnostic du diabète de type 2")
