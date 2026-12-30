"""Corpus fourni avec l'application : documents de la HAS et leurs références."""
from __future__ import annotations

import json
import logging
import re
from pathlib import Path

from pydantic import BaseModel

log = logging.getLogger(__name__)

MONTHS = ("janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre",
          "novembre", "décembre")


class CorpusDocument(BaseModel):
    sha256: str
    file: Path
    pages: int
    title: str
    year: str  # « 2024 », ou « 2021, mise à jour 2023 »
    publisher: str
    date: str  # « 30 mai 2024 »
    url: str
    note: str = ""  # avertissement des documents anciens
    skip_pages: list[int] = []  # bibliographie, participants...

    @property
    def id(self) -> str:
        """Identifiant du document dans la bibliothèque, tiré de son contenu."""
        return self.sha256[:16]

    @property
    def pages_to_read(self) -> int:
        return self.pages - len(self.skip_pages)


class Corpus:
    def __init__(self, folder: Path):
        manifest = folder / "manifest.json"
        self.documents: list[CorpusDocument] = []
        if manifest.exists():
            raw = json.loads(manifest.read_text(encoding="utf-8"))
            self.documents = [_document(folder, d) for d in raw]
        self._by_hash = {d.sha256: d for d in self.documents}

    def find(self, sha256: str) -> CorpusDocument | None:
        return self._by_hash.get(sha256)

    def has(self, doc_id: str) -> bool:
        return any(d.id == doc_id for d in self.documents)

    def missing(self, known_ids: set[str]) -> list[CorpusDocument]:
        """Documents pas encore ajoutés, les plus courts d'abord : les synthèses servent plus vite."""
        return sorted((d for d in self.documents if d.id not in known_ids and d.file.exists()),
                      key=lambda d: d.pages_to_read)


def _document(folder: Path, d: dict) -> CorpusDocument:
    validated = d["date_validation"]
    year, month, day = map(int, re.match(r"(\d{4})-(\d\d)-(\d\d)", validated).groups())
    date, years = f"{'1er' if day == 1 else day} {MONTHS[month - 1]} {year}", str(year)
    if update := re.search(r"\(mise à jour (.*?(\d{4}))\)", validated):
        date += f", mise à jour {update[1]}"
        years += f", mise à jour {update[2]}"
    return CorpusDocument(
        sha256=d["sha256"], file=folder / d["fichier"], pages=d["pages"], title=d["titre"], year=years,
        publisher=d["editeur"], date=date, url=d["url_pdf"], note=_note(d.get("statut", "")),
        skip_pages=d.get("pages_sans_contenu_medical", []))


def _note(status: str) -> str:
    """Le manifeste marque « En vigueur » les documents qui n'appellent pas de réserve."""
    if not status or status.startswith("En vigueur"):
        return ""
    return "Document ancien : " + re.split(r"signale que | : ", status)[-1].rstrip(".")
