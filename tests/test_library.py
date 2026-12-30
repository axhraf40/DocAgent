import threading

import pymupdf
from PIL import Image
import pytest

from docagent.config import Settings
from docagent.ingestion import check_file, read_page, render_pages, visual_pages
from docagent.library import Library, detect_language
from docagent.llm import FormatError, LLMError
from docagent.schemas import Reference
from docagent.store import Store

from .fakes import FakeLLM, images_sent

READING = {"summary": "Seuils de dépistage", "text": "transcription", "elements": [
    {"kind": "Table", "title": "Seuils", "content": "| glycémie | 1,26 g/L |"},
    {"kind": "Schéma", "title": "Arbre", "content": ["1. si HbA1c > 7 %", "2. alors intensifier"]},
    "déchet"]}


def pdf(*texts, **save):
    doc = pymupdf.open()
    for t in texts:
        page = doc.new_page()
        if t:
            page.insert_text((72, 72), t)
    return doc.tobytes(**save)


@pytest.fixture
def settings(tmp_path):
    return Settings(_env_file=None, openrouter_api_key="test", data_dir=tmp_path / "data", embedding_dim=256,
                    embedding_model="modele-a", qdrant_url="")


@pytest.fixture
def make(settings):
    stores = []

    def build(llm):
        while stores:
            stores.pop().close()
        stores.append(Store(settings, llm))
        return Library(settings, llm, stores[-1])
    yield build
    for s in stores:
        s.close()


LONG = "\n".join(["Le depistage du diabete concerne les adultes a risque de plus de 45 ans."] * 12)


def test_every_page_is_sent_as_an_image(settings, make):
    llm = FakeLLM(settings, replies=lambda m: READING)
    lib = make(llm)
    first = lib.add("guide.pdf", pdf(LONG, "", LONG + " Suite."))
    assert first.status == "en_cours"
    assert lib.wait()
    info = lib.documents()[0]
    assert (info.status, info.pages, info.pages_done, info.pages_read) == ("pret", 3, 3, 3)
    assert (info.tables, info.figures) == (3, 3)
    assert [images_sent(m) for m in llm.sent] == [1, 1, 1]
    assert lib.page(info.id, 1).reading.text == ""                # texte natif présent
    assert lib.page(info.id, 2).reading.text == "transcription"   # page scannée
    assert lib.page(info.id, 9) is None
    assert lib.store.search_pages("seuils glycémie", 3)


def test_quota_stops_vision_then_resume_reads_only_missing_pages(settings, make):
    llm = FakeLLM(settings, replies=[READING, LLMError("Limite atteinte."), READING])
    lib = make(llm)
    doc = lib.add("guide.pdf", pdf(LONG, LONG, LONG))
    lib.wait()
    info = lib.documents()[0]
    assert (info.status, info.pages_done, info.pages_read) == ("incomplet", 3, 1)
    assert "2 pages" in info.message and "Limite atteinte." in info.message
    assert len(llm.sent) == 2  # la page 3 n'a pas été tentée
    llm.replies = lambda m: READING
    lib.resume(doc.id)
    lib.wait()
    assert lib.documents()[0].status == "pret" and len(llm.sent) == 4


def test_text_is_searchable_before_any_vision_call(settings, make):
    seen = []

    def reply(_):
        seen.append(lib.documents()[0].pages_done)
        raise LLMError("Limite atteinte.")
    lib = make(FakeLLM(settings, replies=reply))
    lib.add("guide.pdf", pdf(LONG, LONG, LONG))
    lib.wait()
    assert seen == [3] and lib.store.search_text("diabète adultes", 4)


def test_pages_with_figures_are_read_first(tmp_path):
    doc = pymupdf.open(stream=pdf(LONG, LONG, LONG))
    png = pymupdf.Pixmap(pymupdf.csRGB, pymupdf.IRect(0, 0, 40, 40)).tobytes("png")
    doc[1].insert_image((72, 400, 400, 700), stream=png)
    (tmp_path / "guide.pdf").write_bytes(doc.tobytes())
    assert visual_pages(tmp_path / "guide.pdf") == {2}


@pytest.mark.parametrize("kept", [set(), {1}])
def test_restart_makes_an_unread_document_searchable_without_any_call(settings, make, kept):
    lib = make(FakeLLM(settings, replies=lambda m: READING))
    doc = lib.add("guide.pdf", pdf(LONG, LONG))
    lib.wait()
    entry = lib._entries[doc.id]
    entry.info.status, entry.indexed = "en_cours", kept
    lib._save()
    lib.store.delete_document(doc.id)
    llm = FakeLLM(settings)
    lib = make(llm)
    lib.wait()
    found = {h.page for h in lib.store.search_text("diabète adultes", 4)}
    assert lib.documents()[0].pages_done == 2 and not llm.sent and found == {1, 2} - kept


def test_unreadable_reply_does_not_stop_other_pages(settings, make):
    llm = FakeLLM(settings, replies=["pas du json", "toujours pas", READING])
    lib = make(llm)
    lib.add("guide.pdf", pdf(LONG, LONG))
    lib.wait()
    assert lib.documents()[0].pages_read == 1


def test_an_empty_reply_does_not_stop_the_other_pages(settings, make):
    empty = FormatError("Réponse vide.")
    lib = make(FakeLLM(settings, replies=[empty, empty, READING, READING]))
    lib.add("guide.pdf", pdf(LONG, LONG, LONG))
    lib.wait()
    assert lib.documents()[0].pages_read == 2


def test_embedding_failure_is_reported_and_resumable(settings, make):
    llm = FakeLLM(settings)
    llm.embed_error = LLMError("Plus de crédit.")
    lib = make(llm)
    doc = lib.add("guide.pdf", pdf(LONG, LONG))
    lib.wait()
    info = lib.documents()[0]
    assert info.status == "incomplet" and "recherche par image" in info.message and llm.embed_calls == 1
    llm.embed_error = None
    lib.resume(doc.id)
    lib.wait()
    assert lib.documents()[0].status == "pret" and len(llm.sent) == 2


def test_same_file_is_not_indexed_twice(settings, make):
    lib = make(FakeLLM(settings))
    data = pdf(LONG)
    a, b = lib.add("a.pdf", data), lib.add("C:\\docs\\b.pdf", data)
    assert a.id == b.id and len(lib.documents()) == 1


def test_remove_during_indexing_leaves_nothing(settings, make):
    started, go = threading.Event(), threading.Event()

    def slow(messages):
        started.set()
        go.wait(5)
        return READING

    lib = make(FakeLLM(settings, replies=slow))
    doc = lib.add("guide.pdf", pdf(LONG, LONG))
    assert started.wait(5)
    lib.remove(doc.id)
    go.set()
    assert lib.wait()
    assert lib.documents() == [] and lib.store.search_pages("depistage", 3) == []
    assert not [p for p in settings.data_dir.rglob("*") if doc.id in p.name]


def test_restart_marks_interrupted_document(settings, make):
    lib = make(FakeLLM(settings, replies=lambda m: READING))
    doc = lib.add("guide.pdf", pdf(LONG))
    lib.wait()
    lib._entries[doc.id].info.status = "en_cours"
    lib._save()
    lib = make(FakeLLM(settings))
    assert lib.documents()[0].status == "incomplet" and "interrompue" in lib.documents()[0].message
    lib.resume(doc.id)
    lib.wait()
    assert lib.documents()[0].status == "pret"


@pytest.mark.parametrize("name,data,message", [
    ("virus.exe", b"MZ", "Format"),
    ("vide.pdf", b"", "vide"),
    ("casse.pdf", b"ceci n'est pas un pdf", "endommagé"),
    ("secret.pdf", pdf(LONG, encryption=pymupdf.PDF_ENCRYPT_AES_256, user_pw="x", owner_pw="y"), "mot de passe"),
])
def test_bad_files_are_refused(settings, make, name, data, message):
    lib = make(FakeLLM(settings))
    with pytest.raises(ValueError, match=message):
        lib.add(name, data)
    assert lib.documents() == []


def test_a_webp_image_is_accepted_and_rendered(tmp_path):
    src = tmp_path / "scan.webp"
    Image.new("RGB", (300, 200), "white").save(src)
    assert check_file("scan.webp", src.read_bytes()) == ".webp"
    [(number, image, _)] = render_pages(src, tmp_path / "out", 130)
    assert number == 1 and image.read_bytes().startswith(b"\xff\xd8")


def test_render_and_read_an_image_file(settings, tmp_path):
    pix = pymupdf.Pixmap(pymupdf.csRGB, pymupdf.IRect(0, 0, 3000, 2000), False)
    pix.clear_with(200)
    src = tmp_path / "scan.png"
    pix.save(src)
    [(number, image, text)] = render_pages(src, tmp_path / "out", 130)
    assert number == 1 and text == ""
    size = pymupdf.Pixmap(str(image))
    assert max(size.width, size.height) <= 1601
    reading = read_page(FakeLLM(settings, replies=[READING]), image, text, "scan.png")
    assert [e.kind for e in reading.elements] == ["tableau", "schema"]
    assert reading.elements[1].content.startswith("1. si")


FIRST_PAGE = READING | {"reference": {"titre": "Asthme de l'adulte", "organisme": "Société de pneumologie",
                                      "date": "12 mars 2025"}}


def test_source_of_an_added_document_is_read_on_its_first_page(settings, make):
    llm = FakeLLM(settings, replies=[FIRST_PAGE, READING])
    lib = make(llm)
    doc = lib.add("scan42.pdf", pdf(LONG, LONG))
    lib.wait()
    info = lib.documents()[0]
    assert (info.title, info.publisher, info.year, info.reference_from) == (
        "Asthme de l'adulte", "Société de pneumologie", "2025", "lecture")
    prompts = [m[0]["content"][0]["text"] for m in llm.sent]
    assert '"reference"' in prompts[0] and '"reference"' not in prompts[1]
    assert {h.doc_name for h in lib.store.search_pages("depistage", 5, [doc.id])} == {"Asthme de l'adulte (2025)"}


def test_source_typed_by_the_user_replaces_the_one_read_and_renames_results(settings, make):
    lib = make(FakeLLM(settings, replies=[FIRST_PAGE]))
    doc = lib.add("scan42.pdf", pdf(LONG))
    lib.wait()
    lib.set_reference(doc.id, Reference(title="Asthme", publisher="OMS", date="2024", url="https://exemple.test/a"))
    info = lib.documents()[0]
    assert (info.label, info.origin, info.reference_from) == ("Asthme (2024)", "OMS, 2024", "saisie")
    assert lib.store.search_text("depistage", 1)[0].doc_name == "Asthme (2024)"
    with pytest.raises(ValueError, match="http"):
        lib.set_reference(doc.id, Reference(url="javascript:alert(1)"))
    assert lib.documents()[0].url == "https://exemple.test/a"


def test_language_is_recognised_and_given_to_the_planner(settings, make):
    english = "Asthma is a disease of the airways and it is treated with inhaled drugs that are safe for the patient. " * 8
    lib = make(FakeLLM(settings, replies=lambda m: READING))
    lib.add("asthma.pdf", pdf(english))
    lib.wait()
    assert lib.catalogue() == ["asthma (anglais)"] and lib.catalogue(["autre"]) == []
    assert detect_language("12 45 78") == ""
