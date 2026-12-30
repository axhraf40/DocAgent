"""Types partagés par l'ingestion, la base vectorielle, l'agent et l'interface."""
from __future__ import annotations

from typing import Any, Literal

from pydantic import BaseModel, Field

ElementKind = Literal["tableau", "graphique", "schema", "image"]
Mode = Literal["multimodal", "texte"]


class PageElement(BaseModel):
    """Un élément visuel repéré par le modèle de vision sur une page."""

    kind: ElementKind
    title: str = ""
    content: str = ""  # tableau en Markdown, valeurs d'un graphique, étapes d'un arbre


class Reference(BaseModel):
    """D'où vient un document : repris du corpus, lu sur la première page ou saisi par l'utilisateur."""

    title: str = ""
    publisher: str = ""
    date: str = ""
    url: str = ""


class PageReading(BaseModel):
    """Ce que le modèle de vision a lu sur l'image d'une page."""

    summary: str = ""
    text: str = ""  # transcription, remplie seulement si la page n'a pas de couche texte
    elements: list[PageElement] = Field(default_factory=list)
    model: str = ""
    reference: Reference | None = None  # demandée sur la première page d'un document ajouté


class PageRecord(BaseModel):
    doc_id: str
    doc_name: str
    page: int  # commence à 1
    image_path: str
    text: str = ""  # couche texte du PDF
    reading: PageReading | None = None  # None = pas encore lue par le modèle de vision


class DocumentInfo(BaseModel):
    id: str
    name: str
    status: Literal["en_cours", "pret", "incomplet", "erreur"] = "en_cours"
    pages: int = 0
    pages_done: int = 0    # pages indexées
    pages_read: int = 0    # pages lues par le modèle de vision
    tables: int = 0
    figures: int = 0       # graphiques, schémas et images
    message: str = ""

    language: str = ""     # "français", "anglais", vide si elle n'est pas reconnue

    # Références : corpus fourni, première page lue par le modèle de vision, ou saisie de l'utilisateur
    title: str = ""
    year: str = ""
    publisher: str = ""
    date: str = ""         # en toutes lettres
    url: str = ""
    note: str = ""         # avertissement des documents anciens
    reference_from: Literal["", "corpus", "lecture", "saisie"] = ""
    skip_pages: list[int] = Field(default_factory=list)  # sans contenu médical : affichées, jamais indexées

    @property
    def label(self) -> str:
        """Titre lisible, avec l'année pour distinguer deux documents qui se contredisent."""
        if self.title:
            return f"{self.title} ({self.year})" if self.year else self.title
        return self.name[:-4] if self.name.lower().endswith(".pdf") else self.name

    @property
    def origin(self) -> str:
        """« Haute Autorité de santé (HAS), validé le 30 mai 2024 »"""
        if self.reference_from == "corpus":
            return f"{self.publisher}, validé le {self.date}"
        return ", ".join(filter(None, (self.publisher, self.date)))

    @property
    def useful_pages(self) -> int:
        return self.pages - sum(1 for p in self.skip_pages if p <= self.pages)


class PageHit(BaseModel):
    """Une page trouvée par la recherche multimodale."""

    doc_id: str
    doc_name: str
    page: int
    image_path: str
    score: float = 0.0
    kinds: list[ElementKind] = Field(default_factory=list)
    summary: str = ""
    text: str = ""
    visual_text: str = ""  # contenu des éléments visuels, en Markdown
    found_by: list[str] = Field(default_factory=list)  # "image", "texte", "mots-clés"

    @property
    def key(self) -> str:
        return f"{self.doc_id}:{self.page}"


class TextHit(BaseModel):
    """Un passage trouvé par le RAG texte seul (approche de comparaison)."""

    doc_id: str
    doc_name: str
    page: int
    image_path: str = ""
    score: float = 0.0
    text: str


class Source(BaseModel):
    n: int  # numéro utilisé dans la réponse : [S1], [S2]...
    doc_id: str
    doc_name: str
    page: int
    image_path: str
    summary: str = ""
    kinds: list[ElementKind] = Field(default_factory=list)


class Message(BaseModel):
    role: Literal["user", "assistant"]
    content: str


class AgentEvent(BaseModel):
    """Événement émis pendant le travail de l'agent.

    type    data
    plan    {"queries": [...], "scope": "document" | "cas_patient" | "hors_sujet" | "outil"}
    search  {"round": 1, "query": "...", "pages": 4}
    review  {"kept": 3, "enough": bool, "missing": "..."}
    sources {"sources": [Source...]}         avant le premier token
    token   {"text": "..."}
    verify  {"ok": bool | None, "problem": "...", "checker": modèle}, None = pas vérifiée
    revise  {}                               le texte affiché doit être effacé, une version corrigée suit
    error   {"message": "..."}
    done    {"seconds": 12.3, "calls": 4}
    """

    type: Literal["plan", "search", "review", "sources", "token", "verify", "revise", "error", "done"]
    data: dict[str, Any] = Field(default_factory=dict)
