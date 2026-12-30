# 0002 – LLM provider and programming language

- **Date:** 2026-11-24
- **Type:** decision
- **Status:** done (Python confirmed on 2026-11-24, see 0003)

## Why
We need to know where the models run and which language we build in before
choosing any library.

## What changed
No code yet. Decisions recorded:

1. **LLMs: free models through OpenRouter (cloud), no local models.** (decided by the student)
   - OpenRouter exposes an OpenAI-compatible API, so any OpenAI SDK / framework works by changing the base URL.
   - Free models have rate limits and the list of free models changes over time, so the
     model name must stay a config value, never hard-coded.
   - Multimodal needs at least one free **vision** model (to read figures, charts, scanned pages).
2. **Language (proposed): Python** for the whole AI backend.
   - Best ecosystem for RAG and agents: LangChain / LangGraph, LlamaIndex.
   - Best document parsing libraries: Docling, PyMuPDF, Unstructured, pdfplumber, OCR tools.
   - Vector databases all have Python clients (Chroma, Qdrant, FAISS).
   - Chat UI can be done in Python too (Streamlit, Gradio, Chainlit), or a JS frontend later.

## Decisions & alternatives
- Local models (Ollama): rejected by the student, no local inference.
- TypeScript / Node (Vercel AI SDK, LangChain.js): very good for chatbot UIs and streaming,
  but much weaker for PDF/table/OCR parsing. Possible later for the frontend only.
- Java (Spring AI, LangChain4j): workable but fewer examples and tools for multimodal RAG.

## Open questions
- Document types: not decided, candidates listed in the thread
  (scientific papers, annual/financial reports, invoices & forms, contracts).
- Embeddings: via an API, or a small embedding model run on CPU?
- UI: pure Python (Streamlit/Chainlit) or Python API + React frontend?

## Next steps
- Confirm Python, pick the document domain, then choose framework, parser and vector DB (entry 0003).
