"""Cherche les modèles de vision de NVIDIA utilisables par DocAgent. Lancement : python scripts/tester_modeles.py

Chaque modèle lit une page réelle du corpus d'essai, puis reconnaît une page parmi quatre images, comme le fait
l'agent. La clé n'est jamais affichée. Des noms de modèles peuvent être donnés en arguments.
"""
from __future__ import annotations

import re
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from docagent.config import Settings  # noqa: E402
from docagent.ingestion import read_page, render_pages  # noqa: E402
from docagent.llm import NVIDIA, LLMClient, LLMError, image_part, text_part  # noqa: E402

VISION = re.compile(r"vl\b|vl-|vision|omni|multimodal|gemma-[3-9]|llama-4|pixtral|mistral-(small|medium|large)|"
                    r"ministral|qwen3\.[5-9]|kimi-k2\.[5-9]|kimi-k[3-9]|inkling|step-3", re.I)
OTHER = re.compile(r"embed|guard|detector|parse|clip|rerank|safety|reward|coder|translate", re.I)
# Quatre pages ; la troisième traite du pied à risque.
PAGES = [("has-2024-dt2-synthese.pdf", 4), ("has-2025-dt2-conseils-alimentaires.pdf", 1),
         ("has-2025-dt2-pied-a-risque.pdf", 2), ("has-2016-hta-algorithme.pdf", 1)]


def page_images(settings: Settings, folder: Path) -> list[Path]:
    images = []
    for name, number in PAGES:
        pdf = next(settings.corpus_dir.rglob(name))
        images.append(next(image for n, image, _ in render_pages(pdf, folder / name, settings.page_dpi) if n == number))
    return images


def test(settings: Settings, model: str, images: list[Path]) -> str:
    llm = LLMClient(settings.model_copy(update={"vision_models": NVIDIA + model}), retry_delay=2)
    start = time.monotonic()
    try:
        reading = read_page(llm, images[0], "", "Stratégie thérapeutique")
        content = " ".join([reading.text, reading.summary, *(e.content for e in reading.elements)])
        one = "lue" if "GLP" in content and "30" in content else "lecture incomplète"
    except LLMError as e:
        return f"{model} | échec : {e.__cause__ and str(e.__cause__)[:160] or e}"
    middle = time.monotonic()
    content = [text_part("Quelle image traite du pied à risque et des séances de podologie ? "
                         'Réponds uniquement par {"numero": n}.')]
    for i, image in enumerate(images, 1):
        content += [text_part(f"Image {i}"), image_part(image)]
    try:
        four = "bonne page" if str(llm.chat_json([{"role": "user", "content": content}]).get("numero")) == "3" else "page fausse"
    except LLMError as e:
        four = f"échec : {e.__cause__ and str(e.__cause__)[:160] or e}"
    return f"{model} | 1 image : {one}, {middle - start:.0f} s | 4 images : {four}, {time.monotonic() - middle:.0f} s"


def main() -> None:
    settings = Settings()
    if not settings.nvidia_key:
        sys.exit("Aucune clé NVIDIA : renseignez NVIDIA_API_KEY ou NVIDIA_API_KEY_FILE dans .env.")
    models = sys.argv[1:]
    if not models:
        listed = sorted(m.id for m in LLMClient(settings).nvidia_client.models.list())
        models = [m for m in listed if VISION.search(m) and not OTHER.search(m)]
        print(f"{len(listed)} modèles listés, {len(models)} à essayer", flush=True)
    with tempfile.TemporaryDirectory() as folder:
        images = page_images(settings, Path(folder))
        with ThreadPoolExecutor(4) as pool:
            for line in pool.map(lambda m: test(settings, m, images), models):
                print(line, flush=True)


if __name__ == "__main__":
    main()
