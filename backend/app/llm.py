"""Thin wrapper around OpenRouter (OpenAI-compatible API).

Free models are rate-limited, so every call retries with exponential backoff.
"""
from __future__ import annotations

import base64
import json
import logging
import re
import time
from typing import Any, Iterator

from openai import APIConnectionError, APIError, APIStatusError, OpenAI, RateLimitError

from .config import Settings

log = logging.getLogger(__name__)


class LLMError(RuntimeError):
    pass


class LLMClient:
    def __init__(self, settings: Settings):
        self.s = settings
        self.client = OpenAI(
            api_key=settings.openrouter_api_key or "missing-key",
            base_url=settings.openrouter_base_url,
            default_headers={"X-Title": "PFA Agentic Multimodal RAG"},
            max_retries=0,
        )
        self.embed_client = None
        if settings.embedding_model:
            self.embed_client = OpenAI(
                api_key=settings.embedding_api_key or settings.openrouter_api_key or "missing-key",
                base_url=settings.embedding_base_url,
                max_retries=0,
            )

    # ---------- helpers ----------
    def _retry(self, fn, attempts: int = 4):
        delay = 2.0
        for i in range(attempts):
            try:
                return fn()
            except APIError as e:
                status = getattr(e, "status_code", None)
                retryable = isinstance(e, (RateLimitError, APIConnectionError)) or (
                    isinstance(e, APIStatusError) and status is not None and status >= 500
                )
                if not retryable or i == attempts - 1:
                    raise LLMError(f"LLM call failed ({status}): {e}") from e
                log.warning("LLM call failed (%s), retrying in %.0fs", status, delay)
                time.sleep(delay)
                delay *= 2

    # ---------- chat ----------
    def chat(self, messages: list[dict[str, Any]], model: str | None = None, temperature: float = 0.2) -> str:
        def call():
            r = self.client.chat.completions.create(
                model=model or self.s.chat_model, messages=messages, temperature=temperature
            )
            return r.choices[0].message.content or ""

        return self._retry(call)

    def chat_stream(self, messages: list[dict[str, Any]], temperature: float = 0.2) -> Iterator[str]:
        stream = self._retry(
            lambda: self.client.chat.completions.create(
                model=self.s.chat_model, messages=messages, temperature=temperature, stream=True
            )
        )
        try:
            for event in stream:
                if event.choices and event.choices[0].delta and event.choices[0].delta.content:
                    yield event.choices[0].delta.content
        except APIError as e:
            raise LLMError(f"Streaming failed: {e}") from e

    def chat_json(self, messages: list[dict[str, Any]]) -> dict:
        """Ask for JSON and parse it robustly (free models don't all support JSON mode)."""
        raw = self.chat(messages, temperature=0)
        return parse_json(raw)

    # ---------- vision ----------
    def describe_image(self, png_bytes: bytes, prompt: str) -> str:
        b64 = base64.b64encode(png_bytes).decode()
        messages = [
            {
                "role": "user",
                "content": [
                    {"type": "text", "text": prompt},
                    {"type": "image_url", "image_url": {"url": f"data:image/png;base64,{b64}"}},
                ],
            }
        ]
        return self.chat(messages, model=self.s.vision_model, temperature=0)

    # ---------- embeddings ----------
    @property
    def has_embeddings(self) -> bool:
        return self.embed_client is not None

    def embed(self, texts: list[str]) -> list[list[float]]:
        if not self.embed_client:
            raise LLMError("No embedding model configured")
        out: list[list[float]] = []
        for i in range(0, len(texts), 64):
            batch = texts[i : i + 64]
            r = self._retry(lambda: self.embed_client.embeddings.create(model=self.s.embedding_model, input=batch))
            out.extend(d.embedding for d in r.data)
        return out


def parse_json(raw: str) -> dict:
    raw = raw.strip()
    fenced = re.search(r"```(?:json)?\s*(.*?)```", raw, re.S)
    if fenced:
        raw = fenced.group(1)
    start, end = raw.find("{"), raw.rfind("}")
    if start == -1 or end == -1:
        raise LLMError(f"Model did not return JSON: {raw[:200]}")
    return json.loads(raw[start : end + 1])
