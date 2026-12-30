# 0015 – Gemini écrit les réponses

- **Date:** 2026-12-29
- **Type:** feature
- **Status:** done

## Why
L'utilisateur a choisi Gemini comme modèle par défaut pour les réponses.

## What changed
- Réglage `VISION_MODELS` sur le PC (hors dépôt) : Gemini d'abord, les modèles d'OpenRouter en secours.
- `READING_GEMINI_API_KEY_FILE` : une clé Gemini pour lire les documents, une autre (`GEMINI_API_KEY_FILE`) pour les réponses. Aucune ne remplace l'autre.
- « flash » et « flash-lite » comptent comme deux modèles différents : l'un peut contrôler l'autre.
- Un modèle dont la limite est atteinte n'est plus rappelé pendant une minute, ou une heure pour la limite du jour, sauf s'il ne reste que lui.
