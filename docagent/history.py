"""Historique des conversations, gardé dans la base SQLite du dossier de données."""
from __future__ import annotations

import json
import sqlite3
import time
import unicodedata
from contextlib import closing
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path

from .schemas import AgentEvent, Source
from .ui.jobs import Turn

TITLE_LENGTH = 80

_SCHEMA = """
CREATE TABLE IF NOT EXISTS conversations (
    id INTEGER PRIMARY KEY AUTOINCREMENT,  -- un numéro supprimé ne resservira pas
    user_id INTEGER NOT NULL,
    title TEXT NOT NULL,
    updated_at REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS conversations_by_user ON conversations (user_id, updated_at);
CREATE TABLE IF NOT EXISTS turns (
    id INTEGER PRIMARY KEY,
    conversation_id INTEGER NOT NULL REFERENCES conversations (id) ON DELETE CASCADE,
    created_at REAL NOT NULL,
    mode TEXT NOT NULL,
    question TEXT NOT NULL,
    answer TEXT NOT NULL,
    details TEXT NOT NULL  -- sources, étapes et mesures, en JSON
);
CREATE TABLE IF NOT EXISTS transfers (old_user INTEGER PRIMARY KEY, new_user INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS turns_by_conversation ON turns (conversation_id);
"""

# Champs simples de Turn, repris tels quels dans la colonne details.
_FIELDS = ("doc_ids", "status", "error", "scope", "problem", "seconds", "calls")


@dataclass(frozen=True)
class Conversation:
    id: int
    title: str
    updated_at: datetime  # en UTC
    questions: int
    comparison: bool = False  # la même question posée aux deux approches


def plain(text: str) -> str:
    """Texte sans accents ni majuscules, pour la recherche."""
    text = unicodedata.normalize("NFKD", text.casefold().replace("œ", "oe").replace("æ", "ae").replace("’", "'"))
    return "".join(c for c in text if not unicodedata.combining(c))


def _title(text: str) -> str:
    text = " ".join(text.split())
    return text if len(text) <= TITLE_LENGTH else text[:TITLE_LENGTH - 1].rstrip() + "…"


def _worth_keeping(turn: Turn) -> bool:
    return turn.status in ("termine", "erreur") or (turn.status == "arrete" and bool(turn.text))


class History:
    def __init__(self, path: Path):
        self.path = Path(path)
        self.path.parent.mkdir(parents=True, exist_ok=True)
        with closing(self._connect()) as db:
            db.execute("PRAGMA journal_mode = WAL")
            db.executescript(_SCHEMA)

    def _connect(self) -> sqlite3.Connection:
        db = sqlite3.connect(self.path, timeout=10)
        db.execute("PRAGMA foreign_keys = ON")
        db.create_function("plain", 1, plain, deterministic=True)
        return db

    def owns(self, user_id: int, conversation_id: int) -> bool:
        with closing(self._connect()) as db:
            return db.execute("SELECT 1 FROM conversations WHERE id = ? AND user_id = ?",
                              (conversation_id, user_id)).fetchone() is not None

    def save(self, user_id: int, conversation_id: int | None, turn: Turn) -> int | None:
        """Ajoute un tour fini et rend le numéro de sa conversation, créée au premier tour.

        Rend None sans rien écrire si la conversation a été supprimée ou appartient à un autre utilisateur.
        """
        if not _worth_keeping(turn):
            return conversation_id
        now = time.time()
        details = {name: getattr(turn, name) for name in _FIELDS}
        details["model"], details["models"] = getattr(turn, "model", ""), list(getattr(turn, "models", []))
        details["sources"] = [s.model_dump() for s in turn.sources]
        details["steps"] = [s.model_dump() for s in turn.steps]
        with closing(self._connect()) as db, db:
            moved = db.execute("SELECT new_user FROM transfers WHERE old_user = ?", (user_id,)).fetchone()
            if moved:  # le visiteur s'est connecté pendant la réponse
                user_id = moved[0]
            if conversation_id is None:
                conversation_id = db.execute("INSERT INTO conversations (user_id, title, updated_at) VALUES (?, ?, ?)",
                                             (user_id, _title(turn.question), now)).lastrowid
            elif not db.execute("UPDATE conversations SET updated_at = ? WHERE id = ? AND user_id = ?",
                                (now, conversation_id, user_id)).rowcount:
                return None
            db.execute("INSERT INTO turns (conversation_id, created_at, mode, question, answer, details) "
                       "VALUES (?, ?, ?, ?, ?, ?)",
                       (conversation_id, now, turn.mode, turn.question, turn.text,
                        json.dumps(details, ensure_ascii=False)))
        return conversation_id

    def transfer(self, old_user: int, new_user: int) -> int | None:
        """Donne à un compte les conversations commencées sans compte, et rend la dernière.

        Une réponse encore en cours s'enregistrera aussi dans le nouveau compte."""
        with closing(self._connect()) as db, db:
            db.execute("INSERT OR REPLACE INTO transfers VALUES (?, ?)", (old_user, new_user))
            db.execute("UPDATE conversations SET user_id = ? WHERE user_id = ?", (new_user, old_user))
            row = db.execute("SELECT id FROM conversations WHERE user_id = ? ORDER BY updated_at DESC LIMIT 1", (new_user,)).fetchone()
        return row[0] if row else None

    def list(self, user_id: int, search: str = "") -> list[Conversation]:
        """Les plus récentes d'abord. Tous les mots cherchés doivent se trouver dans un même échange."""
        words = plain(search).split()
        match = " AND ".join(["instr(plain(c.title || ' ' || s.question || ' ' || s.answer), ?)"] * len(words))
        found = f"AND EXISTS (SELECT 1 FROM turns s WHERE s.conversation_id = c.id AND {match})" if words else ""
        with closing(self._connect()) as db:
            rows = db.execute(
                "SELECT c.id, c.title, c.updated_at, COUNT(t.id), SUM(t.mode = 'texte') "
                "FROM conversations c JOIN turns t ON t.conversation_id = c.id "
                f"WHERE c.user_id = ? {found} GROUP BY c.id ORDER BY c.updated_at DESC, c.id DESC",
                (user_id, *words)).fetchall()
        # Seule la vue Comparaison interroge le RAG texte seul.
        return [Conversation(id=i, title=title, updated_at=datetime.fromtimestamp(at, timezone.utc),
                             questions=1 if text_only else count, comparison=bool(text_only))
                for i, title, at, count, text_only in rows]

    def load(self, user_id: int, conversation_id: int) -> list[Turn]:
        with closing(self._connect()) as db:
            rows = db.execute(
                "SELECT t.mode, t.question, t.answer, t.details FROM turns t "
                "JOIN conversations c ON c.id = t.conversation_id "
                "WHERE c.id = ? AND c.user_id = ? ORDER BY t.id", (conversation_id, user_id)).fetchall()
        turns = []
        for mode, question, answer, raw in rows:
            details = json.loads(raw)
            turn = Turn(question=question, mode=mode, text=answer, shown=True, conversation=conversation_id,
                        sources=[Source.model_validate(s) for s in details["sources"]],
                        steps=[AgentEvent.model_validate(s) for s in details["steps"]],
                        **{name: details[name] for name in _FIELDS})
            turn.model, turn.models = details["model"], details["models"]
            turns.append(turn)
        return turns

    def rename(self, user_id: int, conversation_id: int, title: str) -> None:
        if not title.strip():
            raise ValueError("Le titre ne peut pas être vide.")
        with closing(self._connect()) as db, db:
            db.execute("UPDATE conversations SET title = ? WHERE id = ? AND user_id = ?",
                       (_title(title), conversation_id, user_id))

    def delete(self, user_id: int, conversation_id: int) -> None:
        with closing(self._connect()) as db, db:
            db.execute("DELETE FROM conversations WHERE id = ? AND user_id = ?", (conversation_id, user_id))

    def delete_all(self, user_id: int) -> None:
        with closing(self._connect()) as db, db:
            db.execute("DELETE FROM conversations WHERE user_id = ?", (user_id,))
