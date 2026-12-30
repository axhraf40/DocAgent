# Topic explained

**Développement d'un assistant RAG agentique et multimodal pour l'extraction et la synthèse de documents complexes**

## 1. RAG (Retrieval-Augmented Generation)
An LLM only knows what it saw during training. RAG gives it *your* documents at question time:

1. **Ingestion**: documents are split into chunks.
2. **Indexing**: each chunk is turned into an embedding (a vector) and stored in a vector database.
3. **Retrieval**: for a question, the most similar chunks are found (vector search, often combined with keyword search like BM25, then a reranker).
4. **Generation**: the LLM answers using only those chunks, and cites them.

Benefit: answers grounded in the source, with citations, fewer hallucinations, no retraining.

## 2. Agentic
Classic RAG is a fixed pipeline: one search, one answer. An **agentic** RAG lets the LLM act as an agent that *decides* what to do:

- break a complex question into sub-questions,
- choose a tool (vector search, table lookup, OCR, calculator, web, SQL...),
- judge whether the retrieved context is enough, and search again if not,
- check its own answer before returning it.

Typical patterns: ReAct (reason + act loop), planner/executor, self-RAG / corrective RAG, multi-agent (e.g. an extractor agent, a summarizer agent, a verifier agent).

## 3. Multimodal
Real documents are not just text. **Multimodal** means the system understands:

- text, **tables**, **images / figures / charts**, scanned pages (OCR), layout (headers, columns, forms), sometimes audio/video.

Two main approaches:
- **Convert everything to text**: OCR + table extraction + image captioning by a vision model, then classic RAG.
- **Native visual retrieval**: embed page images directly (e.g. ColPali-style models) and let a vision-language model (VLM) read the page.

## 4. Complex documents: extraction and synthesis
"Complex" = long PDFs, scanned files, contracts, scientific papers, financial reports, invoices, technical manuals, mixed layouts.

- **Extraction**: pull out structured information (fields, entities, tables, figures) into a schema (e.g. JSON), with the page / source for each value.
- **Synthesis**: summarize one or many documents, compare them, answer cross-document questions, produce a report.

## 5. What the final assistant looks like
User uploads documents → parsing (text, tables, images, OCR) → indexing → user asks a question or requests an extraction/summary → the agent plans, calls retrieval tools, reads text and images → answer / JSON / report **with citations** → evaluation (accuracy, faithfulness, latency).

## 6. What makes it a good PFA
- A clear architecture with justified choices.
- An evaluation on a real document set (metrics such as faithfulness, answer relevance, extraction F1).
- A usable demo (web UI).
