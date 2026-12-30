<p align="center"><img src="docs/media/logo.png" width="420" alt="DocAgent, documents de santé"></p>

# DocAgent : assistant documentaire multimodal

PFA EMSI Rabat, 5e année IA & SD : *Développement d'un assistant RAG agentique et multimodal pour l'extraction et la synthèse de documents complexes.*

DocAgent répond à des questions sur des documents de santé et ouvre la page citée à côté de la réponse. L'utilisateur ajoute une recommandation, un guide, une fiche ou un article, en PDF ou en image. Le site s'adresse aux médecins et aux étudiants en médecine et ne pose pas de diagnostic.

![Une question posée à DocAgent, la réponse, puis la page citée qui s'ouvre à côté](docs/media/docagent-demo.gif)

*Vraies réponses du site, attentes coupées. Documents : Haute Autorité de santé (HAS).*

[Voir la vidéo (2 min 28)](docs/media/docagent-court.mp4) · [Lire le rapport](livrables/1-rapport/Rapport_PFA.pdf) · [Lancer le site](#lancer-le-site)

## Le site en images

| La réponse et sa page source | Le texte seul face à l'agent multimodal |
|---|---|
| ![Réponse avec la page citée ouverte à droite](docs/media/captures/reponse-page-citee.jpg) | ![Deux réponses à la même question et le schéma source](docs/media/captures/comparaison.jpg) |
| **Les étapes de l'agent** | **Une réponse absente des documents** |
| ![Liste des étapes, avec leur durée et le contrôle final](docs/media/captures/etapes.png) | ![Le site dit qu'il n'a pas trouvé et montre ses recherches](docs/media/captures/absent-des-documents.png) |
| **Les documents** | **Le mode Recherche** |
| ![Liste des documents avec leurs pages lues](docs/media/captures/documents.png) | ![Rapport de recherche avec ses pages citées](docs/media/captures/rapport-de-recherche.png) |
| **Les compétences** | **PubMed** |
| ![Compétences activées dans un espace](docs/media/captures/competences.png) | ![Articles trouvés sur PubMed](docs/media/captures/pubmed.png) |
| **L'accord avant un appel extérieur** | **Le thème sombre** |
| ![Demande d'accord avant un appel à openFDA](docs/media/captures/demande-accord.png) | ![Paramètres du site en thème sombre](docs/media/captures/theme-sombre.png) |

Captures faites avec un compte de démonstration fictif. PubMed et openFDA passent par les serveurs d'un développeur indépendant.

## Résultats

Le jeu de test compte 56 questions sur 16 documents de la HAS (372 pages) : 51 ont une réponse dans les documents, 5 n'en ont pas ou demandent un diagnostic.

| | Texte seul | Agent multimodal |
|---|---|---|
| Réponses correctes | 23 sur 51 | **36 sur 51** |
| Réponses fausses | 7 sur 51 | 6 sur 51 |
| Page attendue citée | 36 sur 51 | **45 sur 51** |
| Refus corrects | 5 sur 5 | 5 sur 5 |
| Temps médian | **19 s** | 74 s |

Les questions ont été rédigées avec l'aide d'une IA et les réponses jugées par une autre IA, sans expert médical. Les graphiques restent le point faible : 1 réponse correcte sur 4. Les réponses et les jugements sont dans [`evaluation/`](evaluation).

## Pourquoi c'est un RAG multimodal

Un RAG classique ne lit que le texte extrait du PDF. Dans les documents de santé, une bonne partie de l'information est dans des arbres décisionnels, des tableaux et des figures, souvent sans couche texte.

1. **Indexation.** Chaque page est convertie en image. Un modèle de vision lit l'image de **chaque** page et relève les tableaux (en Markdown), les graphiques et les branches des arbres décisionnels. Si un modèle d'embeddings multimodal est configuré, l'image de la page est aussi vectorisée.
2. **Recherche.** Recherche hybride dans Qdrant : vecteur de l'image de la page, vecteurs du texte et des lectures de la vision, et mots-clés (BM25), fusionnés par rang (RRF).
3. **Agent LangGraph.** Le modèle de vision regarde les **images** des pages trouvées, garde les utiles et relance une recherche s'il manque quelque chose. Il rédige ensuite à partir des images d'origine, en citant chaque fait, puis contrôle sa réponse contre les images.
4. **Comparaison.** Le mode « RAG texte seul » (une recherche dans le texte du PDF, une réponse, aucune image) sert de référence pour le chapitre 3 du rapport.

```mermaid
graph TD
  start([question]) -- multimodal --> planifier
  start -- texte --> chercher_texte
  planifier --> rechercher --> examiner
  planifier --> refuser
  planifier -- image déjà créée par un outil --> annoncer
  examiner -- il manque des pages --> rechercher
  examiner --> rediger
  chercher_texte --> rediger
  rediger --> verifier --> corriger
```

## Structure

Tous les modèles sont appelés par une API (Google Gemini, OpenRouter ou NVIDIA). Rien ne tourne en local, à part la base vectorielle.

```
site/                     interface du site (React), construite dans site/dist
server/                   serveur du site (Rust) : comptes, espaces, conversations, documents, outils ; il contient l'interface
docagent/                 assistant en Python, lancé par le serveur
  worker.py               adresse locale par laquelle le serveur appelle l'assistant
  ingestion.py            PDF → images de pages, lecture de chaque image par le modèle de vision
  store.py                Qdrant : collections pages (image) et passages (dense + BM25)
  library.py              dépôt, indexation en arrière-plan, reprise, suppression
  corpus.py               références du corpus d'essai (titre, date, source)
  agent.py, prompts.py    graphe LangGraph et consignes des modèles
  llm.py                  client OpenRouter et NVIDIA : modèles de secours, nouvelles tentatives, embeddings
corpus/                   corpus d'essai : 16 PDF de la HAS, manifeste et jeu de test (56 questions)
tests/                    285 tests de la partie Python, avec des modèles simulés (ceux du serveur sont dans server/tests/)
evaluation/               réponses des deux modes aux 56 questions, et jugements
livrables/                rapport, présentation, document d'explication et guide de déploiement
docs/                     journal des changements, captures, animation et vidéo
Dockerfile, docker-compose.yml   le site et le serveur Qdrant
requirements-site.txt     paquets Python du site ; requirements.txt y ajoute ceux de l'ancienne interface et des tests
streamlit_app.py, interface.py   ancienne interface Streamlit, avec accounts.py, owners.py, history.py, web/ et ui/ dans docagent/
backend/, frontend/       prototype v0.1 (FastAPI + React), conservé pour l'historique
```

## Lancer le site

### Avec Docker

Il faut Docker Desktop et une clé de modèle (OpenRouter, NVIDIA ou Gemini).

```powershell
copy .env.example .env      # seulement si .env n'existe pas encore, puis collez-y la clé
docker compose up -d --build
```

Ouvrez http://localhost:3000, créez un compte, puis allez dans **Documents**. Déposez vos propres documents (PDF ou image), ou cliquez sur « Exemples de la HAS ». La première construction prend plusieurs minutes.

Le modèle de vision relève le titre, l'organisme et la date sur la première page d'un document ajouté. Vérifiez-les et corrigez-les si besoin.

- Collez la clé elle-même dans `.env` (`GEMINI_API_KEY`, par exemple). Les réglages `..._FILE` désignent un fichier de Windows, absent du conteneur : Docker les ignore. Un modèle n'est utilisé que s'il figure dans `VISION_MODELS`, avec le préfixe `gemini:` pour Google.
- Sans clé, le texte des documents est indexé, mais ils restent en « Lecture incomplète » et l'assistant ne peut pas répondre.
- Les comptes, les documents et la base Qdrant sont dans deux volumes Docker, séparés du dossier `data`. `docker compose down` les garde, `docker compose down -v` les efface.
- `docker compose ps` montre l'état des deux services, `docker compose logs -f site` le journal du site.

### Sans Docker (Windows)

Il faut Python 3.11 ou plus récent, Node.js avec pnpm, et Rust. L'interface se construit avant le serveur, qui l'inclut. Lancez tout depuis le dossier du projet :

```powershell
python -m venv .venv
.venv\Scripts\pip install -r requirements-site.txt
copy .env.example .env      # seulement si .env n'existe pas encore, puis collez-y la clé
pnpm --dir site install --frozen-lockfile
pnpm --dir site build
cargo run --release --manifest-path server/Cargo.toml
```

### Ancienne interface Streamlit

Elle reste dans le dépôt et utilise le même dossier `data` : arrêtez le site avant de la lancer. Elle répond aussi sur http://localhost:3000.

```powershell
.venv\Scripts\activate
pip install -r requirements.txt
streamlit run streamlit_app.py
```

Tests Python, sans clé ni réseau : `python -m pytest tests -q`, après `pip install -r requirements.txt`.

## Comptes et connexion avec Google

Un visiteur peut poser 3 questions sans compte. Ensuite, il doit se connecter, et sa conversation passe dans son historique. Un compte se crée avec une adresse e-mail et un mot de passe. Les comptes et les conversations sont dans `data/docagent.db`, sur la machine qui héberge l'application. Les mots de passe sont hachés (scrypt), les conversations ne sont pas chiffrées. Chaque compte ne voit que ses conversations ; les documents sont communs à tous les comptes, mais seul le compte qui a ajouté un document peut le supprimer ou modifier sa source. Le premier compte créé est l'administrateur : il gère tous les documents, dont ceux du corpus d'exemple. Il n'y a pas de réinitialisation du mot de passe par e-mail.

Le bouton « Continuer avec Google » apparaît quand `GOOGLE_CLIENT_ID` est rempli dans `.env` :

1. Dans Google Cloud, page « Identifiants », créez ou ouvrez un identifiant client OAuth de type **Application Web**.
2. Dans « Origines JavaScript autorisées », ajoutez `http://localhost` et `http://localhost:3000`. Google peut mettre quelques minutes à en tenir compte.
3. Copiez l'identifiant client dans `GOOGLE_CLIENT_ID`, relancez l'application et ouvrez http://localhost:3000 (pas 127.0.0.1).

Aucun code secret n'est nécessaire : Google remet au navigateur un jeton signé, et l'application en vérifie la signature et le destinataire.

## Adresses et sécurité

| Adresse | Contenu | Accès |
|---|---|---|
| `/ask` | Questions | tous, 3 questions sans compte |
| `/login`, `/signup` | Connexion, création de compte | tous |
| `/documents`, `/history`, `/compare` | Documents, historique, comparaison | compte exigé |

- Le cookie de connexion est posé par le serveur en `HttpOnly` : aucun script de la page ne peut le lire. Il est renouvelé à chaque connexion, lié au navigateur, et expire après 12 heures sans activité ou 7 jours. « Se déconnecter partout » ferme toutes les sessions du compte.
- Les en-têtes de sécurité (politique de contenu, interdiction d'afficher le site dans un autre) sont produits par la bibliothèque [secure](https://github.com/TypeError/secure). Les règles de session suivent l'aide-mémoire de l'[OWASP](https://cheatsheetseries.owasp.org/cheatsheets/Session_Management_Cheat_Sheet.html).
- Les formulaires et les connexions venant d'un autre site sont refusés, et les essais de mot de passe sont limités par compte et par adresse IP.
- Le site n'écoute que sur cet ordinateur. Pour le publier, placez-le derrière un serveur HTTPS et complétez `ALLOWED_HOSTS`.
- Limites : deux personnes qui partagent le même navigateur doivent se déconnecter. En HTTP, un autre programme malveillant de l'ordinateur pourrait recevoir le cookie.

## Choix du modèle

Le menu placé au-dessus de la question liste les modèles de `VISION_MODELS`. Le modèle choisi est essayé en premier. S'il est occupé, un autre répond et son nom figure sous la réponse. L'indexation des documents suit toujours l'ordre automatique.

## Trois services de modèles

DocAgent sait appeler OpenRouter, NVIDIA (https://build.nvidia.com) et Google Gemini. Dans `VISION_MODELS`, le préfixe `nvidia:` désigne un modèle servi par NVIDIA et `gemini:` un modèle servi par Google. L'application essaie les modèles dans l'ordre et passe d'un service à l'autre si besoin. La clé NVIDIA se place dans `NVIDIA_API_KEY`, ou dans un fichier hors du projet indiqué par `NVIDIA_API_KEY_FILE`.

`python scripts/tester_modeles.py` cherche les modèles de vision de NVIDIA qui conviennent.

## Limites des modèles gratuits

- Sans crédit acheté, OpenRouter accepte 50 requêtes par jour sur les modèles gratuits, et 1000 par jour avec 10 $ de crédit. La lecture des 329 pages utiles du corpus demande au moins 329 requêtes, puis 4 à 7 par question en mode multimodal.
- Les modèles gratuits sont souvent saturés. `VISION_MODELS` liste plusieurs modèles essayés dans l'ordre, et une page non lue peut être reprise plus tard sans relire les autres.
- La recherche par l'image de la page demande un modèle d'embeddings multimodal (`EMBEDDING_MODEL`). Sans lui, la recherche se fait par mots-clés dans le texte du PDF et dans ce que la vision a lu.

## Journal des changements

Chaque changement est décrit dans [`docs/changelog/`](docs/changelog/README.md).

## Clés et données

Aucune clé n'est dans ce dépôt. Elles se placent dans `.env`, que Git ignore, ou dans des fichiers hors du projet. [`.env.example`](.env.example) donne la liste des réglages, avec des valeurs vides pour les clés. Les comptes, les conversations et les documents ajoutés restent dans `data/`, que Git ignore aussi.

N'écrivez aucune donnée de patient dans une question ou un document : les pages et les questions sont envoyées à un service externe.

## Auteurs et crédits

BOUHMALA ACHRAF et LAMSSALEM MOHAMMED NIZAR, encadrés par Mr BARBARA IDRISS. EMSI Rabat, année universitaire 2026-2027.

- L'interface vient de [NexusRAG](https://github.com/LeDat98/NexusRAG), de Le Duc Dat, sous licence MIT : voir [`site/THIRD_PARTY.md`](site/THIRD_PARTY.md).
- Les documents du corpus appartiennent à la Haute Autorité de santé (www.has-sante.fr) et sont repris sans modification.
- Musique de la vidéo : Sascha Ende, ende.app (CC BY 4.0).
