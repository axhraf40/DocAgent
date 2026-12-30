"""Base vectorielle Qdrant : recherche multimodale par page, et recherche texte seul pour comparer.

Deux collections :
- pages     un point par page, avec le vecteur de l'IMAGE de la page ;
- passages  des extraits, issus du texte du PDF ("texte") ou de la lecture du modèle de vision
            ("vision"), avec un vecteur dense et un vecteur de mots-clés (BM25).
"""
from __future__ import annotations

import logging
import re
import threading
import unicodedata
import uuid
import zlib
from collections import Counter
from pathlib import Path
from typing import Any

from qdrant_client import QdrantClient, models

from .config import Settings
from .ingestion import has_text_layer
from .llm import LLMClient, LLMError
from .schemas import PageHit, PageRecord, TextHit

log = logging.getLogger(__name__)

PAGES, PASSAGES = "pages", "passages"
DENSE, SPARSE = "dense", "mots"
NATIVE, VISION = "texte", "vision"

PASSAGE_SIZE, PASSAGE_OVERLAP = 1200, 200  # caractères
ELEMENT_SIZE = 6000                        # un tableau reste entier jusqu'à cette taille
RRF_K = 60
BM25_K1, BM25_B, BM25_AVG = 1.2, 0.75, 110

STOPWORDS = set(
    "le la les de des du un une et ou en dans sur pour par avec au aux est sont ce cette ces qui que quoi quel "
    "quelle quels quelles se sa son ses il elle ils elles ne pas plus chez entre the of and to in for is".split())
LINE_BREAK = re.compile(r"([^\W\d_]+)[-\u00ad]\s*\n\s*([^\W\d_]+)")


class Store:
    def __init__(self, settings: Settings, llm: LLMClient):
        self.s, self.llm = settings, llm
        self._lock = threading.RLock()
        if settings.qdrant_url:
            self.client = QdrantClient(url=settings.qdrant_url, timeout=30)
        else:
            path = settings.data_dir / "qdrant"
            path.mkdir(parents=True, exist_ok=True)
            self.client = QdrantClient(path=str(path), force_disable_check_same_thread=True)
        self._create(PAGES, sparse=False)
        self._create(PASSAGES, sparse=True)

    def close(self) -> None:
        with self._lock:
            self.client.close()

    def _create(self, name: str, sparse: bool) -> None:
        if self.client.collection_exists(name):
            size = self.client.get_collection(name).config.params.vectors[DENSE].size
            if size != self.s.embedding_dim:
                raise RuntimeError(
                    f"EMBEDDING_DIM vaut {self.s.embedding_dim}, mais la base a été créée avec {size}. "
                    f"Remettez {size} dans .env, ou videz la base et indexez de nouveau les documents.")
            return
        self.client.create_collection(
            name,
            vectors_config={DENSE: models.VectorParams(size=self.s.embedding_dim, distance=models.Distance.COSINE)},
            sparse_vectors_config={SPARSE: models.SparseVectorParams(modifier=models.Modifier.IDF)} if sparse else None)
        if self.s.qdrant_url:  # sans effet sur la base embarquée
            for field, kind in (("doc_id", "keyword"), ("page", "integer"), ("kind", "keyword"), ("model", "keyword")):
                self.client.create_payload_index(name, field, kind)

    # ---------- écriture ----------
    def add_page(self, record: PageRecord, embed: bool = True) -> str:
        """Indexe une page, en remplaçant sa version précédente.

        Renvoie un message vide, ou la raison pour laquelle les vecteurs denses manquent :
        la page reste alors trouvable par mots-clés.
        """
        passages = _passages(record)
        problem, image_vector, vectors = "", None, []
        if embed and self.llm.has_embeddings:
            try:
                image_vector = self.llm.embed_image(record.image_path)
                vectors = self.llm.embed_texts([t for _, t in passages]) if passages else []
            except LLMError as e:
                log.warning("vecteurs indisponibles pour %s p. %s : %s", record.doc_name, record.page, e)
                problem, image_vector, vectors = str(e), None, []

        base = {"doc_id": record.doc_id, "doc_name": record.doc_name, "page": record.page,
                "image": self._relative(record.image_path),
                "model": self.s.embedding_model if image_vector else ""}
        reading = record.reading
        page_point = models.PointStruct(
            id=_id(record.doc_id, record.page),
            vector={DENSE: image_vector} if image_vector else {},
            payload=base | {
                "text": record.text if has_text_layer(record.text) or not reading else reading.text or record.text,
                "summary": reading.summary if reading else "",
                "visual_text": _visual_text(record),
                "kinds": list(dict.fromkeys(e.kind for e in reading.elements)) if reading else []})
        points = []
        for i, (kind, text) in enumerate(passages):
            vector: dict[str, Any] = {SPARSE: _sparse_document(text)}
            if vectors:
                vector[DENSE] = vectors[i]
            points.append(models.PointStruct(id=_id(record.doc_id, record.page, i), vector=vector,
                                             payload=base | {"kind": kind, "text": text}))
        with self._lock:
            self.client.delete(PASSAGES, models.FilterSelector(filter=models.Filter(
                must=[_match("doc_id", record.doc_id), _match("page", record.page)])), wait=True)
            self.client.upsert(PAGES, [page_point], wait=True)
            if points:
                self.client.upsert(PASSAGES, points, wait=True)
        return problem

    def delete_document(self, doc_id: str) -> None:
        selector = models.FilterSelector(filter=models.Filter(must=[_match("doc_id", doc_id)]))
        with self._lock:
            for name in (PAGES, PASSAGES):
                self.client.delete(name, selector, wait=True)

    def rename_document(self, doc_id: str, name: str) -> None:
        """Le nom est recopié dans chaque point : il suit la source du document quand elle change."""
        where = models.Filter(must=[_match("doc_id", doc_id)])
        with self._lock:
            for collection in (PAGES, PASSAGES):
                self.client.set_payload(collection, {"doc_name": name}, points=where, wait=True)

    # ---------- recherche ----------
    def search_pages(self, query: str, limit: int, doc_ids: list[str] | None = None) -> list[PageHit]:
        """Recherche multimodale : image de la page, sens du texte et mots-clés, fusionnés par rang."""
        if doc_ids is not None and not doc_ids:
            return []
        depth = limit * 6
        rankings: dict[str, list[str]] = {}
        vector = self._query_vector(query)
        if vector:
            rankings["image"] = _page_ids(self._dense(PAGES, vector, limit * 3, doc_ids))
            rankings["texte"] = _page_ids(self._dense(PASSAGES, vector, depth, doc_ids))
        rankings["mots-clés"] = _page_ids(self._keywords(query, depth, doc_ids))

        scores: dict[str, float] = {}
        found_by: dict[str, list[str]] = {}
        for method, ids in rankings.items():
            for rank, page_id in enumerate(ids, 1):
                scores[page_id] = scores.get(page_id, 0) + 1 / (RRF_K + rank)
                found_by.setdefault(page_id, []).append(method)
        best = sorted(scores, key=scores.get, reverse=True)[:limit]
        if not best:
            return []
        with self._lock:
            found = {str(p.id): p.payload for p in self.client.retrieve(PAGES, best, with_payload=True)}
        return [PageHit(doc_id=p["doc_id"], doc_name=p["doc_name"], page=p["page"],
                        image_path=self._absolute(p["image"]), score=scores[i], kinds=p["kinds"],
                        summary=p["summary"], text=p["text"], visual_text=p["visual_text"], found_by=found_by[i])
                for i in best if (p := found.get(i))]

    def search_text(self, query: str, limit: int, doc_ids: list[str] | None = None) -> list[TextHit]:
        """RAG texte seul : uniquement le texte extrait du PDF, sans rien de ce qu'a lu la vision."""
        if doc_ids is not None and not doc_ids:
            return []
        vector = self._query_vector(query)
        rankings = [self._keywords(query, limit * 4, doc_ids, NATIVE)]
        if vector:
            rankings.append(self._dense(PASSAGES, vector, limit * 4, doc_ids, NATIVE))
        scores: dict[Any, float] = {}
        payloads: dict[Any, dict] = {}
        for ranking in rankings:
            for rank, point in enumerate(ranking, 1):
                scores[point.id] = scores.get(point.id, 0) + 1 / (RRF_K + rank)
                payloads[point.id] = point.payload
        return [TextHit(doc_id=p["doc_id"], doc_name=p["doc_name"], page=p["page"], text=p["text"],
                        image_path=self._absolute(p["image"]), score=scores[i])
                for i in sorted(scores, key=scores.get, reverse=True)[:limit] if (p := payloads[i])]

    def _query_vector(self, query: str) -> list[float] | None:
        if not self.llm.has_embeddings:
            return None
        try:
            return self.llm.embed_query(query)
        except LLMError as e:
            log.warning("recherche par mots-clés seulement : %s", e)
            return None

    def _dense(self, name, vector, limit, doc_ids, kind=None):
        # Des vecteurs de deux modèles différents ne se comparent pas.
        where = _where(doc_ids, kind, self.s.embedding_model)
        with self._lock:
            return self.client.query_points(name, query=vector, using=DENSE, limit=limit, query_filter=where).points

    def _keywords(self, query, limit, doc_ids, kind=None):
        words = sorted({_term(w) for w in tokenize(query)})
        if not words:
            return []
        sparse = models.SparseVector(indices=words, values=[1.0] * len(words))
        with self._lock:
            return self.client.query_points(PASSAGES, query=sparse, using=SPARSE, limit=limit,
                                            query_filter=_where(doc_ids, kind)).points

    # Les chemins sont enregistrés par rapport à data_dir, pour rester valables dans Docker
    # ou si le dossier du projet est déplacé.
    def _relative(self, path: str) -> str:
        try:
            return Path(path).resolve().relative_to(self.s.data_dir.resolve()).as_posix()
        except ValueError:
            return str(path)

    def _absolute(self, path: str) -> str:
        return str(self.s.data_dir / path)


def tokenize(text: str) -> list[str]:
    text = unicodedata.normalize("NFKD", text.lower())
    text = "".join(c for c in text if not unicodedata.combining(c))
    words = re.findall(r"\d+(?:[.,]\d+)?(?![^\W\d_])|[^\W_]+", text)
    return [_stem(w.replace(",", ".")) for w in words if w not in STOPWORDS and (len(w) > 1 or w.isdigit())]


def _stem(word: str) -> str:
    return word[:-1] if len(word) > 4 and word[-1] in "sx" else word


def _term(word: str) -> int:
    return zlib.crc32(word.encode())


def _document_words(text: str) -> list[str]:
    """Mots du texte, plus les mots coupés en fin de ligne une fois recollés ("créati-" + "nine")."""
    joined = [a + b for a, b in LINE_BREAK.findall(text)]
    return tokenize(text) + tokenize(" ".join(joined))


def _sparse_document(text: str) -> models.SparseVector:
    words = _document_words(text)
    norm = BM25_K1 * (1 - BM25_B + BM25_B * len(words) / BM25_AVG)
    weights: dict[int, float] = {}
    for word, n in Counter(words).items():
        weights[_term(word)] = n * (BM25_K1 + 1) / (n + norm)
    return models.SparseVector(indices=list(weights), values=list(weights.values()))


def _id(doc_id: str, page: int, passage: int | None = None) -> str:
    return str(uuid.uuid5(uuid.NAMESPACE_URL, f"docagent:{doc_id}:{page}:{'' if passage is None else passage}"))


def _page_ids(points) -> list[str]:
    return list(dict.fromkeys(_id(p.payload["doc_id"], p.payload["page"]) for p in points))


def _match(field: str, value) -> models.FieldCondition:
    return models.FieldCondition(key=field, match=models.MatchValue(value=value))


def _where(doc_ids: list[str] | None, kind: str | None = None, model: str | None = None) -> models.Filter | None:
    must = []
    if doc_ids is not None:
        must.append(models.FieldCondition(key="doc_id", match=models.MatchAny(any=doc_ids)))
    if kind:
        must.append(_match("kind", kind))
    if model is not None:
        must.append(_match("model", model))
    return models.Filter(must=must) if must else None


def _visual_text(record: PageRecord) -> str:
    if not record.reading:
        return ""
    return "\n\n".join(f"**{e.title or e.kind.capitalize()}** ({e.kind})\n\n{e.content}".strip()
                       for e in record.reading.elements)


def _passages(record: PageRecord) -> list[tuple[str, str]]:
    out = [(NATIVE, t) for t in split_text(record.text, PASSAGE_SIZE, PASSAGE_OVERLAP)]
    if r := record.reading:
        out += [(VISION, r.summary)] if r.summary else []
        out += [(VISION, t) for t in split_text(r.text, PASSAGE_SIZE, PASSAGE_OVERLAP)]
        for e in r.elements:
            head = f"{e.kind} : {e.title}\n" if e.title else f"{e.kind}\n"
            out += [(VISION, head + t) for t in split_text(e.content, ELEMENT_SIZE, 0) or [""]]
    return out


def split_text(text: str, size: int, overlap: int) -> list[str]:
    """Découpe un texte sur les fins de ligne ou de phrase, avec recouvrement."""
    text = text.strip()
    out, start = [], 0
    while start < len(text):
        end = min(start + size, len(text))
        if end < len(text):
            for mark in ("\n", ". ", " "):
                cut = text.rfind(mark, start + size // 2, end)
                if cut != -1:
                    end = cut + len(mark)
                    break
        if piece := text[start:end].strip():
            out.append(piece)
        if end == len(text):
            break
        start = end - overlap
    return out
