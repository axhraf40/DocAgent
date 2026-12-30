# 0020 – Docker lance le nouveau site

- **Date:** 2026-12-30
- **Type:** fix
- **Status:** done

## Why
Le `Dockerfile` et `docker-compose.yml` lançaient encore l'ancienne interface Streamlit.

## What changed
- `Dockerfile` : construit l'interface React, puis le serveur Rust qui l'inclut, puis une image Python avec le serveur, l'assistant et le corpus. Le site tourne avec un utilisateur sans privilèges.
- `docker-compose.yml` : le site sur http://localhost:3000, visible seulement sur cet ordinateur, et le serveur Qdrant v1.21.0. Deux volumes gardent les données.
- `requirements-site.txt` : paquets de l'assistant, sans Streamlit. `requirements.txt` reprend cette liste et ajoute l'ancienne interface et les tests.
- `.dockerignore`, `.env.example` et README mis à jour. L'origine Google donnée en exemple est `http://localhost:3000`.

## Decisions & alternatives
- Les réglages `..._FILE` sont vidés dans Docker. Un fichier de clé l'emporte sur la clé collée : un chemin Windows, introuvable dans le conteneur, aurait fait ignorer la clé.
- Les volumes gardent leurs noms, `donnees` et `vecteurs`. Le dossier `data` d'une installation sans Docker n'est pas repris.

## How to test / verify
`docker compose up -d --build`, puis `docker compose ps` : les deux services doivent être « healthy ».

Essai du 30/12/2026 sous Linux, sans clé de modèle :
- Construction en 3 minutes environ, image de 235 Mo compressée.
- Compte créé, 16 documents d'exemple (329 pages) indexés par leur texte en 36 secondes. Le site affiche « Lecture incomplète », car aucun modèle n'a lu les images.
- Après `docker compose down` puis `up`, le compte, les documents et la recherche sont toujours là.
- `requirements.txt` : 285 tests Python réussis, ancienne interface lancée.

## Next steps
Essai sur Docker Desktop pour Windows, avec une vraie clé et la connexion Google.
