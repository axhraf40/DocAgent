# 0003 – First working version (v0.1): backend, agent and web interface

- **Date:** 2026-11-24
- **Type:** feature
- **Status:** done

## Why
Bring the project to life with an end-to-end prototype we can improve step by step.

## What changed
- **Decisions confirmed by the student:** Python backend, real web frontend, everything through APIs
  (no local models), document domain left open for now.
- `backend/` (Python, FastAPI)
  - `app/llm.py`: OpenRouter client (OpenAI-compatible): chat, streaming, vision, embeddings, retry with backoff.
  - `app/ingestion/parser.py`: PDF parsing with PyMuPDF (text + tables as Markdown). Scanned pages
    and pages with large figures are rendered to PNG and described/transcribed by the vision model.
    Also accepts images and .txt/.md.
  - `app/ingestion/chunker.py`: paragraph-aware chunks (1200 chars, 200 overlap) keeping page and modality.
  - `app/store.py`: hybrid search, BM25 + optional embeddings, merged with Reciprocal Rank Fusion; saved to `data/index/`.
  - `app/agent.py`: agent loop **plan → search → reflect → answer**, using JSON prompts instead of native
    tool calling (many free models don't support it). Streams every step to the UI.
  - `app/main.py`: API: upload / list / delete / open documents, `/api/chat` (Server-Sent Events), `/api/health`.
  - `tests/`: 9 tests with a fake LLM (parsing, chunking, search, full upload + chat flow).
- `frontend/` (React 18 + Vite + TypeScript): drag-and-drop upload, document list with status and
  filtering, chat with streamed answer, collapsible agent reasoning, clickable citations opening the PDF at the page.
- `README.md`, `.gitignore`.

## Decisions & alternatives
- **FastAPI** over Flask/Django: async, streaming, automatic docs at `/docs`.
- **PyMuPDF** over Docling/Unstructured: Docling runs layout AI models locally, which we excluded.
  Vision understanding goes through the API instead.
- **Own agent loop** instead of LangGraph for v0.1: fewer dependencies and easy to explain in the report.
  LangGraph remains an option when the graph grows (extraction agent, verifier agent...).
- **BM25 by default, embeddings optional**: works with no embedding API; embeddings improve
  semantic search when a provider is configured.
- **In-memory index saved to disk**: enough for a prototype; Qdrant/Chroma later if needed.

## How to test / verify
- `cd backend && python -m pytest -q` → 9 passed.
- Run backend + frontend (see README), upload a PDF and ask a question.
- Verified here with a fake LLM: upload → indexing → agent steps → answer with citations shown in the browser.
  Not yet tested against real OpenRouter models (needs the student's API key).

## Next steps
- Test with a real OpenRouter key and pick working free models.
- Structured **extraction** mode (JSON schema → fields with source page).
- **Synthesis** mode (summarize / compare whole documents, map-reduce).
- Evaluation set and metrics (faithfulness, answer relevance, extraction F1).
