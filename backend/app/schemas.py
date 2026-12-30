from typing import Literal

from pydantic import BaseModel, Field

Modality = Literal["text", "image", "scan"]
DocStatus = Literal["processing", "ready", "error"]


class Chunk(BaseModel):
    id: str
    doc_id: str
    doc_name: str
    page: int  # 1-based
    modality: Modality = "text"
    text: str


class DocumentInfo(BaseModel):
    id: str
    name: str
    status: DocStatus = "processing"
    pages: int = 0
    chunks: int = 0
    error: str | None = None


class ChatMessage(BaseModel):
    role: Literal["user", "assistant"]
    content: str


class ChatRequest(BaseModel):
    question: str
    history: list[ChatMessage] = Field(default_factory=list)
    doc_ids: list[str] | None = None  # restrict search to these documents


class Citation(BaseModel):
    n: int
    chunk_id: str
    doc_id: str
    doc_name: str
    page: int
    modality: Modality
    snippet: str
