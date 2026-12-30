"""Hybrid search index: BM25 keyword search + optional embeddings (via API).

Results of both are merged with Reciprocal Rank Fusion (RRF). Everything is kept
in memory and saved to data/index/ as JSON + .npy, which is enough for a few
thousand pages. The interface is small so it can later be swapped for Qdrant/Chroma.
"""
from __future__ import annotations

import json
import re
import threading
import unicodedata
from pathlib import Path

import numpy as np
from rank_bm25 import BM25Okapi

from .schemas import Chunk, DocumentInfo

_STOP = set(
    "the a an of and or to in on for is are was were be by with as at from that this it "
    "le la les de des du un une et ou en dans sur pour par avec au aux est sont ce cette qui que".split()
)


def tokenize(text: str) -> list[str]:
    text = unicodedata.normalize("NFKD", text.lower())
    text = "".join(c for c in text if not unicodedata.combining(c))
    return [t for t in re.findall(r"\w+", text) if t not in _STOP and len(t) > 1]


class Index:
    def __init__(self, path: Path):
        self.path = path
        self.path.mkdir(parents=True, exist_ok=True)
        self.lock = threading.Lock()
        self.chunks: list[Chunk] = []
        self.docs: dict[str, DocumentInfo] = {}
        self.vectors: np.ndarray | None = None  # aligned with self.chunks, or None
        self._bm25: BM25Okapi | None = None
        self._tokens: list[set[str]] = []
        self._load()

    # ---------- persistence ----------
    def _load(self):
        f = self.path / "index.json"
        if f.exists():
            data = json.loads(f.read_text(encoding="utf-8"))
            self.chunks = [Chunk(**c) for c in data["chunks"]]
            self.docs = {d["id"]: DocumentInfo(**d) for d in data["docs"]}
            for d in self.docs.values():  # a crash during ingestion leaves "processing"
                if d.status == "processing":
                    d.status, d.error = "error", "Interrupted, please re-upload"
        v = self.path / "vectors.npy"
        if v.exists():
            vec = np.load(v)
            self.vectors = vec if len(vec) == len(self.chunks) else None
        self._rebuild_bm25()

    def _save(self):
        data = {"chunks": [c.model_dump() for c in self.chunks], "docs": [d.model_dump() for d in self.docs.values()]}
        (self.path / "index.json").write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")
        v = self.path / "vectors.npy"
        if self.vectors is not None:
            np.save(v, self.vectors)
        elif v.exists():
            v.unlink()

    def _rebuild_bm25(self):
        corpus = [tokenize(c.text) or ["_"] for c in self.chunks]
        self._tokens = [set(t) for t in corpus]
        self._bm25 = BM25Okapi(corpus) if corpus else None

    # ---------- documents ----------
    def upsert_doc(self, info: DocumentInfo):
        with self.lock:
            self.docs[info.id] = info
            self._save()

    def add_chunks(self, chunks: list[Chunk], vectors: list[list[float]] | None):
        with self.lock:
            had_vectors = self.vectors is not None or not self.chunks
            self.chunks.extend(chunks)
            if vectors is not None and had_vectors:
                new = np.asarray(vectors, dtype=np.float32)
                new /= np.linalg.norm(new, axis=1, keepdims=True) + 1e-9
                self.vectors = new if self.vectors is None else np.vstack([self.vectors, new])
            else:
                self.vectors = None  # mixed state: fall back to BM25 only
            self._rebuild_bm25()
            self._save()

    def delete_doc(self, doc_id: str):
        with self.lock:
            keep = [i for i, c in enumerate(self.chunks) if c.doc_id != doc_id]
            self.chunks = [self.chunks[i] for i in keep]
            if self.vectors is not None:
                self.vectors = self.vectors[keep] if keep else None
            self.docs.pop(doc_id, None)
            self._rebuild_bm25()
            self._save()

    # ---------- search ----------
    def search(self, query: str, k: int, query_vector: list[float] | None = None,
               doc_ids: list[str] | None = None) -> list[Chunk]:
        with self.lock:
            if not self.chunks:
                return []
            allowed = np.array([doc_ids is None or c.doc_id in doc_ids for c in self.chunks])
            rankings: list[np.ndarray] = []

            q = tokenize(query)
            if q and self._bm25 is not None:
                # keep only chunks sharing at least one term (BM25 scores can be <= 0 on tiny corpora)
                qs = set(q)
                matches = np.array([bool(qs & t) for t in self._tokens])
                scores = np.where(allowed & matches, self._bm25.get_scores(q), -np.inf)
                order = np.argsort(-scores)
                rankings.append(order[np.isfinite(scores[order])][: k * 4])

            if query_vector is not None and self.vectors is not None:
                qv = np.asarray(query_vector, dtype=np.float32)
                qv /= np.linalg.norm(qv) + 1e-9
                sims = np.where(allowed, self.vectors @ qv, -np.inf)
                order = np.argsort(-sims)
                rankings.append(order[np.isfinite(sims[order])][: k * 4])

            fused: dict[int, float] = {}
            for ranking in rankings:
                for rank, idx in enumerate(ranking):
                    fused[int(idx)] = fused.get(int(idx), 0.0) + 1.0 / (60 + rank)
            best = sorted(fused, key=fused.get, reverse=True)[:k]
            return [self.chunks[i] for i in best]
