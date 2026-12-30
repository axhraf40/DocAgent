"""Application settings, read from environment variables or backend/.env."""
from functools import lru_cache
from pathlib import Path

from pydantic_settings import BaseSettings, SettingsConfigDict


class Settings(BaseSettings):
    model_config = SettingsConfigDict(env_file=".env", env_file_encoding="utf-8", extra="ignore")

    openrouter_api_key: str = ""
    openrouter_base_url: str = "https://openrouter.ai/api/v1"
    chat_model: str = "meta-llama/llama-3.3-70b-instruct:free"
    vision_model: str = "qwen/qwen2.5-vl-72b-instruct:free"
    enable_vision: bool = True

    embedding_model: str = ""
    embedding_base_url: str = "https://openrouter.ai/api/v1"
    embedding_api_key: str = ""

    max_agent_steps: int = 3
    top_k: int = 6
    chunk_size: int = 1200  # characters
    chunk_overlap: int = 200

    data_dir: Path = Path("data")
    frontend_origin: str = "http://localhost:5173"

    @property
    def uploads_dir(self) -> Path:
        return self.data_dir / "uploads"

    @property
    def index_dir(self) -> Path:
        return self.data_dir / "index"


@lru_cache
def get_settings() -> Settings:
    return Settings()
