# 0013 – Gemini lit les documents ajoutés

- **Date:** 2026-12-29
- **Type:** feature
- **Status:** done

## Why
L'utilisateur a choisi Gemini pour lire les documents ajoutés au site. Avec les modèles gratuits d'OpenRouter, la lecture d'un long document prend plusieurs jours.

## What changed
- Réglage `READING_MODELS` sur le PC (hors dépôt) : Gemini lit les pages. Il n'écrit pas les réponses et ne les contrôle pas.
- La page Documents et la zone de dépôt disent que chaque page part vers un service externe, et de n'ajouter aucun dossier de patient.
