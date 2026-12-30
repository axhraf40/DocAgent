"""Service interne appelé par le site : toutes ses adresses, avec un faux modèle."""
import json

import pymupdf
import pytest
from starlette.testclient import TestClient

from docagent.agent import Agent
from docagent.config import Settings
from docagent.library import Library
from docagent.llm import LLMError
from docagent.store import Store
from docagent.worker import Worker

from .fakes import FakeLLM

KEY = "cle-de-test-0123456789"
TEXT = "\n".join(["Le depistage du diabete concerne les adultes a risque de plus de 45 ans."] * 12)
READING = {"summary": "Qui dépister", "text": "", "elements": [
    {"kind": "tableau", "title": "Seuils", "content": "| glycémie | 1,26 g/L |"}]}


def pdf(*texts):
    doc = pymupdf.open()
    for text in texts:
        doc.new_page().insert_text((72, 72), text)
    return doc.tobytes()


@pytest.fixture
def site(tmp_path):
    settings = Settings(_env_file=None, openrouter_api_key="test", data_dir=tmp_path / "data", corpus_dir=tmp_path / "corpus",
                        embedding_dim=64, embedding_model="modele-a", qdrant_url="", vision_models="a,b")
    llm = FakeLLM(settings, replies=lambda _: READING)
    store = Store(settings, llm)
    library = Library(settings, llm, store)
    worker = Worker(settings, llm, store, library, Agent(settings, llm, store, library.catalogue), KEY)
    client = TestClient(worker.app(), headers={"x-worker-key": KEY})
    client.llm, client.library, client.worker = llm, library, worker
    yield client
    library.wait()
    store.close()


def add(site, name="guide.pdf", *texts):
    r = site.post("/documents", params={"name": name}, content=pdf(*(texts or (TEXT, TEXT + " Suite."))))
    assert r.status_code == 200, r.text
    assert site.library.wait()
    return r.json()["id"]


def ask(site, **body):
    r = site.post("/ask", json={"question": "Qui dépister ?", **body})
    return [json.loads(line) for line in r.text.splitlines() if line]


def test_every_address_is_refused_without_the_key(site):
    doc = add(site)
    stranger = TestClient(site.worker.app())
    checked = 0
    for route in site.worker.app().routes:
        path = route.path.replace("{id}", doc).replace("{page:int}", "1")
        for method in route.methods - {"HEAD"}:
            for headers in ({}, {"x-worker-key": "mauvaise"}, {"x-worker-key": "clé".encode()}):
                r = stranger.request(method, path, headers=headers)
                assert (r.status_code, r.json()) == (403, {"detail": "Accès refusé."}), path
            checked += 1
    assert checked == 15
    assert [d["id"] for d in site.get("/documents").json()["documents"]] == [doc]  # rien n'a été supprimé


def test_health_and_models(site):
    assert site.get("/health").json() == {"ok": True}
    site.llm.failures["b"] = 0.0
    models = site.get("/models").json()
    assert (models["ready"], models["models"], models["calls"]) == (True, ["a", "b"], 0)
    assert list(models["failures"]) == ["b"]


def test_a_document_is_added_listed_and_read(site):
    doc = add(site)
    listing = site.get("/documents").json()
    [d] = listing["documents"]
    assert (d["id"], d["name"], d["label"], d["status"], d["corpus"]) == (doc, "guide.pdf", "guide", "pret", "")
    assert (d["pages"], d["pages_read"], d["useful_pages"], d["tables"]) == (2, 2, 2, 2)
    assert d["size"] > 500 and listing["missing_corpus"] == 0

    page = site.get(f"/documents/{doc}/pages/1").json()
    assert page["page"] == 1 and page["text"].startswith("Le depistage") and page["reading"]["summary"] == "Qui dépister"
    assert page["visual_text"] == "**Seuils** (tableau)\n\n| glycémie | 1,26 g/L |"
    assert "image_path" not in page  # aucun chemin du disque ne sort du service
    pages = site.get(f"/documents/{doc}/pages").json()["pages"]
    assert pages[0] == page and [p["page"] for p in pages] == [1, 2]

    image = site.get(f"/documents/{doc}/pages/1/image")
    assert image.headers["content-type"] == "image/jpeg" and image.content[:2] == b"\xff\xd8"
    file = site.get(f"/documents/{doc}/file")
    assert file.headers["content-type"] == "application/pdf" and file.content.startswith(b"%PDF")


def test_refused_files_and_unknown_documents(site):
    r = site.post("/documents", params={"name": "notes.txt"}, content=b"bonjour")
    assert r.status_code == 400 and "Format non pris en charge" in r.json()["detail"]
    assert site.post("/documents", params={"name": "vide.pdf"}, content=b"").json()["detail"] == "Ce fichier est vide."
    doc = add(site)
    assert site.get(f"/documents/{doc}/pages/9").status_code == 404
    assert site.get(f"/documents/{doc}/pages/9/image").status_code == 404
    for method, path in [("GET", "/file"), ("GET", "/pages"), ("GET", "/pages/1"), ("POST", "/resume"), ("DELETE", "")]:
        r = site.request(method, "/documents/inconnu" + path)
        assert (r.status_code, r.json()["detail"]) == (404, "Document introuvable.")


def test_reading_resumes_where_it_stopped(site):
    answers = [READING, LLMError("Limite atteinte."), READING]
    site.llm.replies = answers
    doc = add(site)
    [d] = site.get("/documents").json()["documents"]
    assert (d["status"], d["pages_done"], d["pages_read"]) == ("incomplet", 2, 1) and "Limite atteinte." in d["message"]
    assert site.post(f"/documents/{doc}/resume").status_code == 200
    assert site.library.wait()
    [d] = site.get("/documents").json()["documents"]
    assert (d["status"], d["pages_read"], site.llm.calls) == ("pret", 2, 3)


def test_the_source_of_a_document_can_be_corrected(site):
    doc = add(site)
    body = {"title": "Dépistage", "publisher": "Société X", "date": "mars 2025", "url": "https://exemple.org/guide"}
    assert site.put(f"/documents/{doc}/reference", json=body).status_code == 200
    [d] = site.get("/documents").json()["documents"]
    assert (d["label"], d["origin"], d["url"]) == ("Dépistage (2025)", "Société X, mars 2025", "https://exemple.org/guide")
    r = site.put(f"/documents/{doc}/reference", json=body | {"url": "javascript:alert(1)"})
    assert r.status_code == 400 and "http://" in r.json()["detail"]


def test_a_removed_document_is_forgotten(site):
    doc = add(site)
    assert site.delete(f"/documents/{doc}").status_code == 200
    assert site.get("/documents").json()["documents"] == []
    assert site.post("/search", json={"query": "diabete"}).json() == {"pages": []}


def test_the_corpus_is_added_with_its_references(tmp_path, site):
    import hashlib
    data = pdf(TEXT)
    folder = tmp_path / "corpus"
    folder.mkdir()
    (folder / "fiche.pdf").write_bytes(data)
    (folder / "manifest.json").write_text(json.dumps([{
        "sha256": hashlib.sha256(data).hexdigest(), "fichier": "fiche.pdf", "pages": 1, "titre": "Fiche", "editeur": "HAS",
        "date_validation": "2024-05-30", "url_pdf": "https://has.example/fiche.pdf"}]), encoding="utf-8")
    from docagent.corpus import Corpus
    site.library.corpus = Corpus(folder)
    assert site.get("/documents").json()["missing_corpus"] == 1
    assert site.post("/corpus").status_code == 200
    assert site.library.wait()
    listing = site.get("/documents").json()
    assert listing["missing_corpus"] == 0
    assert [(d["corpus"], d["label"], d["reference_from"]) for d in listing["documents"]] == [("fiche", "Fiche (2024)", "corpus")]


def test_search_stays_in_the_chosen_documents(site):
    first, second = add(site), add(site, "autre.pdf", "Vaccination contre la grippe chez les adultes")
    found = site.post("/search", json={"query": "depistage diabete", "doc_ids": [second]}).json()["pages"]
    assert {p["doc_id"] for p in found} <= {second}
    found = site.post("/search", json={"query": "depistage diabete", "limit": 1}).json()["pages"]
    assert [p["doc_id"] for p in found] == [first] and "image_path" not in found[0]


def test_complete_counts_its_calls(site):
    site.llm.replies = ['{"titre": "Plan"}', "Bonjour", LLMError("Limite gratuite atteinte."), "pas du json"]
    messages = [{"role": "user", "content": "Prépare un plan"}]
    r = site.post("/complete", json={"messages": messages, "json": True}).json()
    assert (r["json"], r["calls"]) == ({"titre": "Plan"}, 1)
    r = site.post("/complete", json={"messages": messages}).json()
    assert (r["text"], r["json"]) == ("Bonjour", None)
    r = site.post("/complete", json={"messages": messages})
    assert (r.status_code, r.json()["detail"]) == (503, "Limite gratuite atteinte.")
    assert site.post("/complete", json={"messages": messages, "json": True}).status_code == 503
    assert site.post("/complete", json={}).status_code == 400


def test_ask_streams_the_agent_events(site):
    doc = add(site)
    plan = {"portee": "document", "requetes": ["depistage diabete"]}
    review = {"utiles": [1], "suffisant": False, "manque": "le reste", "requetes": ["autre recherche"]}
    site.llm.replies = [plan, review]
    events = ask(site, quick=True, doc_ids=[doc])
    assert [e["type"] for e in events if e["type"] != "token"] == ["plan", "search", "review", "sources", "done"]
    assert events[-1]["data"]["calls"] == 3  # plan, examen, réponse : ni deuxième recherche ni vérification
    [source] = next(e for e in events if e["type"] == "sources")["data"]["sources"]
    assert (source["n"], source["doc_id"]) == (1, doc)
    assert "".join(e["data"]["text"] for e in events if e["type"] == "token") == "Réponse [S1]."


def test_ask_in_text_mode_never_sends_an_image(site):
    add(site)
    site.llm.sent.clear()
    events = ask(site, mode="texte")
    assert [e["type"] for e in events if e["type"] != "token"] == ["search", "sources", "done"]
    assert len(site.llm.sent) == 1 and "image_url" not in json.dumps(site.llm.sent)


def test_extra_instructions_and_history_reach_the_model(site):
    add(site)
    site.llm.sent.clear()
    ask(site, mode="texte", extra="Réponds en deux phrases.", history=[{"role": "user", "content": "Bonjour docteur"}])
    sent = json.dumps(site.llm.sent, ensure_ascii=False)
    assert "Réponds en deux phrases." in sent and "Bonjour docteur" in sent


def test_tool_results_are_given_as_data_and_never_as_rules(site):
    add(site)
    site.llm.sent.clear()
    ask(site, mode="texte", extra="Réponds en deux phrases.", tools="Résultat de l'agenda : rendez-vous à 9 h")
    rules, *others = next(m for m in site.llm.sent if m[0]["role"] == "system")
    assert "deux phrases" in str(rules) and "agenda" not in str(rules) and "agenda" in str(others[-1])


def test_a_failure_during_an_answer_is_told(site):
    add(site)
    site.llm.answers = [LLMError("Limite gratuite atteinte.")]
    events = ask(site, mode="texte")
    assert {"type": "error", "data": {"message": "Limite gratuite atteinte."}} in events and events[-1]["type"] == "done"

    def broken(*_):
        raise RuntimeError("détail interne")
        yield
    site.worker.agent.run = broken
    [event] = ask(site)
    assert event == {"type": "error", "data": {"message": "La réponse a été interrompue."}}
