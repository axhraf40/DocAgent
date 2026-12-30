"""Split page contents into overlapping chunks, preferring paragraph boundaries."""
from __future__ import annotations

import hashlib

from ..schemas import Chunk
from .parser import PageContent


def _split(text: str, size: int, overlap: int) -> list[str]:
    text = text.strip()
    if len(text) <= size:
        return [text] if text else []
    paragraphs = [p.strip() for p in text.split("\n\n") if p.strip()]
    chunks, current = [], ""
    for p in paragraphs:
        while len(p) > size:  # very long paragraph: hard split
            head, p = p[:size], p[size - overlap :]
            if current:
                chunks.append(current)
                current = ""
            chunks.append(head)
        if len(current) + len(p) + 2 <= size:
            current = f"{current}\n\n{p}" if current else p
        else:
            if current:
                chunks.append(current)
            tail = current[-overlap:] if current else ""
            current = f"{tail}\n\n{p}" if tail else p
    if current:
        chunks.append(current)
    return chunks


def chunk_pages(doc_id: str, doc_name: str, pages: list[PageContent], size: int, overlap: int) -> list[Chunk]:
    out: list[Chunk] = []
    for pc in pages:
        for i, piece in enumerate(_split(pc.text, size, overlap)):
            cid = hashlib.sha1(f"{doc_id}:{pc.page}:{pc.modality}:{i}".encode()).hexdigest()[:16]
            out.append(Chunk(id=cid, doc_id=doc_id, doc_name=doc_name, page=pc.page, modality=pc.modality, text=piece))
    return out
