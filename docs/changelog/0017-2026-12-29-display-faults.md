# 0017 – Défauts d'affichage trouvés en préparant le film

- **Date:** 2026-12-29
- **Type:** fix
- **Status:** done

## What changed
- L'avertissement « 50 appels gratuits » ne s'affiche plus quand Gemini ou NVIDIA répond en premier : cette limite est celle d'OpenRouter.
- Un document dont le texte est prêt peut être choisi pendant que ses tableaux et figures sont encore lus. Son état l'indique.
- Le titre d'une conversation change aussitôt après un renommage.
- Une réponse arrêtée par le service avant la fin le dit, au lieu de paraître complète. Gemini est remplacé après 60 secondes de silence, au lieu de 240.
- `outils/video` : enregistrement du site pour le film.
