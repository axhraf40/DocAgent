import json

import pymupdf as fitz
import pytest
from fastapi.testclient import TestClient

from app.config import Settings
from app.llm import LLMClient
from app.main import create_app


class FakeLLM(LLMClient):
    """Replaces OpenRouter in tests: deterministic answers, no network."""

    def __init__(self, settings, with_embeddings=False):
        super().__init__(settings)
        self.with_embeddings = with_embeddings
        self.vision_calls = 0

    def chat(self, messages, model=None, temperature=0.2):
        prompt = messages[-1]["content"]
        if "planner" in prompt:
            if "hello" in prompt.lower().split("new question:")[-1]:
                return json.dumps({"needs_search": False, "reasoning": "greeting", "queries": []})
            return "```json\n" + json.dumps({"needs_search": True, "reasoning": "r",
                                             "queries": ["revenue 2024", "revenue growth"]}) + "\n```"
        if "enough to answer" in prompt:
            return json.dumps({"sufficient": True, "missing": "", "new_queries": []})
        return "ok"

    def chat_stream(self, messages, temperature=0.2):
        yield from ["Revenue was ", "12 M€ [1]."]

    def describe_image(self, png_bytes, prompt):
        self.vision_calls += 1
        return "Figure: bar chart of revenue per year, rising from 8 to 12 M€."

    @property
    def has_embeddings(self):
        return self.with_embeddings

    def embed(self, texts):
        return [[float(len(t) % 7), 1.0, float("revenue" in t.lower())] for t in texts]


def make_pdf(path):
    doc = fitz.open()
    p1 = doc.new_page()
    p1.insert_text((72, 72), "Annual report 2024. The company revenue reached 12 million euros,", fontsize=11)
    p1.insert_text((72, 90), "a growth of 50 percent compared to 2023 thanks to exports.", fontsize=11)
    pix = fitz.Pixmap(fitz.csRGB, fitz.IRect(0, 0, 200, 200), False)
    pix.set_rect(pix.irect, (30, 120, 200))
    p1.insert_image(fitz.Rect(72, 150, 372, 450), pixmap=pix)
    doc.new_page()  # empty page = "scanned"
    p3 = doc.new_page()
    p3.insert_text((72, 72), "Risks: currency exchange and supply chain delays are the main risks.", fontsize=11)
    doc.save(path)


@pytest.fixture
def settings(tmp_path):
    return Settings(openrouter_api_key="test", data_dir=tmp_path / "data", enable_vision=True)


@pytest.fixture
def pdf_path(tmp_path):
    p = tmp_path / "report.pdf"
    make_pdf(p)
    return p


@pytest.fixture
def client_factory(settings):
    def make(with_embeddings=False):
        llm = FakeLLM(settings, with_embeddings)
        return TestClient(create_app(settings, llm)), llm
    return make
