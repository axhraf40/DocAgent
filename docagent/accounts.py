"""Comptes et sessions, dans la base SQLite locale. Aucun mot de passe ni jeton n'y est écrit en clair."""
from __future__ import annotations

import hashlib
import hmac
import re
import secrets
import sqlite3
import time
import unicodedata
from contextlib import closing
from dataclasses import dataclass
from pathlib import Path

SESSION_DAYS = 7  # durée maximale d'une connexion
IDLE_HOURS = 12  # une connexion inutilisée se ferme plus tôt
MIN_PASSWORD = 8
MAX_FAILURES = 5
LOCK_SECONDS = 15 * 60
MAX_PER_ADDRESS = 30  # essais de connexion et créations de compte par adresse IP, sur la même durée
GUEST_QUESTIONS = 3  # questions possibles sans compte, par navigateur

_EMAIL = re.compile(r"[^@\s<>\"',;]+@[^@\s<>\"',;]+\.[^@\s<>\"',;.]+")
_SCHEMA = """
CREATE TABLE IF NOT EXISTS users (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL,
  email TEXT NOT NULL,
  provider TEXT NOT NULL,
  password BLOB,
  created_at REAL NOT NULL,
  UNIQUE (provider, email)
);
CREATE TABLE IF NOT EXISTS browser_sessions (
  token_hash TEXT PRIMARY KEY,
  user_id INTEGER NOT NULL REFERENCES users(id),
  browser TEXT NOT NULL,
  seen_at REAL NOT NULL,
  expires_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS login_failures (
  email TEXT PRIMARY KEY,
  failures INTEGER NOT NULL,
  last_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS guests (
  token_hash TEXT PRIMARY KEY,
  questions INTEGER NOT NULL,
  user_id INTEGER REFERENCES users(id)
);
"""


@dataclass(frozen=True)
class User:
    id: int
    name: str
    email: str
    provider: str  # "local", "google", ou "guest" pour un visiteur sans compte


GUEST = User(0, "Invité", "", "guest")  # avant la première question


class AccountLocked(ValueError):
    """Trop d'essais : le compte est bloqué quelques minutes."""


def _clean_email(email: str) -> str:
    return email.strip().lower()


def _clean_name(name: str) -> str:
    return " ".join(name.split())[:80]


def _derive(password: str, salt: bytes) -> bytes:
    # Un même accent peut être codé de deux façons selon le clavier : NFKC les ramène à une seule.
    secret = unicodedata.normalize("NFKC", password).encode("utf-8", "surrogatepass")
    return hashlib.scrypt(secret, salt=salt, n=2**15, r=8, p=3, maxmem=2**26, dklen=32)


def _token_hash(token: str) -> str:
    return hashlib.sha256(token.encode("utf-8", "surrogatepass")).hexdigest()


class Accounts:
    def __init__(self, path: Path):
        self.path = Path(path)
        self.path.parent.mkdir(parents=True, exist_ok=True)
        self._decoy = secrets.token_bytes(48)  # comparé quand le compte n'existe pas
        with closing(self._connect()) as db:
            db.execute("PRAGMA journal_mode=WAL")
            db.executescript(_SCHEMA)

    def _connect(self) -> sqlite3.Connection:
        db = sqlite3.connect(self.path, timeout=10)
        db.row_factory = sqlite3.Row
        db.execute("PRAGMA foreign_keys=ON")
        return db

    # Comptes

    def create(self, name: str, email: str, password: str) -> User:
        name, email = _clean_name(name), _clean_email(email)
        if not name:
            raise ValueError("Indiquez votre nom.")
        if len(email) > 254 or not _EMAIL.fullmatch(email):
            raise ValueError("Cette adresse e-mail n'est pas valide.")
        if len(password) < MIN_PASSWORD:
            raise ValueError(f"Le mot de passe doit compter au moins {MIN_PASSWORD} caractères.")
        salt = secrets.token_bytes(16)
        user = self._insert(name, email, "local", salt + _derive(password, salt))
        if user is None:
            raise ValueError("Un compte existe déjà avec cette adresse.")
        return user

    def verify(self, email: str, password: str) -> User | None:
        email = _clean_email(email)
        # L'essai est compté avant le calcul : des essais simultanés ne contournent pas la limite.
        self._count_attempt(email)
        with closing(self._connect()) as db:
            row = db.execute("SELECT * FROM users WHERE provider = 'local' AND email = ?", (email,)).fetchone()
        stored = row["password"] if row else self._decoy
        # Le calcul a lieu même sans compte, pour que la durée ne révèle pas les adresses connues.
        same = hmac.compare_digest(_derive(password, stored[:16]), stored[16:])
        if not (same and row):
            return None
        with closing(self._connect()) as db, db:
            db.execute("DELETE FROM login_failures WHERE email = ?", (email,))
        return _user(row)

    def google(self, email: str, name: str) -> User:
        """Compte lié à une adresse que Google a vérifiée, distinct du compte local de même adresse."""
        email = _clean_email(email)
        if not email:
            raise ValueError("Google n'a pas transmis d'adresse e-mail.")
        user = self._insert(_clean_name(name) or email, email, "google", None)
        if user:
            return user
        with closing(self._connect()) as db:
            return _user(db.execute("SELECT * FROM users WHERE provider = 'google' AND email = ?", (email,)).fetchone())

    def administrator(self) -> int | None:
        """Numéro du premier compte créé, qui gère aussi les documents des autres."""
        with closing(self._connect()) as db:
            return db.execute("SELECT MIN(id) FROM users WHERE provider IN ('local', 'google')").fetchone()[0]

    def _insert(self, name: str, email: str, provider: str, password: bytes | None) -> User | None:
        """Rend None si le compte existe déjà."""
        with closing(self._connect()) as db, db:
            row = db.execute(
                "INSERT INTO users (name, email, provider, password, created_at) VALUES (?, ?, ?, ?, ?) "
                "ON CONFLICT (provider, email) DO NOTHING RETURNING id",
                (name, email, provider, password, time.time())).fetchone()
        return User(row["id"], name, email, provider) if row else None

    def _count_attempt(self, key: str, limit: int = MAX_FAILURES) -> None:
        now = time.time()
        with closing(self._connect()) as db, db:
            db.execute("BEGIN IMMEDIATE")
            db.execute("DELETE FROM login_failures WHERE last_at <= ?", (now - LOCK_SECONDS,))
            row = db.execute("SELECT failures, last_at FROM login_failures WHERE email = ?", (key,)).fetchone()
            if row and row["failures"] >= limit:
                minutes = max(1, -int(-(row["last_at"] + LOCK_SECONDS - now) // 60))
                raise AccountLocked(f"Trop d'essais. Réessayez dans {minutes} minute{'s' if minutes > 1 else ''}.")
            db.execute("INSERT INTO login_failures VALUES (?, 1, ?) ON CONFLICT (email) "
                       "DO UPDATE SET failures = failures + 1, last_at = excluded.last_at", (key, now))

    def count_address(self, address: str) -> None:
        """Freine les essais répétés depuis une même adresse IP, quel que soit le compte visé."""
        # En majuscules : une adresse e-mail, toujours en minuscules, ne peut pas prendre la place de cette clé.
        self._count_attempt(f"IP:{address}", MAX_PER_ADDRESS)

    # Sessions

    def open_session(self, user: User, browser: str = "") -> str:
        """Le jeton est toujours neuf : un jeton connu avant la connexion ne donne accès à rien."""
        token = secrets.token_urlsafe(32)
        now = time.time()
        with closing(self._connect()) as db, db:
            db.execute("DELETE FROM browser_sessions WHERE expires_at <= ? OR seen_at <= ?", (now, now - IDLE_HOURS * 3600))
            db.execute("INSERT INTO browser_sessions VALUES (?, ?, ?, ?, ?)",
                       (_token_hash(token), user.id, _token_hash(browser), now, now + SESSION_DAYS * 86400))
        return token

    def session_user(self, token: str, browser: str = "") -> User | None:
        """Utilisateur de cette session. Un jeton présenté par un autre navigateur est refusé."""
        if not token:
            return None
        now, key = time.time(), _token_hash(token)
        # La recherche porte sur le hachage : sa durée n'apprend rien sur le jeton.
        with closing(self._connect()) as db, db:
            row = db.execute("SELECT users.*, seen_at FROM browser_sessions s JOIN users ON users.id = s.user_id "
                             "WHERE token_hash = ? AND browser = ? AND expires_at > ? AND seen_at > ?",
                             (key, _token_hash(browser), now, now - IDLE_HOURS * 3600)).fetchone()
            if row and now - row["seen_at"] > 60:
                db.execute("UPDATE browser_sessions SET seen_at = ? WHERE token_hash = ?", (now, key))
        return _user(row) if row else None

    def close_session(self, token: str) -> None:
        with closing(self._connect()) as db, db:
            db.execute("DELETE FROM browser_sessions WHERE token_hash = ?", (_token_hash(token),))

    def close_all_sessions(self, user: User) -> None:
        with closing(self._connect()) as db, db:
            db.execute("DELETE FROM browser_sessions WHERE user_id = ?", (user.id,))

    # Visiteurs sans compte

    def guest_left(self, token: str) -> int:
        """Nombre de questions encore possibles. Un jeton inconnu est celui d'un nouveau visiteur."""
        with closing(self._connect()) as db:
            row = db.execute("SELECT questions FROM guests WHERE token_hash = ?", (_token_hash(token),)).fetchone()
        return max(0, GUEST_QUESTIONS - (row["questions"] if row else 0))

    def use_guest_question(self, token: str) -> User | None:
        """Compte une question et rend le visiteur, ou None si la limite est atteinte, même avec plusieurs onglets."""
        key = _token_hash(token)
        with closing(self._connect()) as db, db:
            db.execute("BEGIN IMMEDIATE")
            counted = db.execute("INSERT INTO guests VALUES (?, 1, NULL) ON CONFLICT (token_hash) DO UPDATE "
                                 "SET questions = questions + 1 WHERE questions < ?", (key, GUEST_QUESTIONS)).rowcount
            if not counted:
                return None
            user_id = db.execute("SELECT user_id FROM guests WHERE token_hash = ?", (key,)).fetchone()["user_id"]
            if user_id is None:
                user_id = db.execute("INSERT INTO users (name, email, provider, created_at) VALUES ('Invité', ?, 'guest', ?)",
                                     (secrets.token_hex(16), time.time())).lastrowid
                db.execute("UPDATE guests SET user_id = ? WHERE token_hash = ?", (user_id, key))
        return User(user_id, "Invité", "", "guest")

    def return_guest_question(self, token: str) -> None:
        """Une question restée sans réponse à cause d'une panne ne compte pas."""
        with closing(self._connect()) as db, db:
            db.execute("UPDATE guests SET questions = questions - 1 WHERE token_hash = ? AND questions > 0",
                       (_token_hash(token),))

    def release_guest(self, token: str) -> int | None:
        """Détache le visiteur de ce navigateur et rend son numéro. Le nombre de questions posées est gardé."""
        key = _token_hash(token)
        with closing(self._connect()) as db, db:
            row = db.execute("SELECT user_id FROM guests WHERE token_hash = ?", (key,)).fetchone()
            db.execute("UPDATE guests SET user_id = NULL WHERE token_hash = ?", (key,))
        return row["user_id"] if row else None


def _user(row: sqlite3.Row) -> User:
    return User(row["id"], row["name"], row["email"], row["provider"])
