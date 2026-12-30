"""Menu du modèle et mention du modèle qui a répondu."""
import time

import pytest
from streamlit.testing.v1 import AppTest

from docagent.schemas import AgentEvent
from docagent.ui import jobs, models

from .test_ui import _compare_page, app, settle  # noqa: F401  (app est une fixture)

GEMMA, NEMOTRON = "google/gemma-4-31b-it:free", "nvidia/nemotron-3.5-super-vl:free"
NVIDIA = "nvidia:nvidia/nemotron-3.5-super-vl-120b-a12b"


@pytest.mark.parametrize("model, expected", [
    (NVIDIA, "Nemotron 3.5 Super VL (NVIDIA)"),
    (NEMOTRON, "Nemotron 3.5 Super VL (OpenRouter)"),
    (GEMMA, "Gemma 4 31B (OpenRouter)"),
    ("google/gemma-4-26b-a4b-it:free", "Gemma 4 26B (OpenRouter)"),
    ("nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free", "Nemotron 3 Nano Omni (OpenRouter)"),
    ("particle-ai/particle-1:free", "Particle 1 (OpenRouter)"),
    ("nvidia:thinkingmachines/inkling-2-mini", "Inkling 2 Mini (NVIDIA)"),
])
def test_labels(model, expected):
    assert models.label(model) == expected


@pytest.mark.parametrize("chosen, answered, expected", [
    ("", [], ""),
    ("", [GEMMA], "Réponse de Gemma 4 31B"),
    (GEMMA, [GEMMA], "Réponse de Gemma 4 31B"),
    ("", ["a/inkling-2-mini", GEMMA], "Réponse d'Inkling 2 Mini et Gemma 4 31B"),
    (GEMMA, [NEMOTRON], "Réponse de Nemotron 3.5 Super VL, à la place de Gemma 4 31B"),
    (GEMMA, [GEMMA, NEMOTRON],
     "Réponse de Gemma 4 31B et Nemotron 3.5 Super VL. Gemma 4 31B n'a pas répondu à toutes les étapes"),
    (NEMOTRON, [NVIDIA], "Réponse de Nemotron 3.5 Super VL (NVIDIA), à la place de Nemotron 3.5 Super VL (OpenRouter)"),
])
def test_caption_tells_who_answered(chosen, answered, expected):
    assert models.used_caption(jobs.Turn("q", model=chosen, models=answered)) == expected


class ModelAgent:
    """Répond toujours avec Gemma, quel que soit le modèle demandé."""

    def __init__(self):
        self.asked = []

    def run(self, question, history, doc_ids, mode, model=""):
        self.asked.append((mode, model))
        yield AgentEvent(type="token", data={"text": "Oui."})
        yield AgentEvent(type="done", data={"seconds": 1, "calls": 1, "models": [GEMMA]})


@pytest.fixture
def ready(app):  # noqa: F811
    test, services = app()
    services.llm.models, services.agent = [GEMMA, NEMOTRON, NVIDIA], ModelAgent()
    return test.run(), services


def captions(test):
    return [c.value for c in test.caption]


def test_choice_goes_to_the_agent_and_stays_for_the_next_question(ready):
    test, services = ready
    assert test.radio[0].value == "" and test.radio[0].options[0] == "Automatique"
    test.radio[0].set_value(NEMOTRON).run()
    for question in ("Un ?", "Deux ?"):
        test.chat_input[0].set_value(question).run()
        settle(test, "turns")
    assert not test.exception
    assert services.agent.asked == [("multimodal", NEMOTRON)] * 2
    assert "Réponse de Gemma 4 31B, à la place de Nemotron 3.5 Super VL" in captions(test)


def test_removed_model_goes_back_to_automatic(ready):
    test, services = ready
    test.radio[0].set_value(NVIDIA).run()
    services.llm.models = [GEMMA, NEMOTRON]
    test.run()
    assert not test.exception and test.radio[0].value == ""
    test.chat_input[0].set_value("Un ?").run()
    settle(test, "turns")
    assert services.agent.asked == [("multimodal", "")]


def test_recent_failure_is_shown_without_losing_the_choice(ready):
    test, services = ready
    test.radio[0].set_value(NEMOTRON).run()
    services.llm.failures = {GEMMA: time.monotonic() - 125, NVIDIA: time.monotonic() - 3600}
    test.run()
    assert test.radio[0].value == NEMOTRON
    assert list(test.radio[0].proto.captions) == ["Suit l'ordre de cette liste", "Sans réponse il y a 2\u00a0min", "", ""]


def test_no_menu_for_a_single_model(app):  # noqa: F811
    test, services = app()
    services.llm.models = [GEMMA]
    assert not test.run().radio and not test.exception


def test_comparison_uses_one_model_for_both_modes(ready):
    _, services = ready
    page = AppTest.from_function(_compare_page, default_timeout=20).run()
    page.radio[0].set_value(NEMOTRON).run()
    page.text_input[0].set_value("Quelle cible ?")
    next(b for b in page.button if b.label == "Comparer").click().run()
    settle(page, "compare")
    assert not page.exception
    assert services.agent.asked == [("texte", NEMOTRON), ("multimodal", NEMOTRON)]
    assert captions(page).count("Réponse de Gemma 4 31B, à la place de Nemotron 3.5 Super VL") == 2
