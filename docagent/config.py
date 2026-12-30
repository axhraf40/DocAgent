"""Réglages de l'application, lus dans l'environnement ou dans le fichier .env."""
import re
from functools import cached_property, lru_cache
from pathlib import Path

from pydantic_settings import BaseSettings, SettingsConfigDict


def _key(value: str, file: str, pattern: str) -> str:
    """Clé donnée directement ou gardée dans un fichier texte hors du projet.

    Le fichier l'emporte : une variable du même nom, réglée dans Windows pour un autre projet, est alors ignorée."""
    if not file:
        return value.strip()
    try:
        found = re.search(pattern, Path(file).read_text(encoding="utf-8-sig"))
    except (OSError, UnicodeDecodeError):
        return ""
    return found.group() if found else ""


class Settings(BaseSettings):
    model_config = SettingsConfigDict(env_file=".env", env_file_encoding="utf-8", extra="ignore")

    openrouter_api_key: str = ""
    openrouter_base_url: str = "https://openrouter.ai/api/v1"

    # Second service, facultatif : https://build.nvidia.com. La clé peut rester dans un fichier hors du projet.
    nvidia_api_key: str = ""
    nvidia_api_key_file: str = ""
    nvidia_base_url: str = "https://integrate.api.nvidia.com/v1"

    # Troisième service, facultatif : https://aistudio.google.com/apikey. Offre gratuite : Google peut utiliser ce qu'il reçoit.
    gemini_api_key: str = ""
    gemini_api_key_file: str = ""
    gemini_base_url: str = "https://generativelanguage.googleapis.com/v1beta/openai/"

    # Modèles de vision, du préféré au dernier recours, séparés par des virgules.
    # Le préfixe « nvidia: » envoie la requête à NVIDIA, « gemini: » à Google, sinon elle va à OpenRouter.
    vision_models: str = "google/gemma-4-31b-it:free,nvidia/nemotron-3.5-super-vl:free"

    # Modèles qui lisent les pages des documents ajoutés, dans la même écriture. Vide = les mêmes que ci-dessus.
    reading_models: str = ""
    # Autre clé Gemini pour lire les pages. Vide = celle des réponses.
    reading_gemini_api_key_file: str = ""

    # Embeddings multimodaux (texte et image dans le même espace). Vide = mots-clés seuls.
    embedding_model: str = "google/gemini-embedding-2"
    embedding_base_url: str = ""  # vide = openrouter_base_url
    embedding_api_key: str = ""   # vide = openrouter_api_key
    embedding_dim: int = 768

    # Identifiant client Google (public, sans secret). Vide = pas de bouton « Continuer avec Google ».
    google_client_id: str = ""

    # Noms sous lesquels le site répond, séparés par des virgules. Toute autre adresse est refusée.
    allowed_hosts: str = "localhost,127.0.0.1"

    # Vide = base Qdrant embarquée dans data_dir ; sinon adresse du serveur (Docker).
    qdrant_url: str = ""
    data_dir: Path = Path("data")
    corpus_dir: Path = Path("corpus")  # documents fournis avec l'application

    page_dpi: int = 130
    top_pages: int = 4      # pages rendues par une recherche
    max_pages: int = 6      # images de pages transmises au modèle pour répondre
    max_searches: int = 3   # tours de recherche de l'agent
    verify_answer: bool = True

    @cached_property
    def nvidia_key(self) -> str:
        return _key(self.nvidia_api_key, self.nvidia_api_key_file, r"nvapi-[\w-]+")

    @cached_property
    def gemini_key(self) -> str:
        return _key(self.gemini_api_key, self.gemini_api_key_file, r"(?:AIza|AQ\.)[\w.-]{20,}")

    @property
    def vision_model_list(self) -> list[str]:
        return [m.strip() for m in self.vision_models.split(",") if m.strip()]

    @property
    def allowed_host_list(self) -> list[str]:
        return [h.strip() for h in self.allowed_hosts.split(",") if h.strip()]

    @property
    def database(self) -> Path:
        """Comptes, sessions et conversations."""
        return self.data_dir / "docagent.db"

    @property
    def files_dir(self) -> Path:
        return self.data_dir / "files"

    @property
    def pages_dir(self) -> Path:
        return self.data_dir / "pages"

    @property
    def readings_dir(self) -> Path:
        return self.data_dir / "readings"


@lru_cache
def get_settings() -> Settings:
    return Settings()
