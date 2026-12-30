"""Service interne de l'assistant : lecture des documents, recherche et réponses.

Le site, écrit en Rust, est le seul à l'appeler. Il écoute sur 127.0.0.1 et refuse toute requête sans la clé partagée.
Lancement : python -m docagent.worker
"""
from __future__ import annotations

import asyncio
import hmac
import json
import logging
import os
import threading
import time
from typing import Any

import uvicorn
from starlette.applications import Starlette
from starlette.concurrency import run_in_threadpool
from starlette.requests import Request
from starlette.responses import FileResponse, JSONResponse, Response, StreamingResponse
from starlette.routing import Route

from .agent import Agent
from .config import Settings, get_settings
from .library import Library
from .llm import LLMClient, LLMError, parse_json, reader
from .schemas import Message, PageRecord, Reference
from .store import Store, _visual_text

log = logging.getLogger(__name__)
KEEPALIVE = 10  # secondes entre deux signes de vie pendant une longue réponse


class NotFound(ValueError):
    """Document ou page absent de la bibliothèque."""


def page_content(record: PageRecord) -> dict[str, Any]:
    return record.model_dump(exclude={"image_path"}) | {"visual_text": _visual_text(record)}


class Worker:
    def __init__(self, settings: Settings, llm: LLMClient, store, library: Library, agent: Agent, key: str):
        self.settings, self.llm, self.store, self.library, self.agent, self.key = settings, llm, store, library, agent, key

    def app(self) -> Starlette:
        def route(path, function, method="GET"):
            return Route(path, self._guard(function), methods=[method])

        return Starlette(routes=[
            route("/health", self.health), route("/models", self.models),
            route("/documents", self.documents), route("/documents", self.add, "POST"),
            route("/documents/{id}", self.remove, "DELETE"), route("/documents/{id}/resume", self.resume, "POST"),
            route("/documents/{id}/reference", self.reference, "PUT"), route("/documents/{id}/file", self.file),
            route("/documents/{id}/pages", self.pages), route("/documents/{id}/pages/{page:int}", self.page),
            route("/documents/{id}/pages/{page:int}/image", self.image),
            route("/corpus", self.corpus, "POST"), route("/search", self.search, "POST"),
            route("/ask", self.ask, "POST"), route("/complete", self.complete, "POST")])

    def _guard(self, function):
        async def endpoint(request: Request) -> Response:
            if not hmac.compare_digest(request.headers.get("x-worker-key", "").encode(), self.key.encode()):
                return JSONResponse({"detail": "Accès refusé."}, 403)
            try:
                result = await function(request)
            except LLMError as e:
                return JSONResponse({"detail": str(e)}, 503)
            except NotFound as e:
                return JSONResponse({"detail": str(e)}, 404)
            except (ValueError, KeyError, TypeError) as e:
                return JSONResponse({"detail": str(e)}, 400)
            return result if isinstance(result, Response) else JSONResponse(result)

        return endpoint

    def _known(self, request: Request) -> str:
        doc_id = request.path_params["id"]
        if not any(d.id == doc_id for d in self.library.documents()):
            raise NotFound("Document introuvable.")
        return doc_id

    # Documents

    async def health(self, _):
        return {"ok": True}

    async def models(self, _):
        now = time.monotonic()
        return {"ready": self.llm.ready, "models": self.llm.models, "calls": self.llm.calls,
                "failures": {m: round(now - at) for m, at in self.llm.failures.items()}}

    async def documents(self, _):
        corpus = {d.id: d.file.stem for d in self.library.corpus.documents}
        out = []
        for d in self.library.documents():
            file = self._file(d.id)
            out.append(d.model_dump() | {"label": d.label, "origin": d.origin, "useful_pages": d.useful_pages,
                                         "size": file.stat().st_size if file else 0, "corpus": corpus.get(d.id, "")})
        return {"documents": out, "missing_corpus": len(self.library.missing_corpus())}

    def _file(self, doc_id: str):
        path = self.library.file(doc_id)
        return path if path and path.exists() else None

    async def add(self, request: Request):
        data = await request.body()
        info = await run_in_threadpool(self.library.add, request.query_params["name"], data)
        return info.model_dump() | {"label": info.label}

    async def remove(self, request: Request):
        await run_in_threadpool(self.library.remove, self._known(request))
        return {}

    async def resume(self, request: Request):
        await run_in_threadpool(self.library.resume, self._known(request))
        return {}

    async def reference(self, request: Request):
        reference = Reference.model_validate(await request.json())
        await run_in_threadpool(self.library.set_reference, self._known(request), reference)
        return {}

    async def corpus(self, _):
        await run_in_threadpool(self.library.add_corpus)
        return {}

    async def file(self, request: Request):
        path = self._file(self._known(request))
        if not path:
            raise NotFound("Fichier introuvable.")
        return FileResponse(path)

    def _page(self, request: Request) -> PageRecord:
        record = self.library.page(self._known(request), request.path_params["page"])
        if not record:
            raise NotFound("Page introuvable.")
        return record

    async def page(self, request: Request):
        return page_content(await run_in_threadpool(self._page, request))

    async def pages(self, request: Request):
        """Toutes les pages d'un document, pour le lire en entier."""
        doc_id = self._known(request)

        def read() -> list[dict[str, Any]]:
            total = next((d.pages for d in self.library.documents() if d.id == doc_id), 0)
            return [page_content(r) for n in range(1, total + 1) if (r := self.library.page(doc_id, n))]

        return {"pages": await run_in_threadpool(read)}

    async def image(self, request: Request):
        return FileResponse((await run_in_threadpool(self._page, request)).image_path)

    # Recherche et réponses

    async def search(self, request: Request):
        body = await request.json()
        hits = await run_in_threadpool(self.store.search_pages, body["query"], min(int(body.get("limit", 6)), 20), body.get("doc_ids"))
        return {"pages": [h.model_dump(exclude={"image_path"}) for h in hits]}

    async def complete(self, request: Request):
        """Un seul appel au modèle, sans documents : brouillon de compétence, choix d'un outil, plan d'une recherche."""
        body = await request.json()
        messages, limit = body["messages"], int(body.get("max_tokens", 3000))

        def call() -> dict[str, Any]:
            before = self.llm.calls
            with self.llm.prefer(body.get("model", "")) as used:
                text = self.llm.chat(messages, temperature=0 if body.get("json") else 0.2, max_tokens=limit)
                return {"text": text, "json": parse_json(text) if body.get("json") else None, "models": list(used),
                        "calls": self.llm.calls - before}

        return await run_in_threadpool(call)

    async def ask(self, request: Request):
        """Événements de l'agent, un objet JSON par ligne. Fermer la connexion arrête la réponse."""
        body = await request.json()
        history = [Message.model_validate(m) for m in body.get("history", [])]
        loop, queue, stopped = asyncio.get_running_loop(), asyncio.Queue(), threading.Event()

        def work():
            try:
                for event in self.agent.run(body["question"], history, body.get("doc_ids"), body.get("mode", "multimodal"),
                                            body.get("model", ""), bool(body.get("quick")), body.get("extra", ""),
                                            body.get("tools", ""), body.get("note", "")):
                    if stopped.is_set():
                        return
                    loop.call_soon_threadsafe(queue.put_nowait, event.model_dump())
            except Exception:
                log.exception("réponse interrompue")
                loop.call_soon_threadsafe(queue.put_nowait, {"type": "error", "data": {"message": "La réponse a été interrompue."}})
            finally:
                loop.call_soon_threadsafe(queue.put_nowait, None)

        async def lines():
            threading.Thread(target=work, daemon=True, name="docagent-reponse").start()
            try:
                while True:
                    try:
                        event = await asyncio.wait_for(queue.get(), KEEPALIVE)
                    except TimeoutError:
                        yield b"\n"  # ligne vide : la réponse est toujours en cours
                        continue
                    if event is None:
                        return
                    yield json.dumps(event, ensure_ascii=False).encode() + b"\n"
            finally:
                stopped.set()

        return StreamingResponse(lines(), media_type="application/x-ndjson")


def build(settings: Settings, key: str) -> Worker:
    llm = LLMClient(settings)
    store = Store(settings, llm)
    library = Library(settings, reader(settings, llm), store)
    return Worker(settings, llm, store, library, Agent(settings, llm, store, library.catalogue), key)


def main() -> None:
    logging.basicConfig(level=logging.INFO, format="%(levelname)s %(name)s : %(message)s")
    key = os.environ.get("WORKER_KEY", "")
    if len(key) < 20:
        raise SystemExit("WORKER_KEY est absente. Le site démarre ce service et lui donne sa clé : lancez docagent-site.")
    uvicorn.run(build(get_settings(), key).app(), host=os.environ.get("WORKER_HOST", "127.0.0.1"),
                port=int(os.environ.get("WORKER_PORT", "8601")), log_level="warning")


if __name__ == "__main__":
    main()
