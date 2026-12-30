"""Bibliothèque : dépôt, indexation en arrière-plan et suivi des documents."""
from __future__ import annotations

import hashlib
import json
import logging
import os
import queue
import re
import shutil
import threading
import time
from pathlib import Path

from pydantic import BaseModel, Field, ValidationError

from .config import Settings
from .corpus import Corpus, CorpusDocument
from .ingestion import UnreadablePage, check_file, read_page, render_pages, visual_pages
from .llm import LLMClient, LLMError
from .schemas import DocumentInfo, PageReading, PageRecord, Reference
from .store import Store

log = logging.getLogger(__name__)

# Mots courants qui suffisent à reconnaître la langue d'un document.
LANGUAGES = {
    "français": set("le la les de des du un une et en est dans pour avec sur par qui sont chez au aux ou".split()),
    "anglais": set("the of and to in is for with that are be from this was or by on as at".split()),
    "espagnol": set("el los las de del un una es en y para con por que son se como al".split()),
}

MAX_UNREADABLE = 3  # pages illisibles d'affilée avant d'arrêter les appels au modèle de vision


class _Entry(BaseModel):
    """Ce que le registre retient d'un document."""

    info: DocumentInfo
    file: str
    indexed: set[int] = Field(default_factory=set)
    embedded: set[int] = Field(default_factory=set)  # pages dont les vecteurs sont dans la base
    embedding_model: str = ""


class Library:
    def __init__(self, settings: Settings, llm: LLMClient, store: Store):
        self.s, self.llm, self.store = settings, llm, store
        self.corpus = Corpus(settings.corpus_dir)
        for folder in (settings.files_dir, settings.pages_dir, settings.readings_dir):
            folder.mkdir(parents=True, exist_ok=True)
        self._registry = settings.data_dir / "documents.json"
        self._lock = threading.RLock()
        self._entries = self._load()
        # Un seul document à la fois : les modèles gratuits limitent le nombre d'appels par minute.
        self._jobs: queue.Queue[tuple[str, bool]] = queue.Queue()  # document, et lecture des images ou texte seul
        for doc_id, entry in self._entries.items():
            if entry.info.status == "incomplet" and len(entry.indexed) < max(1, entry.info.useful_pages):  # texte manquant
                entry.info.status = "en_cours"
                self._jobs.put((doc_id, False))
        threading.Thread(target=self._work, name="indexation", daemon=True).start()

    # ---------- lecture ----------
    def documents(self) -> list[DocumentInfo]:
        with self._lock:
            return [e.info.model_copy() for e in self._entries.values()]

    def page(self, doc_id: str, page: int) -> PageRecord | None:
        with self._lock:
            entry = self._entries.get(doc_id)
        image = self._image(doc_id, page)
        if not entry or not image.exists():
            return None
        text_file = image.with_suffix(".txt")
        return PageRecord(doc_id=doc_id, doc_name=entry.info.label, page=page, image_path=str(image),
                          text=text_file.read_text(encoding="utf-8") if text_file.exists() else "",
                          reading=self._cached_reading(doc_id, page))

    # ---------- actions ----------
    def file(self, doc_id: str) -> Path | None:
        """PDF d'origine."""
        with self._lock:
            entry = self._entries.get(doc_id)
        return self.s.files_dir / entry.file if entry else None

    def add(self, filename: str, data: bytes) -> DocumentInfo:
        """Enregistre un document et lance son indexation. ValueError si le fichier est refusé."""
        name = filename.replace("\\", "/").rsplit("/", 1)[-1]
        ext = check_file(name, data)
        sha256 = hashlib.sha256(data).hexdigest()
        doc_id = sha256[:16]
        with self._lock:
            entry = self._entries.get(doc_id)
            if entry and entry.info.status != "erreur":
                return entry.info.model_copy()
            _write_atomic(self.s.files_dir / f"{doc_id}{ext}", data)
            info = DocumentInfo(id=doc_id, name=name)
            if known := self.corpus.find(sha256):
                info = info.model_copy(update=known.model_dump(
                    include={"pages", "title", "year", "publisher", "date", "url", "note", "skip_pages"}))
                info.reference_from = "corpus"
            entry = _Entry(info=info, file=f"{doc_id}{ext}")
            self._entries[doc_id] = entry
            self._save()
            self._jobs.put((doc_id, True))
            return entry.info.model_copy()

    def missing_corpus(self) -> list[CorpusDocument]:
        """Documents du corpus fourni qui ne sont pas encore dans la bibliothèque."""
        with self._lock:
            return self.corpus.missing(set(self._entries))

    def add_corpus(self) -> None:
        for d in self.missing_corpus():
            self.add(d.file.name, d.file.read_bytes())

    def resume(self, doc_id: str) -> None:
        """Termine un document incomplet, sans relire les pages déjà lues."""
        with self._lock:
            entry = self._entries.get(doc_id)
            if not entry or entry.info.status == "en_cours":
                return
            entry.info.status, entry.info.message = "en_cours", ""
            self._save()
            self._jobs.put((doc_id, True))

    def set_reference(self, doc_id: str, reference: Reference) -> None:
        """Enregistre la source saisie par l'utilisateur. ValueError si le lien n'est pas une adresse web."""
        url = reference.url.strip()
        if url and not re.fullmatch(r"https?://[^\s<>\"]+", url):
            raise ValueError("Le lien doit commencer par http:// ou https:// et ne pas contenir d'espace.")
        with self._lock:
            entry = self._entries.get(doc_id)
            if not entry or entry.info.reference_from == "corpus":
                return
            self._apply_reference(entry, reference.model_copy(update={"url": url}), "saisie")

    def catalogue(self, doc_ids: list[str] | None = None) -> list[str]:
        """Titre et langue des documents consultables, pour préparer les recherches."""
        return [f"{' '.join(d.label.split())}{f' ({d.language})' if d.language else ''}"
                for d in self.documents() if d.pages_done and (doc_ids is None or d.id in doc_ids)]

    def remove(self, doc_id: str) -> None:
        with self._lock:
            entry = self._entries.pop(doc_id, None)
            if not entry:
                return
            self._save()
        self._purge(entry)

    def wait(self, timeout: float = 30) -> bool:
        """Attend la fin des indexations en cours. Utile aux tests et aux scripts."""
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if not self._jobs.unfinished_tasks:
                return True
            time.sleep(0.02)
        return False

    # ---------- indexation ----------
    def _work(self) -> None:
        while True:
            doc_id, vision = self._jobs.get()
            try:
                with self._lock:
                    entry = self._entries.get(doc_id)
                if entry:
                    self._index(entry, vision)
            except Exception:
                log.exception("indexation interrompue : %s", doc_id)
                with self._lock:
                    if self._entries.get(doc_id) is entry:
                        entry.info.status = "erreur"
                        entry.info.message = "L'indexation a échoué. Relancez-la, ou retirez puis déposez le document."
                        self._save()
            finally:
                self._jobs.task_done()

    def _index(self, entry: _Entry, vision: bool = True) -> None:
        info = entry.info
        numbers = []
        for number, image, text in render_pages(self.s.files_dir / entry.file, self.s.pages_dir / info.id,
                                                self.s.page_dpi):
            image.with_suffix(".txt").write_text(text, encoding="utf-8")
            numbers.append(number)
        info.pages = len(numbers)

        if entry.embedding_model != self.s.embedding_model:
            entry.embedded, entry.embedding_model = set(), self.s.embedding_model
        vision_problem = embed_problem = ""
        unreadable = 0
        self._count(entry)

        # Le texte d'abord, sans aucun appel à un modèle : tout le document répond déjà aux questions.
        useful = [n for n in numbers if n not in info.skip_pages]
        for number in useful:
            if number in entry.indexed or self._is_removed(entry):
                continue
            record = self.page(info.id, number)
            if record and record.text.strip():
                self.store.add_page(record, embed=False)
                entry.indexed.add(number)
        self._count(entry)

        # Puis la lecture des images : la première page donne la source, ensuite les tableaux et les figures.
        visual = visual_pages(self.s.files_dir / entry.file) if vision else set()
        if not vision:
            vision_problem, useful = "Reprenez la lecture pour les ajouter.", []
        for number in sorted(useful, key=lambda n: (n != 1, n not in visual, n)):
            if self._is_removed(entry):
                break
            record = self.page(info.id, number)
            if record is None:
                break  # document retiré entre-temps
            new_reading = False
            if record.reading is None and not vision_problem:
                try:
                    record.reading = read_page(self.llm, record.image_path, record.text, info.label,
                                               ask_reference=number == 1 and not info.reference_from)
                    _write_atomic(self._reading_file(info.id, number),
                                  record.reading.model_dump_json(indent=1).encode("utf-8"))
                    new_reading, unreadable = True, 0
                    if record.reading.reference and not info.reference_from:
                        with self._lock:
                            self._apply_reference(entry, record.reading.reference, "lecture")
                        record.doc_name = info.label
                except UnreadablePage as e:
                    log.warning("%s p. %s : %s", info.name, number, e)
                    unreadable += 1
                    if unreadable == MAX_UNREADABLE:
                        vision_problem = "Le modèle de vision ne répond pas dans le format attendu."
                except LLMError as e:  # quota, clé ou réseau : inutile d'insister sur les pages suivantes
                    vision_problem = str(e)

            embed = self.llm.has_embeddings and not embed_problem
            if number not in entry.indexed or new_reading or (embed and number not in entry.embedded):
                problem = self.store.add_page(record, embed=embed)
                embed_problem = embed_problem or problem
                entry.indexed.add(number)
                if embed and not problem:
                    entry.embedded.add(number)
                else:
                    entry.embedded.discard(number)
            self._count(entry)

        if self._is_removed(entry):
            with self._lock:
                gone = info.id not in self._entries
            if gone:
                self._purge(entry)
            return
        with self._lock:
            info.language = self._language(entry)
            info.status, info.message = self._outcome(entry, vision_problem, embed_problem)
            self._save()

    def _apply_reference(self, entry: _Entry, reference: Reference, origin: str) -> None:
        info = entry.info
        info.title, info.publisher, info.date, info.url = (
            " ".join(v.split()) for v in (reference.title, reference.publisher, reference.date, reference.url))
        years = re.findall(r"\b(?:19|20)\d\d\b", info.date)
        info.year, info.reference_from = years[-1] if years else "", origin
        self._save()
        self.store.rename_document(info.id, info.label)

    def _language(self, entry: _Entry) -> str:
        texts = []
        for number in sorted(entry.indexed)[:12]:
            if record := self.page(entry.info.id, number):
                texts.append(record.text or (record.reading.text if record.reading else ""))
        return detect_language(" ".join(texts))

    def _count(self, entry: _Entry) -> None:
        readings = [r for n in range(1, entry.info.pages + 1) if (r := self._cached_reading(entry.info.id, n))]
        kinds = [e.kind for r in readings for e in r.elements]
        with self._lock:
            entry.info.pages_done = len(entry.indexed)
            entry.info.pages_read = len(readings)
            entry.info.tables = kinds.count("tableau")
            entry.info.figures = len(kinds) - kinds.count("tableau")
            if not self._is_removed(entry):
                self._save()

    def _outcome(self, entry: _Entry, vision_problem: str, embed_problem: str) -> tuple[str, str]:
        info = entry.info
        parts = []
        if unread := info.useful_pages - info.pages_read:
            parts.append(f"{_pages(unread)} sans lecture des tableaux et figures. {vision_problem}".strip())
        missing = info.useful_pages - len(entry.embedded) if self.llm.has_embeddings else 0
        if missing:
            parts.append(f"{_pages(missing)} sans recherche par image. {embed_problem}".strip())
        return ("incomplet", " ".join(parts)) if parts else ("pret", "")

    # ---------- fichiers ----------
    def _is_removed(self, entry: _Entry) -> bool:
        with self._lock:
            return self._entries.get(entry.info.id) is not entry

    def _image(self, doc_id: str, page: int) -> Path:
        return self.s.pages_dir / doc_id / f"{page:04d}.jpg"

    def _reading_file(self, doc_id: str, page: int) -> Path:
        return self.s.readings_dir / doc_id / f"{page:04d}.json"

    def _cached_reading(self, doc_id: str, page: int) -> PageReading | None:
        file = self._reading_file(doc_id, page)
        try:
            return PageReading.model_validate_json(file.read_text(encoding="utf-8"))
        except (OSError, ValidationError):
            return None

    def _purge(self, entry: _Entry) -> None:
        doc_id = entry.info.id
        self.store.delete_document(doc_id)
        shutil.rmtree(self.s.pages_dir / doc_id, ignore_errors=True)
        shutil.rmtree(self.s.readings_dir / doc_id, ignore_errors=True)
        try:
            (self.s.files_dir / entry.file).unlink(missing_ok=True)
        except OSError:  # Windows : fichier encore ouvert par l'indexation, qui fera le ménage en s'arrêtant
            log.info("fichier encore utilisé : %s", entry.file)

    def _load(self) -> dict[str, _Entry]:
        if not self._registry.exists():
            return {}
        raw = json.loads(self._registry.read_text(encoding="utf-8"))
        entries = {e.info.id: e for e in (_Entry.model_validate(r) for r in raw)}
        for e in entries.values():
            if not e.info.reference_from and self.corpus.has(e.info.id):
                e.info.reference_from = "corpus"
            if e.info.status == "en_cours":
                e.info.status = "incomplet"
                e.info.message = "L'indexation a été interrompue. Reprenez-la pour terminer le document."
            elif e.info.status == "pret" and self.llm.has_embeddings and e.embedding_model != self.s.embedding_model:
                e.info.status = "incomplet"
                e.info.message = "Le modèle d'embeddings a changé. Reprenez l'indexation pour ce document."
        return entries

    def _save(self) -> None:
        data = [e.model_dump(mode="json") for e in self._entries.values()]
        _write_atomic(self._registry, json.dumps(data, ensure_ascii=False, indent=1).encode("utf-8"))


def detect_language(text: str) -> str:
    """Langue la plus probable, ou chaîne vide si le texte est trop court ou dans une autre langue."""
    words = re.findall(r"[^\W\d_]+", text.lower())
    scores = {name: sum(w in common for w in words) for name, common in LANGUAGES.items()}
    best = max(scores, key=scores.get)
    return best if scores[best] >= 5 and scores[best] / len(words) > 0.08 else ""


def _pages(n: int) -> str:
    return "1 page" if n == 1 else f"{n} pages"


def _write_atomic(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(path.name + ".tmp")
    tmp.write_bytes(data)
    for attempt in range(5):
        try:
            os.replace(tmp, path)
            return
        except PermissionError:  # Windows : un antivirus peut garder le fichier ouvert un instant
            if attempt == 4:
                raise
            time.sleep(0.1)
