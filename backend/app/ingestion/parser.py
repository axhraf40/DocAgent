"""PDF parsing: text, tables, figures and scanned pages.

- Text and tables are read directly with PyMuPDF (no AI model needed).
- Scanned pages (almost no text layer) and pages with large figures are rendered
  to an image and sent to the vision model through the API, which returns a
  textual description / transcription that we index like any other text.
"""
from __future__ import annotations

import logging
from dataclasses import dataclass
from pathlib import Path

import pymupdf as fitz

from ..llm import LLMClient, LLMError

log = logging.getLogger(__name__)

SCAN_TEXT_THRESHOLD = 40      # fewer characters than this => treat page as scanned
FIGURE_AREA_THRESHOLD = 0.08  # images covering more than 8% of the page => describe them
MAX_VISION_PAGES = 15         # protect the free-tier quota

SCAN_PROMPT = (
    "This is a scanned document page. Transcribe all of its text faithfully, keeping "
    "headings and lists. Render tables as Markdown tables. Describe any figure in one "
    "or two sentences prefixed with 'Figure:'. Answer in the document's language."
)
FIGURE_PROMPT = (
    "Describe only the figures, charts, diagrams and images on this page (ignore plain "
    "body text). For charts give the title, axes, units, main values and trend. "
    "For diagrams explain the components and relations. Be factual and concise. "
    "Answer in the document's language."
)


@dataclass
class PageContent:
    page: int  # 1-based
    modality: str  # text | image | scan
    text: str


def _tables_markdown(page: "fitz.Page") -> list[str]:
    out = []
    try:
        for t in page.find_tables().tables:
            md = t.to_markdown().strip()
            if md:
                out.append(md)
    except Exception as e:  # table detection is best-effort
        log.debug("table extraction failed on page %s: %s", page.number + 1, e)
    return out


def _figure_ratio(page: "fitz.Page") -> float:
    page_area = abs(page.rect) or 1.0
    area = 0.0
    for info in page.get_image_info():
        r = fitz.Rect(info["bbox"]) & page.rect
        area += abs(r)
    return min(area / page_area, 1.0)


def _render(page: "fitz.Page", dpi: int = 130) -> bytes:
    return page.get_pixmap(dpi=dpi).tobytes("png")


def parse_pdf(path: Path, llm: LLMClient | None, enable_vision: bool = True) -> tuple[int, list[PageContent]]:
    contents: list[PageContent] = []
    vision_budget = MAX_VISION_PAGES if (enable_vision and llm) else 0
    with fitz.open(path) as doc:
        n_pages = doc.page_count
        for page in doc:
            pno = page.number + 1
            text = page.get_text("text").strip()

            if len(text) < SCAN_TEXT_THRESHOLD:
                if vision_budget > 0:
                    vision_budget -= 1
                    try:
                        contents.append(PageContent(pno, "scan", llm.describe_image(_render(page, 160), SCAN_PROMPT)))
                    except LLMError as e:
                        log.warning("vision failed on page %s: %s", pno, e)
                continue

            tables = _tables_markdown(page)
            body = text + ("\n\n" + "\n\n".join(tables) if tables else "")
            contents.append(PageContent(pno, "text", body))

            if vision_budget > 0 and _figure_ratio(page) > FIGURE_AREA_THRESHOLD:
                vision_budget -= 1
                try:
                    desc = llm.describe_image(_render(page), FIGURE_PROMPT)
                    contents.append(PageContent(pno, "image", desc))
                except LLMError as e:
                    log.warning("vision failed on page %s: %s", pno, e)
    return n_pages, contents


def parse_text_file(path: Path) -> tuple[int, list[PageContent]]:
    text = path.read_text(encoding="utf-8", errors="ignore")
    return 1, [PageContent(1, "text", text)]


def parse_image_file(path: Path, llm: LLMClient | None) -> tuple[int, list[PageContent]]:
    if not llm:
        return 1, []
    return 1, [PageContent(1, "scan", llm.describe_image(path.read_bytes(), SCAN_PROMPT))]


def parse_any(path: Path, llm: LLMClient | None, enable_vision: bool = True) -> tuple[int, list[PageContent]]:
    ext = path.suffix.lower()
    if ext == ".pdf":
        return parse_pdf(path, llm, enable_vision)
    if ext in {".txt", ".md"}:
        return parse_text_file(path)
    if ext in {".png", ".jpg", ".jpeg", ".webp"}:
        if ext != ".png":  # normalise to PNG for the data URL
            pix = fitz.Pixmap(str(path))
            tmp = path.with_suffix(".png")
            pix.save(tmp)
            path = tmp
        return parse_image_file(path, llm)
    raise ValueError(f"Unsupported file type: {ext}")
