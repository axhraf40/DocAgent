# 0009 – Interface React de NexusRAG et serveur en Rust

- **Date:** 2026-12-28
- **Type:** feature
- **Status:** in progress

## Why
L'utilisateur a choisi l'interface de NexusRAG (https://github.com/LeDat98/NexusRAG, licence MIT) pour le site.

## What changed
- `site/` : interface React reprise de NexusRAG, en français, adaptée aux documents de santé. Crédit dans `site/THIRD_PARTY.md`.
- `server/` : serveur du site en Rust (comptes, espaces, conversations, documents, compétences, outils MCP, catalogue, notifications).
- `docagent/worker.py` : l'agent LangGraph, la lecture des pages et Qdrant restent en Python, derrière une adresse locale protégée par une clé.
- L'ancien site Streamlit reste dans le dépôt.

## Decisions & alternatives
Même base `data/docagent.db` : les comptes, l'historique et les documents sont gardés, des tables sont ajoutées. Un seul programme à la fois peut ouvrir le dossier `data` (Qdrant embarqué).
Retirés de l'interface d'origine : budgets en dollars, recherche web, exécution de code, graphe de connaissances, ancienne interface.

## How to test / verify
`cd site && pnpm install --frozen-lockfile && pnpm test && pnpm build`, puis `cd server && cargo test && cargo run`. Python : `pytest`.

## Next steps
Essai sur le PC, connexion Google réelle, réponses avec de vrais modèles.
