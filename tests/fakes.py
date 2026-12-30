"""Faux client de modèles : aucune requête réseau, réponses et vecteurs prévisibles."""
from __future__ import annotations

import json
import math
import re
import zlib
from pathlib import Path
from typing import Any, Callable, Iterator

from docagent.config import Settings
from docagent.llm import LLMClient

DEFAULT_REPLY = {"summary": "Page lue", "text": "", "elements": []}


class FakeLLM(LLMClient):
    """
    replies     liste de réponses consommées dans l'ordre par chat() et chat_json(), ou fonction
                qui reçoit les messages. Une réponse est un dict, une chaîne ou une exception.
    answers     même principe pour stream().
    image_texts nom de fichier d'une image -> texte qui décrit son contenu. L'image reçoit alors
                le même vecteur que ce texte, comme avec un vrai modèle multimodal.
    sent        tous les messages envoyés, dans l'ordre.
    """

    def __init__(self, settings: Settings, replies: list | Callable | None = None,
                 answers: list | Callable | None = None, image_texts: dict[str, str] | None = None):
        super().__init__(settings, retry_delay=0)
        self.replies = replies if replies is not None else []
        self.answers = answers if answers is not None else []
        self.image_texts = image_texts or {}
        self.sent: list[list[dict[str, Any]]] = []
        self.is_ready = True
        self.with_embeddings = True
        self.embed_error: Exception | None = None
        self.embed_calls = 0

    @property
    def ready(self) -> bool:
        return self.is_ready

    @property
    def has_embeddings(self) -> bool:
        return self.with_embeddings

    def _reply(self, script, messages, default):
        self.sent.append(messages)
        self.calls += 1
        reply = script(messages) if callable(script) else (script.pop(0) if script else default)
        if isinstance(reply, Exception):
            raise reply
        return reply

    def chat(self, messages, temperature: float = 0.1, max_tokens: int = 3000, attempts: int = 3, only: str = "") -> str:
        reply = self._reply(self.replies, messages, DEFAULT_REPLY)
        return reply if isinstance(reply, str) else json.dumps(reply, ensure_ascii=False)

    def stream(self, messages, temperature: float = 0.1) -> Iterator[str]:
        yield from re.findall(r"\S+\s*", self._reply(self.answers, messages, "Réponse [S1]."))

    def embed_query(self, text: str) -> list[float]:
        return self._vectors([text])[0]

    def embed_texts(self, texts: list[str]) -> list[list[float]]:
        return self._vectors(texts)

    def embed_image(self, path: str | Path) -> list[float]:
        return self._vectors([self.image_texts.get(Path(path).name, "")])[0]

    def _vectors(self, texts: list[str]) -> list[list[float]]:
        self.embed_calls += 1
        if self.embed_error:
            raise self.embed_error
        return [self._vector(t) for t in texts]

    def _vector(self, text: str) -> list[float]:
        v = [0.0] * self.s.embedding_dim
        for word in re.findall(r"\w{3,}", text.lower()):
            v[zlib.crc32(word.encode()) % len(v)] += 1.0
        if not any(v):
            v[0] = 1.0
        norm = math.sqrt(sum(x * x for x in v))
        return [x / norm for x in v]


def images_sent(messages: list[dict[str, Any]]) -> int:
    """Nombre d'images jointes à une requête."""
    return sum(part.get("type") == "image_url"
               for m in messages if isinstance(m["content"], list) for part in m["content"])
