"""Agentic RAG loop: plan -> search -> reflect (repeat) -> answer with citations.

It does not rely on native "tool calling", which many free models don't support:
each decision is a small JSON request. Every step is emitted as an event so the
web UI can show what the agent is doing.
"""
from __future__ import annotations

import logging
from typing import Iterator

from .config import Settings
from .llm import LLMClient, LLMError
from .schemas import ChatRequest, Chunk, Citation
from .store import Index

log = logging.getLogger(__name__)
MAX_CONTEXT_CHUNKS = 12

PLAN_PROMPT = """You are the planner of a document assistant. The user has uploaded documents
that you can search. Given the conversation and the new question, decide what to search for.

Return ONLY a JSON object:
{{"needs_search": true|false, "reasoning": "<one sentence>", "queries": ["<search query>", ...]}}

Rules:
- needs_search is false only for greetings or questions not about the documents.
- Break complex or comparative questions into 1 to 4 focused search queries.
- Queries must be self-contained (resolve pronouns using the conversation).
- Write queries in the language the documents are likely written in.

Conversation so far:
{history}

New question: {question}"""

REFLECT_PROMPT = """You are checking whether the retrieved passages are enough to answer the question.

Question: {question}

Passages:
{context}

Return ONLY a JSON object:
{{"sufficient": true|false, "missing": "<what is missing, or empty>", "new_queries": ["<query>", ...]}}
Give at most 3 new_queries, and only if something important is missing."""

ANSWER_SYSTEM = """You are an assistant that answers questions about the user's documents.
Use ONLY the numbered passages below. Cite every fact with its passage number in square
brackets, like [1] or [2][5]. Passages marked (figure) or (scan) were produced by a vision
model from images of the page. If the passages do not contain the answer, say so plainly.
Use Markdown (lists, tables) when it helps. Answer in the language of the question.

Passages:
{context}"""

DIRECT_SYSTEM = "You are a helpful document assistant. Answer briefly. Answer in the language of the question."


def _history_text(req: ChatRequest, limit: int = 6) -> str:
    turns = req.history[-limit:]
    return "\n".join(f"{m.role}: {m.content[:500]}" for m in turns) or "(none)"


def _context(chunks: list[Chunk]) -> str:
    parts = []
    for i, c in enumerate(chunks, 1):
        tag = {"text": "", "image": " (figure)", "scan": " (scan)"}[c.modality]
        parts.append(f"[{i}] {c.doc_name}, page {c.page}{tag}:\n{c.text}")
    return "\n\n".join(parts)


class Agent:
    def __init__(self, settings: Settings, llm: LLMClient, index: Index):
        self.s, self.llm, self.index = settings, llm, index

    def _search(self, query: str, doc_ids: list[str] | None) -> list[Chunk]:
        qv = None
        if self.llm.has_embeddings and self.index.vectors is not None:
            try:
                qv = self.llm.embed([query])[0]
            except LLMError as e:
                log.warning("query embedding failed, BM25 only: %s", e)
        return self.index.search(query, self.s.top_k, qv, doc_ids)

    def run(self, req: ChatRequest) -> Iterator[dict]:
        question = req.question.strip()

        # 1. Plan
        try:
            plan = self.llm.chat_json([{"role": "user", "content": PLAN_PROMPT.format(
                history=_history_text(req), question=question)}])
            queries = [q for q in plan.get("queries", []) if isinstance(q, str) and q.strip()][:4]
            needs_search = bool(plan.get("needs_search", True))
            reasoning = str(plan.get("reasoning", ""))
        except (LLMError, ValueError) as e:
            log.warning("planning failed, using the question as query: %s", e)
            queries, needs_search, reasoning = [question], True, "Planner unavailable, searching the question directly."
        if needs_search and not queries:
            queries = [question]
        yield {"type": "plan", "reasoning": reasoning, "queries": queries if needs_search else []}

        if not needs_search:
            msgs = [{"role": "system", "content": DIRECT_SYSTEM}]
            msgs += [m.model_dump() for m in req.history[-6:]] + [{"role": "user", "content": question}]
            yield {"type": "citations", "citations": []}
            yield from self._stream(msgs)
            return

        # 2. Search / reflect loop
        found: dict[str, Chunk] = {}
        seen_queries: set[str] = set()
        for step in range(1, self.s.max_agent_steps + 1):
            new_queries = [q for q in queries if q.lower() not in seen_queries]
            if not new_queries:
                break
            for q in new_queries:
                seen_queries.add(q.lower())
                hits = self._search(q, req.doc_ids)
                added = 0
                for h in hits:
                    if h.id not in found and len(found) < MAX_CONTEXT_CHUNKS:
                        found[h.id] = h
                        added += 1
                yield {"type": "search", "step": step, "query": q, "hits": len(hits), "new": added}

            if step == self.s.max_agent_steps or len(found) >= MAX_CONTEXT_CHUNKS:
                break
            try:
                r = self.llm.chat_json([{"role": "user", "content": REFLECT_PROMPT.format(
                    question=question, context=_context(list(found.values())) or "(nothing found)")}])
            except (LLMError, ValueError) as e:
                log.warning("reflection failed: %s", e)
                break
            sufficient = bool(r.get("sufficient", True))
            queries = [q for q in r.get("new_queries", []) if isinstance(q, str) and q.strip()][:3]
            yield {"type": "reflect", "step": step, "sufficient": sufficient,
                   "missing": str(r.get("missing", "")), "new_queries": [] if sufficient else queries}
            if sufficient or not queries:
                break

        # 3. Answer
        chunks = list(found.values())
        citations = [Citation(n=i, chunk_id=c.id, doc_id=c.doc_id, doc_name=c.doc_name, page=c.page, modality=c.modality,
                              snippet=c.text[:300]) for i, c in enumerate(chunks, 1)]
        yield {"type": "citations", "citations": [c.model_dump() for c in citations]}
        msgs = [{"role": "system", "content": ANSWER_SYSTEM.format(context=_context(chunks) or "(no passages found)")}]
        msgs += [m.model_dump() for m in req.history[-6:]] + [{"role": "user", "content": question}]
        yield from self._stream(msgs)

    def _stream(self, msgs: list[dict]) -> Iterator[dict]:
        try:
            for token in self.llm.chat_stream(msgs):
                yield {"type": "token", "text": token}
        except LLMError as e:
            yield {"type": "error", "message": str(e)}
        yield {"type": "done"}
