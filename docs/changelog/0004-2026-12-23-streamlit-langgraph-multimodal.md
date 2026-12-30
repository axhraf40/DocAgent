# 0004 – Rebuild in Streamlit + LangGraph, truly multimodal RAG on the HAS corpus

- **Date:** 2026-12-23
- **Type:** feature
- **Status:** done (tested with fake models; real models only partly, see below)

## Why
The student chose health (type 2 diabetes and cardiovascular risk, French HAS guidelines) for doctors and
medical students, and asked to follow the tools of the report plan instead of React: Streamlit, LangGraph,
a vector database and Docker, all models through an API. The RAG must be multimodal, not classic.

## What changed
- New Python package `docagent/` and `streamlit_app.py` (views Questions, Documents, Comparaison).
- Ingestion: every page becomes an image and the vision model reads **every** page (v0.1 only read scans
  and large figures). Tables, charts and decision trees are stored as structured elements.
- Vector database: Qdrant (embedded, or a server with Docker). Page-image vectors, dense passages and BM25,
  fused with RRF.
- Agent: LangGraph graph planifier → rechercher → examiner (loop) → rédiger → vérifier → corriger.
  The page images go to the vision model when reviewing, answering and checking.
- Text-only RAG mode as the baseline for Chapter 3.
- `corpus/`: 16 HAS PDFs (372 pages), manifest and 56 test questions from the corpus thread. Pages without
  medical content (43) are not sent to the vision model. Every page shown carries publisher, title,
  date and link, as the HAS terms require; the 2016 hypertension documents show a note on their age.
- Interface designed with the unslop skill: graphite neutrals, one green accent, IBM Plex, the source page as
  the main visual, citations shown as clickable "p. 14" references.
- `Dockerfile`, `docker-compose.yml`, `.env.example`, 80 tests.
- `backend/` and `frontend/` (v0.1) are kept as they were, unused.

## Decisions & alternatives
- **ColPali rejected**: needs a GPU to index. Replaced by a vision model reading each page through the API,
  plus an optional multimodal embedding of the page image (Gemini Embedding 2 or Nemotron Embed).
- **Qdrant over ChromaDB**: native sparse vectors (BM25) next to dense vectors, and the same code works
  embedded or as a Docker service.
- **Several free vision models in order**: free models are often saturated.

## How to test / verify
- `python -m pytest -q` → 80 passed (fake models, no network).
- `streamlit run streamlit_app.py`, add the HAS documents, ask a question.
- Measured on the real corpus: 372 pages rendered in 34 s; keyword-only search finds an expected page in the
  top 6 for 12 of the 18 questions where extracted text is not enough (the floor to beat).
- With the student's key on 2026-12-23: the text-only mode answered with a real model. The free vision models
  were all rate-limited or unavailable that evening, so no page was read by a real vision model yet.
  Gemini Embedding 2 needs credit; the free Nemotron embeddings were down.

## Next steps
- Index the corpus with a real vision model, then run the 56 questions in both modes (Ragas metrics).
- Decide on OpenRouter credit (daily limit of 50 free requests without it).
