# 0014 – Outils connectés : compte, images et compétences

- **Date:** 2026-12-29
- **Type:** feature
- **Status:** done

## Why
L'utilisateur veut connecter de vrais serveurs MCP, dont Canva pour créer des images, et des compétences pour les essayer.

## What changed
- Un serveur peut demander un compte (OAuth, PKCE) : bouton « Se connecter », jetons chiffrés, renouvelés par le site.
- Une image rendue par un outil s'affiche sous la réponse. Pour un travail long (`generate-image`), le site attend le résultat avec `get-generate-image-job`, à régler sur Auto.
- Le choix d'un outil suit la compétence active. Quatre compétences : articles récents, essais cliniques, recommandation et recherche, illustration.
- « Serveurs à essayer » : PubMed, ClinicalTrials.gov, openFDA (hébergés par un développeur indépendant) et Canva. Rien n'est connecté sans clic.
- Limite des paramètres d'un outil : 14 000 caractères, pour la recherche d'essais.

## Limits
- Les images enregistrées ne sont pas encore supprimées avec la conversation.
