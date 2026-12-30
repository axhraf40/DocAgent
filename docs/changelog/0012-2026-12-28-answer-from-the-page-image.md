# 0012 – Répondre à partir de l'image de la page, et dire quand rien n'a été vérifié

- **Date:** 2026-12-28
- **Type:** fix
- **Status:** done

## Why
Sur la même grille colorée (guide MRC, p. 16), Particle 1 a donné deux bonnes réponses puis une mauvaise. Le modèle recevait aussi la lecture du tableau faite par Gemini, qui contient les deux mêmes erreurs. C'est la cause probable, elle n'est pas prouvée.
Le contrôle, resté sans réponse, a attendu plusieurs minutes et n'était signalé que dans la liste des étapes.

## What changed
- La réponse est écrite à partir de l'image et du texte de la page. La lecture enregistrée des tableaux et figures ne sert plus qu'à trouver la page, ou à remplacer une image absente.
- Une réponse sans second avis commence par « Réponse non vérifiée », avec un triangle au lieu de la coche verte.
- Le contrôle dure au plus une minute, et trente secondes par modèle. Un même modèle servi par deux services ne compte pas comme un second avis.

## How to test / verify
`python -m pytest tests/test_agent.py tests/test_llm.py` et `cargo test --test chat`. Il faut poser la question plusieurs fois avec de vrais modèles pour mesurer l'effet.
