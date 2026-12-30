"""FastAPI application: document upload/indexing and the streaming chat endpoint."""
from __future__ import annotations

import json
import logging
import shutil
import uuid
from pathlib import Path

from fastapi import BackgroundTasks, FastAPI, HTTPException, UploadFile
from fastapi.middleware.cors import CORSMiddleware
from fastapi.responses import FileResponse, StreamingResponse
from fastapi.staticfiles import StaticFiles

from .agent import Agent
from .config import Settings, get_settings
from .ingestion.chunker import chunk_pages
from .ingestion.parser import parse_any
from .llm import LLMClient, LLMError
from .schemas import ChatRequest, DocumentInfo
from .store import Index

logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(name)s: %(message)s")
log = logging.getLogger("app")

ALLOWED = {".pdf", ".txt", ".md", ".png", ".jpg", ".jpeg", ".webp"}
FRONTEND_DIST = Path(__file__).resolve().parents[2] / "frontend" / "dist"


def create_app(settings: Settings | None = None, llm: LLMClient | None = None) -> FastAPI:
    s = settings or get_settings()
    s.uploads_dir.mkdir(parents=True, exist_ok=True)
    llm = llm or LLMClient(s)
    index = Index(s.index_dir)
    agent = Agent(s, llm, index)

    app = FastAPI(title="Agentic Multimodal RAG", version="0.1.0")
    app.add_middleware(CORSMiddleware, allow_origins=[s.frontend_origin], allow_methods=["*"], allow_headers=["*"])

    def ingest(doc_id: str, path: Path):
        info = index.docs[doc_id]
        try:
            n_pages, pages = parse_any(path, llm, s.enable_vision)
            chunks = chunk_pages(doc_id, info.name, pages, s.chunk_size, s.chunk_overlap)
            vectors = None
            if llm.has_embeddings and chunks:
                try:
                    vectors = llm.embed([c.text for c in chunks])
                except LLMError as e:
                    log.warning("embedding failed, document indexed with BM25 only: %s", e)
            index.add_chunks(chunks, vectors)
            info.pages, info.chunks, info.status = n_pages, len(chunks), "ready"
            if not chunks:
                info.status, info.error = "error", "No content could be extracted"
        except Exception as e:  # report any failure in the UI
            log.exception("ingestion failed for %s", info.name)
            info.status, info.error = "error", str(e)[:300]
        index.upsert_doc(info)

    @app.get("/api/health")
    def health():
        return {
            "status": "ok",
            "api_key_set": bool(s.openrouter_api_key),
            "chat_model": s.chat_model,
            "vision_model": s.vision_model if s.enable_vision else None,
            "embeddings": s.embedding_model or None,
            "documents": len(index.docs),
            "chunks": len(index.chunks),
        }

    @app.get("/api/documents", response_model=list[DocumentInfo])
    def list_documents():
        return list(index.docs.values())

    @app.post("/api/documents", response_model=DocumentInfo)
    def upload(file: UploadFile, background: BackgroundTasks):
        name = Path(file.filename or "document").name
        ext = Path(name).suffix.lower()
        if ext not in ALLOWED:
            raise HTTPException(400, f"Unsupported file type {ext}. Allowed: {', '.join(sorted(ALLOWED))}")
        doc_id = uuid.uuid4().hex[:12]
        dest = s.uploads_dir / f"{doc_id}{ext}"
        with dest.open("wb") as f:
            shutil.copyfileobj(file.file, f)
        info = DocumentInfo(id=doc_id, name=name)
        index.upsert_doc(info)
        background.add_task(ingest, doc_id, dest)
        return info

    @app.delete("/api/documents/{doc_id}")
    def delete(doc_id: str):
        if doc_id not in index.docs:
            raise HTTPException(404, "Unknown document")
        index.delete_doc(doc_id)
        for f in s.uploads_dir.glob(f"{doc_id}.*"):
            f.unlink(missing_ok=True)
        return {"deleted": doc_id}

    @app.get("/api/documents/{doc_id}/file")
    def get_file(doc_id: str):
        info = index.docs.get(doc_id)
        files = sorted(s.uploads_dir.glob(f"{doc_id}.*"))
        if not info or not files:
            raise HTTPException(404, "Unknown document")
        return FileResponse(files[0], filename=info.name, content_disposition_type="inline")

    @app.post("/api/chat")
    def chat(req: ChatRequest):
        if not req.question.strip():
            raise HTTPException(400, "Empty question")

        def events():
            try:
                for ev in agent.run(req):
                    yield f"data: {json.dumps(ev, ensure_ascii=False)}\n\n"
            except Exception as e:
                log.exception("agent failed")
                yield f"data: {json.dumps({'type': 'error', 'message': str(e)})}\n\n"
                yield f"data: {json.dumps({'type': 'done'})}\n\n"

        return StreamingResponse(events(), media_type="text/event-stream",
                                 headers={"Cache-Control": "no-cache", "X-Accel-Buffering": "no"})

    if FRONTEND_DIST.exists():  # serve the built React app in production
        app.mount("/", StaticFiles(directory=FRONTEND_DIST, html=True), name="frontend")

    return app


app = create_app()
