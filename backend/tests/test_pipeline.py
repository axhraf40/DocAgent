import json

from app.ingestion.chunker import chunk_pages
from app.ingestion.parser import PageContent, parse_pdf
from app.llm import parse_json
from app.store import Index, tokenize


def events(resp):
    return [json.loads(l[6:]) for l in resp.text.splitlines() if l.startswith("data: ")]


def test_parse_pdf_text_figure_and_scan(pdf_path, settings, client_factory):
    _, llm = client_factory()
    n, pages = parse_pdf(pdf_path, llm)
    assert n == 3
    kinds = [(p.page, p.modality) for p in pages]
    assert (1, "text") in kinds and (1, "image") in kinds  # figure described
    assert (2, "scan") in kinds                            # empty page sent to vision
    assert (3, "text") in kinds
    assert llm.vision_calls == 2


def test_parse_without_vision(pdf_path):
    n, pages = parse_pdf(pdf_path, None)
    assert {p.modality for p in pages} == {"text"}


def test_chunker_overlap_and_ids():
    text = "\n\n".join(f"Paragraph {i} " + "word " * 60 for i in range(10))
    chunks = chunk_pages("d1", "doc", [PageContent(1, "text", text)], size=500, overlap=100)
    assert len(chunks) > 3
    assert all(len(c.text) <= 700 for c in chunks)
    assert len({c.id for c in chunks}) == len(chunks)


def test_tokenize_strips_accents_and_stopwords():
    assert tokenize("Le chiffre d'affaires a augmenté") == ["chiffre", "affaires", "augmente"]


def test_parse_json_fenced():
    assert parse_json('Sure!\n```json\n{"a": 1}\n```') == {"a": 1}


def test_index_persistence(tmp_path):
    from app.schemas import Chunk
    idx = Index(tmp_path)
    idx.add_chunks([Chunk(id="1", doc_id="d", doc_name="x", page=1, text="revenue grew")], None)
    again = Index(tmp_path)
    assert [c.text for c in again.search("revenue", 3)] == ["revenue grew"]


def test_end_to_end_upload_and_chat(client_factory, pdf_path):
    client, _ = client_factory(with_embeddings=True)
    with pdf_path.open("rb") as f:
        r = client.post("/api/documents", files={"file": ("report.pdf", f, "application/pdf")})
    assert r.status_code == 200
    doc_id = r.json()["id"]
    docs = client.get("/api/documents").json()  # background task already ran in TestClient
    assert docs[0]["status"] == "ready" and docs[0]["pages"] == 3 and docs[0]["chunks"] >= 4

    r = client.post("/api/chat", json={"question": "What was the revenue in 2024?"})
    evs = events(r)
    types = [e["type"] for e in evs]
    assert types[0] == "plan" and "search" in types and "citations" in types and types[-1] == "done"
    cits = next(e for e in evs if e["type"] == "citations")["citations"]
    assert any(c["page"] == 1 for c in cits)
    assert "".join(e["text"] for e in evs if e["type"] == "token") == "Revenue was 12 M€ [1]."

    assert client.get(f"/api/documents/{doc_id}/file").status_code == 200
    assert client.delete(f"/api/documents/{doc_id}").status_code == 200
    assert client.get("/api/documents").json() == []


def test_greeting_skips_search(client_factory):
    client, _ = client_factory()
    evs = events(client.post("/api/chat", json={"question": "hello"}))
    assert "search" not in [e["type"] for e in evs]


def test_rejects_unsupported_file(client_factory):
    client, _ = client_factory()
    r = client.post("/api/documents", files={"file": ("x.exe", b"MZ", "application/octet-stream")})
    assert r.status_code == 400
