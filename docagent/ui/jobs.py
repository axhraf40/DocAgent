"""Exécute l'agent dans un fil séparé, pour que l'interface reste utilisable pendant la réponse."""
from __future__ import annotations

import itertools
import logging
import threading
import time
from dataclasses import dataclass, field
from typing import Any, Callable

from ..schemas import AgentEvent, Message, Mode, Source

log = logging.getLogger(__name__)
_ids = itertools.count(1)


@dataclass
class Turn:
    """Une question et l'état de sa réponse."""

    question: str
    mode: Mode = "multimodal"
    doc_ids: list[str] | None = None
    model: str = ""  # modèle choisi, vide pour le choix automatique
    id: int = field(default_factory=lambda: next(_ids))
    text: str = ""
    steps: list[AgentEvent] = field(default_factory=list)
    sources: list[Source] = field(default_factory=list)
    status: str = "attente"  # attente, en_cours, termine, arrete, erreur
    error: str = ""
    scope: str = "document"
    problem: str = ""  # défaut relevé par la dernière vérification
    seconds: float = 0.0
    calls: int = 0
    models: list[str] = field(default_factory=list)  # modèles qui ont répondu
    cancelled: bool = False
    shown: bool = False  # la première source a été ouverte dans le lecteur
    conversation: int | None = None  # numéro dans l'historique, connu une fois le tour enregistré
    forget: bool = False  # conversation supprimée pendant la réponse : ne pas l'enregistrer
    saving: bool = False  # enregistrement encore à faire

    @property
    def running(self) -> bool:
        return self.saving or self.status in ("attente", "en_cours")

    def source(self, n: int) -> Source | None:
        return next((s for s in self.sources if s.n == n), None)

    def apply(self, event: AgentEvent) -> None:
        data: dict[str, Any] = event.data
        if event.type == "token":
            self.text += data.get("text", "")
            return
        if event.type == "sources":
            self.sources = [Source.model_validate(s) for s in data.get("sources", [])]
            return
        if event.type == "error":
            self.status, self.error = "erreur", data.get("message", "Erreur inconnue.")
            return
        if event.type == "done":
            self.seconds, self.calls = float(data.get("seconds", 0)), int(data.get("calls", 0))
            self.models = list(data.get("models", []))
            return
        if event.type == "plan":
            self.scope = data.get("scope", "document")
        elif event.type == "verify":
            self.problem = "" if data.get("ok", True) else data.get("problem", "")
        elif event.type == "revise":
            self.text, self.problem = "", ""
        self.steps.append(event)


def _answer(agent, turn: Turn, history: list[Message]) -> None:
    if turn.cancelled:
        turn.status = "arrete"
        return
    turn.status = "en_cours"
    start = time.monotonic()
    try:
        for event in agent.run(turn.question, history, turn.doc_ids, turn.mode, turn.model):
            if turn.cancelled:
                break
            turn.apply(event)
    except Exception as e:  # une panne doit s'afficher, pas laisser la page en attente
        log.exception("réponse interrompue")
        turn.status, turn.error = "erreur", str(e) or "La réponse a été interrompue."
    turn.seconds = turn.seconds or time.monotonic() - start
    if turn.status == "en_cours":
        turn.status = "arrete" if turn.cancelled else "termine"


def _run(agent, turn: Turn, history: list[Message], on_done: Callable[[Turn], None] | None) -> None:
    # Le tour reste « en cours » jusqu'à son enregistrement, pour que la question suivante rejoigne la même conversation.
    turn.saving = on_done is not None
    _answer(agent, turn, history)
    if on_done:
        try:
            on_done(turn)
        except Exception:  # la réponse reste affichée même si elle n'a pas pu être enregistrée
            log.exception("réponse non enregistrée dans l'historique")
        turn.saving = False


def start(agent, turns: list[Turn], history: list[Message] | None = None,
          on_done: Callable[[Turn], None] | None = None) -> threading.Thread:
    """Traite les questions l'une après l'autre.

    on_done(turn) est appelé dans le fil de la réponse, donc même si la page a été rechargée ou fermée.
    Il ne doit pas lire st.session_state.
    """

    def work():
        for turn in turns:
            _run(agent, turn, history or [], on_done)

    thread = threading.Thread(target=work, daemon=True, name="docagent-reponse")
    thread.start()
    return thread


def history_of(turns: list[Turn], limit: int = 3) -> list[Message]:
    out: list[Message] = []
    for t in [t for t in turns if t.status == "termine" and t.text][-limit:]:
        out += [Message(role="user", content=t.question), Message(role="assistant", content=t.text)]
    return out
