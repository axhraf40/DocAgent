"""Accès aux modèles par des API compatibles OpenAI : OpenRouter et, si une clé est fournie, NVIDIA et Google Gemini."""
from __future__ import annotations

import base64
import json
import logging
import re
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from concurrent.futures import TimeoutError as TooLong
from contextlib import contextmanager
from contextvars import ContextVar, copy_context
from importlib import import_module
from importlib.util import find_spec
from pathlib import Path
from typing import Any, Iterator

from openai import APIConnectionError, APIError, APIStatusError, APITimeoutError, OpenAI, Timeout

from .config import Settings

log = logging.getLogger(__name__)

# Préfixes d'un modèle dans VISION_MODELS. Sans préfixe, il est servi par OpenRouter.
NVIDIA, GEMINI = "nvidia:", "gemini:"
KEYS = "OPENROUTER_API_KEY, NVIDIA_API_KEY ou GEMINI_API_KEY"
# La bibliothèque openai utilise httpx ou httpx2 selon sa version : on attrape les erreurs des deux.
HTTP_ERRORS = tuple(import_module(name).HTTPError for name in ("httpx", "httpx2") if find_spec(name))
# Silence au-delà duquel Gemini, d'ordinaire rapide, est remplacé par le modèle suivant.
GEMINI_SECONDS = 60
CHECK_SECONDS = 60  # attente maximale d'un second avis sur une réponse
THOUGHTS = re.compile(r"<think>.*?</think>", re.S)

# Modèle choisi pour la question en cours et modèles qui y ont répondu. LangGraph exécute les étapes dans d'autres
# fils : un ContextVar les suit, un threading.local non. L'indexation a son propre fil, elle ne voit rien.
_question: ContextVar[tuple[str, list[str] | None]] = ContextVar("question", default=("", None))


class LLMError(RuntimeError):
    """Erreur lisible par l'utilisateur."""


class FormatError(LLMError):
    """Le modèle a répondu, mais pas dans le format demandé."""


def image_part(path: str | Path) -> dict[str, Any]:
    data = Path(path).read_bytes()
    mime = "image/png" if data[:4] == b"\x89PNG" else "image/jpeg"
    return {"type": "image_url", "image_url": {"url": f"data:{mime};base64,{base64.b64encode(data).decode()}"}}


def text_part(text: str) -> dict[str, Any]:
    return {"type": "text", "text": text}


def service(model: str) -> str:
    """Préfixe du service qui sert ce modèle, vide pour OpenRouter."""
    return next((p for p in (NVIDIA, GEMINI) if model.startswith(p)), "")


def same_model(a: str, b: str) -> bool:
    """Vrai pour un même modèle servi par deux services : OpenRouter et NVIDIA proposent parfois le même."""
    a, b = (m.removeprefix(service(m)).split("/")[-1].split(":")[0] for m in (a, b))
    short, long = sorted((a, b), key=len)
    if not short or not (long + "-").startswith(short + "-"):
        return False
    # « super-vl-120b » précise « super-vl », mais « flash-lite » n'est pas « flash ».
    return long[len(short) + 1:].split("-")[0] not in {"lite", "mini", "nano", "pro"}


class LLMClient:
    def __init__(self, settings: Settings, retry_delay: float = 3.0):
        self.s = settings
        self.retry_delay = retry_delay
        self.check_seconds = CHECK_SECONDS
        self.calls = 0
        self.failures: dict[str, float] = {}  # modèle -> heure (time.monotonic) de son dernier échec
        self.resting: dict[str, float] = {}  # modèle -> heure jusqu'à laquelle on ne le rappelle pas (limite atteinte)
        self._used = threading.local()  # l'indexation et les questions appellent en même temps
        key = settings.openrouter_api_key or "cle-absente"
        self.client = OpenAI(api_key=key, base_url=settings.openrouter_base_url, max_retries=0, timeout=240)
        # Certains modèles réfléchissent avant de répondre et y consomment toute la longueur permise.
        self.options = ({"reasoning": {"effort": "low", "exclude": True}}
                        if "openrouter.ai" in settings.openrouter_base_url else {})
        self.nvidia_client = OpenAI(api_key=settings.nvidia_key or "cle-absente", base_url=settings.nvidia_base_url,
                                    max_retries=0, timeout=240)
        self.gemini_client = OpenAI(api_key=settings.gemini_key or "cle-absente", base_url=settings.gemini_base_url,
                                    max_retries=0, timeout=Timeout(GEMINI_SECONDS, connect=10))
        self.embed_client = OpenAI(
            api_key=settings.embedding_api_key or key,
            base_url=settings.embedding_base_url or settings.openrouter_base_url,
            max_retries=0,
            timeout=60,
        )

    @property
    def ready(self) -> bool:
        return bool(self.models)

    @property
    def models(self) -> list[str]:
        """Modèles de VISION_MODELS dont le service a une clé."""
        keys = {NVIDIA: self.s.nvidia_key, GEMINI: self.s.gemini_key, "": self.s.openrouter_api_key}
        return [m for m in self.s.vision_model_list if keys[service(m)]]

    @contextmanager
    def prefer(self, model: str) -> Iterator[list[str]]:
        """Essaie ce modèle en premier dans ce bloc, les autres restent en secours. Rend la liste, remplie au fur
        et à mesure, des modèles qui ont répondu. Un modèle vide ou absent de `models` laisse l'ordre habituel."""
        used: list[str] = []
        token = _question.set((model, used))
        try:
            yield used
        finally:
            _question.reset(token)

    @property
    def used(self) -> list[str]:
        """Modèles qui ont répondu depuis le début du bloc prefer() en cours."""
        return list(_question.get()[1] or [])

    def _create(self, model: str, **request):
        if model.startswith(NVIDIA):
            return self.nvidia_client.chat.completions.create(model=model.removeprefix(NVIDIA), **request)
        if model.startswith(GEMINI):
            return self.gemini_client.chat.completions.create(model=model.removeprefix(GEMINI), reasoning_effort="low",
                                                              **request)
        return self.client.chat.completions.create(model=model, extra_body=self.options, **request)

    @property
    def has_embeddings(self) -> bool:
        return bool(self.s.embedding_model and (self.s.embedding_api_key or self.s.openrouter_api_key))

    @property
    def last_model(self) -> str:
        """Modèle qui a répondu au dernier appel du fil d'exécution courant."""
        return getattr(self._used, "model", "")

    # ---------- appels ----------
    def _try(self, fn, attempts: int):
        """Réessaie quand le service est saturé ou injoignable (limites des modèles gratuits)."""
        for i in range(attempts):
            try:
                self.calls += 1
                return fn()
            except APIError as e:
                status = getattr(e, "status_code", None)
                # Après un délai dépassé, le même modèle ferait encore attendre : on passe au suivant.
                temporary = (isinstance(e, APIConnectionError) and not isinstance(e, APITimeoutError)) or status == 429 or (
                    isinstance(e, APIStatusError) and status is not None and status >= 500)
                if not temporary or i == attempts - 1 or _daily(e):  # la limite du jour ne se lève pas en quelques secondes
                    raise
                time.sleep(self.retry_delay * 2**i)

    def awake(self, models: list[str]) -> list[str]:
        """Ces modèles, sans ceux dont la limite est atteinte."""
        return [m for m in models if self.resting.get(m, 0) <= time.monotonic()]

    def _rest(self, model: str, e: Exception) -> None:
        if getattr(e, "status_code", None) != 429:
            return
        daily, from_openrouter = _daily(e), not service(model)
        # OpenRouter compte ses modèles gratuits ensemble, Google compte chaque modèle à part.
        same = [m for m in self.models if m.endswith(":free") and not service(m)] if daily and from_openrouter else []
        for m in {model, *same}:
            self.resting[m] = time.monotonic() + (3600 if daily else 60)

    def _with_fallback(self, call, attempts: int = 3, only: str = ""):
        """Essaie le modèle choisi, puis chaque modèle de VISION_MODELS dans l'ordre, ou seulement `only`."""
        if not self.ready:
            raise LLMError(f"Aucune clé API. Renseignez {KEYS} dans le fichier .env.")
        error: Exception | None = None
        refused: set[str] = set()  # services dont la clé est refusée : leurs autres modèles échoueraient aussi
        chosen, used = _question.get()
        for model in sorted([only] if only else self.awake(self.models) or self.models, key=lambda m: m != chosen):  # tri stable : seul le modèle choisi avance
            if service(model) in refused:
                continue
            try:
                result = self._try(lambda: call(model), attempts)
                self._used.model = model
                self.failures.pop(model, None)
                self.resting.pop(model, None)
                if used is not None and model not in used:
                    used.append(model)
                return result
            except (APIError, *HTTP_ERRORS, _EmptyReply) as e:
                log.warning("modèle %s indisponible : %s", model, e)
                error = e
                self.failures[model] = time.monotonic()
                self._rest(model, e)
                if getattr(e, "status_code", None) in (401, 403):
                    refused.add(service(model))
        if isinstance(error, _EmptyReply):
            raise FormatError("Le modèle a renvoyé une réponse vide. Réessayez.") from error
        raise LLMError(_explain(error)) from error

    def chat(self, messages: list[dict[str, Any]], temperature: float = 0.1, max_tokens: int = 8000,
             attempts: int = 3, only: str = "") -> str:
        def call(model: str) -> str:
            r = self._create(model, messages=messages, temperature=temperature, max_tokens=max_tokens)
            text = THOUGHTS.sub("", r.choices[0].message.content or "").strip() if r.choices else ""
            if not text:
                raise _EmptyReply(f"réponse vide de {model}")
            return text

        return self._with_fallback(call, attempts, only)

    def chat_json(self, messages: list[dict[str, Any]], max_tokens: int = 8000) -> dict[str, Any]:
        return parse_json(self.chat(messages, temperature=0, max_tokens=max_tokens))

    def second_opinion(self, messages: list[dict[str, Any]], writer: str) -> tuple[dict[str, Any], str]:
        """Réponse JSON d'un autre modèle que `writer`, et son nom. Un seul essai par modèle, et une attente limitée."""
        end = time.monotonic() + self.check_seconds
        # D'abord les modèles qui n'ont pas échoué récemment. Un modèle lent ne prend pas tout le temps des autres.
        for model in sorted((m for m in self.awake(self.models) if not same_model(m, writer)), key=lambda m: m in self.failures):
            seconds = min(self.check_seconds / 2, end - time.monotonic())
            if seconds <= 0:
                break
            try:
                with self.prefer(""):  # ce modèle ne compte pas parmi les auteurs de la réponse
                    text = _in_time(seconds, lambda: self.chat(messages, temperature=0, attempts=1, only=model))
                return parse_json(text), model
            except LLMError as e:
                log.warning("pas de second avis de %s : %s", model, e)
                self.failures.setdefault(model, time.monotonic())
        raise LLMError("Aucun autre modèle n'a pu vérifier la réponse.")

    def stream(self, messages: list[dict[str, Any]], temperature: float = 0.1) -> Iterator[str]:
        def call(model: str):
            events = iter(self._create(model, messages=messages, temperature=temperature, stream=True))
            # On attend le premier mot avant de valider le modèle : une panne arrive souvent là.
            for event in events:
                piece = _delta(event)
                if piece:
                    return piece, events
            raise _EmptyReply(f"réponse vide de {model}")

        first, events = self._with_fallback(call)
        yield first
        reason = None
        try:
            for event in events:
                piece = _delta(event)
                reason = (event.choices[0].finish_reason if event.choices else None) or reason
                if piece:
                    yield piece
        except (APIError, *HTTP_ERRORS) as e:
            raise LLMError("La réponse a été interrompue par le service. Relancez la question.") from e
        if reason not in (None, "stop"):  # longueur atteinte, ou texte arrêté par le service
            log.warning("réponse coupée par le service : %s", reason)
            yield CUT

    # ---------- embeddings multimodaux ----------
    def embed_query(self, text: str) -> list[float]:
        return self._embed([{"content": [text_part(f"task: search result | query: {text}")]}])[0]

    def embed_texts(self, texts: list[str]) -> list[list[float]]:
        out: list[list[float]] = []
        for i in range(0, len(texts), 32):
            out += self._embed([{"content": [text_part(f"title: none | text: {t}")]} for t in texts[i:i + 32]])
        return out

    def embed_image(self, path: str | Path) -> list[float]:
        return self._embed([{"content": [image_part(path)]}])[0]

    def _embed(self, inputs: list[dict[str, Any]]) -> list[list[float]]:
        if not self.has_embeddings:
            raise LLMError("Aucun modèle d'embeddings configuré.")
        try:
            r = self._try(lambda: self.embed_client.embeddings.create(
                model=self.s.embedding_model, input=inputs, dimensions=self.s.embedding_dim,
                encoding_format="float"), 3)
        except (APIError, ValueError) as e:  # ValueError : réponse sans aucun vecteur
            raise LLMError(_explain(e)) from e
        vectors = [d.embedding for d in sorted(r.data, key=lambda d: d.index)]
        if len(vectors) != len(inputs):
            raise LLMError("Le modèle d'embeddings a renvoyé un nombre de vecteurs inattendu.")
        return vectors


def reader(settings: Settings, llm: LLMClient) -> LLMClient:
    """Client qui lit les pages des documents : celui des réponses, ou un autre si READING_MODELS est rempli."""
    models, file = settings.reading_models.strip(), settings.reading_gemini_api_key_file.strip()
    if not models and not file:
        return llm
    # Avec son propre fichier de clé, la lecture n'utilise jamais la clé des réponses.
    key = {"gemini_api_key": "", "gemini_api_key_file": file} if file else {}
    own = settings.model_copy(update={"vision_models": models or settings.vision_models, **key})
    own.__dict__.pop("gemini_key", None)  # la clé des réponses, gardée en mémoire par la copie
    return LLMClient(own)


def _in_time(seconds: float, call) -> str:
    """Attend un appel au plus `seconds` secondes. Le délai du client HTTP ne suffit pas : un service occupé peut
    garder la connexion ouverte en envoyant des espaces."""
    pool = ThreadPoolExecutor(1)
    try:
        return pool.submit(copy_context().run, call).result(timeout=seconds)
    except TooLong as e:
        raise LLMError("délai dépassé") from e
    finally:
        pool.shutdown(wait=False)


CUT = "\n\n**Réponse coupée.** Le service s'est arrêté avant la fin. Posez une question plus précise pour avoir la suite."


class _EmptyReply(RuntimeError):
    pass


def _delta(event) -> str:
    return (event.choices[0].delta.content or "") if event.choices and event.choices[0].delta else ""


def _daily(e: Exception) -> bool:
    """Vrai si le service dit que la limite du jour est atteinte."""
    return getattr(e, "status_code", None) == 429 and bool(re.search(r"per[-\s]?day", str(e), re.I))


def _explain(e: Exception | None) -> str:
    status = getattr(e, "status_code", None)
    if status in (401, 403):
        return f"La clé API est refusée. Vérifiez {KEYS} dans le fichier .env."
    if status == 429:
        return "La limite d'utilisation du modèle est atteinte. Réessayez dans quelques minutes."
    if status == 402:
        return "Le compte OpenRouter n'a plus de crédit pour ce modèle."
    if status == 404:
        return "Ce modèle n'est plus proposé par le service. Changez son nom dans le fichier .env."
    if isinstance(e, (APIConnectionError, *HTTP_ERRORS)):
        return "Le service des modèles est injoignable. Vérifiez la connexion internet."
    return f"Le service des modèles a renvoyé une erreur ({status or e})."


def parse_json(raw: str) -> dict[str, Any]:
    """Lit le premier objet JSON d'une réponse, même entourée de texte ou de ```."""
    start = raw.find("{")
    while start != -1:
        try:
            value, _ = json.JSONDecoder(strict=False).raw_decode(raw[start:])
            if isinstance(value, dict):
                return value
        except json.JSONDecodeError:
            pass
        start = raw.find("{", start + 1)
    raise FormatError("Le modèle n'a pas répondu dans le format attendu.")
