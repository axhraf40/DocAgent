"""Propriétaires des documents. La bibliothèque est commune, mais chaque document appartient au compte qui l'a ajouté.

Toute modification demandée par un utilisateur passe par ici : le droit est vérifié au moment de l'action.
"""
from __future__ import annotations

import sqlite3
import threading
from contextlib import closing
from pathlib import Path
from typing import Iterable

from .accounts import Accounts, User
from .library import Library
from .schemas import DocumentInfo, Reference

_SCHEMA = "CREATE TABLE IF NOT EXISTS documents (doc_id TEXT PRIMARY KEY, user_id INTEGER NOT NULL)"


class Owners:
    def __init__(self, path: Path, accounts: Accounts, library: Library):
        self.path, self.accounts, self.library = Path(path), accounts, library
        self._lock = threading.Lock()  # un ajout et son propriétaire vont ensemble
        with closing(self._connect()) as db, db:
            db.execute(_SCHEMA)

    def _connect(self) -> sqlite3.Connection:
        return sqlite3.connect(self.path, timeout=10)

    # Droits

    def manageable(self, user: User, doc_ids: Iterable[str]) -> set[str]:
        """Documents que ce compte peut supprimer ou corriger : les siens, ou tous pour l'administrateur."""
        if user.provider == "guest":
            return set()
        if user.id == self.accounts.administrator():
            return set(doc_ids)
        with closing(self._connect()) as db:
            owned = {row[0] for row in db.execute("SELECT doc_id FROM documents WHERE user_id = ?", (user.id,))}
        return owned & set(doc_ids)

    def _check_member(self, user: User) -> None:
        if user.provider == "guest":
            raise PermissionError("Connectez-vous pour modifier les documents.")

    def _check_manager(self, user: User, doc_id: str) -> None:
        if not self.manageable(user, [doc_id]):
            raise PermissionError("Seul le compte qui a ajouté ce document peut le modifier.")

    # Actions

    def add(self, user: User, filename: str, data: bytes) -> DocumentInfo:
        """Ajoute un document. S'il est déjà dans la bibliothèque, son propriétaire ne change pas."""
        self._check_member(user)
        with self._lock:
            known = {d.id for d in self.library.documents()}
            info = self.library.add(filename, data)
            if info.id not in known and info.reference_from != "corpus":  # le corpus d'exemple n'est à personne
                with closing(self._connect()) as db, db:
                    db.execute("INSERT OR REPLACE INTO documents VALUES (?, ?)", (info.id, user.id))
        return info

    def add_corpus(self, user: User) -> None:
        self._check_member(user)
        with self._lock:
            self.library.add_corpus()

    def resume(self, user: User, doc_id: str) -> None:
        """Ouvert à tous les comptes : reprendre la lecture n'efface rien."""
        self._check_member(user)
        self.library.resume(doc_id)

    def set_reference(self, user: User, doc_id: str, reference: Reference) -> None:
        with self._lock:
            self._check_manager(user, doc_id)
            self.library.set_reference(doc_id, reference)

    def remove(self, user: User, doc_id: str) -> None:
        with self._lock:
            self._check_manager(user, doc_id)
            # La ligne part en premier : après une panne, le document revient à l'administrateur.
            with closing(self._connect()) as db, db:
                db.execute("DELETE FROM documents WHERE doc_id = ?", (doc_id,))
            self.library.remove(doc_id)
