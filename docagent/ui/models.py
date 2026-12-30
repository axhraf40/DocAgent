"""Choix du modèle : menu de la zone de saisie et mention sous la réponse."""
from __future__ import annotations

import re
import time
from pathlib import Path

import streamlit as st

from ..llm import GEMINI, NVIDIA, service
from . import text as t
from .jobs import Turn

CSS = Path(__file__).parent / "models.css"
RECENT = 10 * 60  # un échec plus ancien, en secondes, ne dit plus rien de l'état du modèle
DROPPED = {"it", "instruct", "reasoning"}
SIZED = {"nano", "mini", "small", "medium", "large", "super", "ultra"}  # ce nom de gamme dit déjà la taille


def name(model: str) -> str:
    """« google/gemma-4-31b-it:free » devient « Gemma 4 31B »."""
    words = model.removeprefix(service(model)).split("/")[-1].split(":")[0].split("-")
    sized = bool(SIZED.intersection(words))
    kept = []
    for word in words:
        size = re.fullmatch(r"\d+b", word)
        if word in DROPPED or re.fullmatch(r"a\d+b", word) or (size and sized):
            continue
        kept.append(word.upper() if size or word in ("vl", "gpt", "oss") else word[:1].upper() + word[1:])
    return " ".join(kept) or model


def label(model: str) -> str:
    return f"{name(model)} ({ {NVIDIA: 'NVIDIA', GEMINI: 'Google'}.get(service(model), 'OpenRouter')})"


def chosen(services, key: str) -> str:
    """Modèle choisi dans le menu, vide pour « Automatique » ou si le modèle n'est plus proposé."""
    model = st.session_state.get(key, "")
    return model if model in services.llm.models else ""


def _state(llm, model: str) -> str:
    """Dernier échec connu, sans interroger le service."""
    failed = llm.failures.get(model)
    age = time.monotonic() - failed if failed is not None else RECENT
    if age >= RECENT:
        return ""
    return f"Sans réponse il y a {int(age // 60)}{t.NBSP}min" if age >= 60 else "Sans réponse à l'instant"


def picker(services, key: str) -> str:
    """Menu du modèle. Rend le modèle à essayer en premier, vide pour « Automatique »."""
    models = services.llm.models
    if len(models) < 2:
        return ""
    current = chosen(services, key)
    if st.session_state.get(key, "") != current:
        st.session_state[key] = current
    st.html(CSS)
    with st.popover(name(current) if current else "Modèle automatique", icon=":material/tune:", type="tertiary",
                    key=f"{key}_menu"):
        with st.container(key=f"{key}_list", gap="small"):
            st.radio("Modèle à essayer en premier", ["", *models], key=key, persist_state="session",
                     format_func=lambda m: label(m) if m else "Automatique",
                     captions=["Suit l'ordre de cette liste", *(_state(services.llm, m) for m in models)])
            st.caption("Si le modèle choisi est occupé, un autre répond à sa place. "
                       "Son nom figure sous la réponse.")
    return current


def _join(names: list[str]) -> str:
    return " et ".join(filter(None, [", ".join(names[:-1]), names[-1]]))


def _of(names: str) -> str:
    return f"d'{names}" if names[0].lower() in "aeiouy" else f"de {names}"


def used_caption(turn: Turn) -> str:
    """Dit quels modèles ont répondu, et si ce n'est pas celui qui était choisi. Vide si on ne le sait pas."""
    if not turn.models:
        return ""
    involved = set(turn.models) | ({turn.model} if turn.model else set())
    twins = len({name(m) for m in involved}) < len(involved)  # le même modèle chez deux services
    show = label if twins else name
    text = f"Réponse {_of(_join([show(m) for m in turn.models]))}"
    if turn.model and turn.model not in turn.models:
        return f"{text}, à la place {_of(show(turn.model))}"
    if turn.model and len(turn.models) > 1:
        return f"{text}. {show(turn.model)} n'a pas répondu à toutes les étapes"
    return text
