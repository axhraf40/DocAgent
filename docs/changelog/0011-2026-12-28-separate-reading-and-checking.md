# 0011 – Lire, répondre et vérifier avec des modèles différents

- **Date:** 2026-12-28
- **Type:** fix
- **Status:** done

## Why
Sur la grille de risque colorée du guide sur la maladie rénale chronique (p. 16), Gemini 3.5 Flash Lite a donné deux niveaux de risque faux, et la vérification, faite par le même modèle, a répondu « conforme ». Particle 1 a donné les deux bons niveaux. Une seule question a été essayée.

## What changed
- La réponse est vérifiée par un autre modèle que celui qui l'a écrite. Si aucun autre n'est disponible, le site écrit « Réponse non vérifiée » au lieu de « conforme ».
- `READING_MODELS` (facultatif) : modèles qui lisent les pages ajoutées, séparés de ceux qui répondent.
- Une réponse vide ne fait plus abandonner tout le document, seulement la page.
- La consigne de lecture demande de laisser vides les cellules vides et de regarder la couleur de chaque case.
- Le nom du modèle s'affiche sans le préfixe du service.

## How to test / verify
`python -m pytest tests/test_agent.py tests/test_llm.py tests/test_library.py`. L'effet de la nouvelle consigne sur de vraies pages n'a pas été mesuré.
