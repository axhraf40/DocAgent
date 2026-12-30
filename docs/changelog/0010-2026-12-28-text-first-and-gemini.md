# 0010 – Texte indexé d'abord, et Google Gemini comme troisième service

- **Date:** 2026-12-28
- **Type:** feature
- **Status:** done

## Why
La limite gratuite d'OpenRouter (50 appels par jour) arrêtait la lecture : 7 documents incomplets, et 6 inutilisables parce que leur lecture s'était arrêtée avant la première page.

## What changed
- Le texte de toutes les pages est indexé avant tout appel à un modèle. Un document répond donc aux questions dès son ajout, sauf sur ses pages scannées.
- Le modèle de vision lit ensuite la première page, puis les pages avec tableaux, figures ou scans, puis les autres.
- Au démarrage, un document interrompu avant sa première page est indexé par son texte, sans appel.
- `VISION_MODELS` accepte `gemini:<modèle>`, avec `GEMINI_API_KEY` ou `GEMINI_API_KEY_FILE`.

## Decisions & alternatives
Un modèle local (PaddleOCR-VL, LightOnOCR) a été écarté : il recopie le texte et les tableaux, mais explique mal un arbre décisionnel.
Avec l'offre gratuite, Google peut utiliser ce qu'il reçoit : documents publics seulement.

## How to test / verify
`python -m pytest tests/test_library.py tests/test_llm.py`. Le service de Google n'a pas été essayé avec une vraie clé.
