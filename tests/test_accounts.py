"""Comptes et sessions."""
from concurrent.futures import ThreadPoolExecutor

import pytest

from docagent import accounts as module
from docagent.accounts import IDLE_HOURS, LOCK_SECONDS, MAX_PER_ADDRESS, SESSION_DAYS, AccountLocked, Accounts

EMAIL, PASSWORD = "lea@example.com", "correct-horse"


@pytest.fixture
def clock(monkeypatch):
    now = [1_800_000_000.0]
    monkeypatch.setattr(module.time, "time", lambda: now[0])
    return now


@pytest.fixture
def accounts(tmp_path):
    return Accounts(tmp_path / "data" / "docagent.db")


def test_create_then_verify(accounts):
    user = accounts.create("  Léa   Martin ", " Lea@Example.com ", PASSWORD)
    assert (user.name, user.email, user.provider) == ("Léa Martin", EMAIL, "local")
    assert accounts.verify("LEA@example.com", PASSWORD) == user
    assert accounts.verify(EMAIL, PASSWORD + "x") is None
    assert accounts.verify("inconnu@example.com", PASSWORD) is None


@pytest.mark.parametrize("name, email, password", [
    ("", EMAIL, PASSWORD), ("Léa", "lea", PASSWORD), ("Léa", "lea@example", PASSWORD),
    ("Léa", "a@b.fr\nBcc: c@d.fr", PASSWORD), ("Léa", EMAIL, "1234567")])
def test_create_refuses_bad_values(accounts, name, email, password):
    with pytest.raises(ValueError):
        accounts.create(name, email, password)


def test_address_is_taken_once(accounts):
    accounts.create("Léa", EMAIL, PASSWORD)
    with pytest.raises(ValueError, match="existe déjà"):
        accounts.create("Autre", EMAIL.upper(), "autre-mot-de-passe")


def test_same_password_typed_on_two_keyboards(accounts):
    accounts.create("Léa", EMAIL, "me\u0301decine")
    assert accounts.verify(EMAIL, "m\u00e9decine")


@pytest.mark.parametrize("exists", [True, False])
def test_five_failures_lock_for_fifteen_minutes(accounts, clock, exists):
    if exists:
        accounts.create("Léa", EMAIL, PASSWORD)
    for _ in range(5):
        assert accounts.verify(EMAIL, "mauvais-mot") is None
    with pytest.raises(AccountLocked, match="15 minutes"):
        accounts.verify(EMAIL, PASSWORD)
    clock[0] += LOCK_SECONDS
    assert bool(accounts.verify(EMAIL, PASSWORD)) is exists


def test_simultaneous_attempts_do_not_bypass_the_limit(accounts):
    def attempt(_):
        try:
            return accounts.verify(EMAIL, "mauvais-mot")
        except AccountLocked:
            return "bloqué"

    with ThreadPoolExecutor(12) as pool:
        assert list(pool.map(attempt, range(12))).count("bloqué") == 7


def test_success_resets_failures(accounts):
    accounts.create("Léa", EMAIL, PASSWORD)
    for _ in range(2):
        for _ in range(4):
            accounts.verify(EMAIL, "mauvais-mot")
        assert accounts.verify(EMAIL, PASSWORD)


def test_unknown_address_costs_the_same_work(accounts, monkeypatch):
    calls = []
    derive = module._derive
    monkeypatch.setattr(module, "_derive", lambda *a: calls.append(1) or derive(*a))
    accounts.verify("inconnu@example.com", PASSWORD)
    assert len(calls) == 1


def test_google_account_is_separate_from_local(accounts):
    local = accounts.create("Léa", EMAIL, PASSWORD)
    google = accounts.google(EMAIL.upper(), "Léa M.")
    assert google.id != local.id and google.provider == "google"
    assert accounts.google(EMAIL, "Autre nom").id == google.id
    assert accounts.verify(EMAIL, PASSWORD) == local
    only = accounts.google("max@example.com", "")
    assert only.name == "max@example.com" and accounts.verify("max@example.com", "") is None


def test_session_lifecycle(accounts):
    user = accounts.create("Léa", EMAIL, PASSWORD)
    first, second = accounts.open_session(user, "Firefox"), accounts.open_session(user, "Firefox")
    assert first != second and accounts.session_user(first, "Firefox") == user
    accounts.close_session(first)
    assert accounts.session_user(first, "Firefox") is None and accounts.session_user(second, "Firefox") == user
    assert accounts.session_user("", "Firefox") is None and accounts.session_user("inventé", "Firefox") is None


def test_token_works_only_in_its_own_browser(accounts):
    user = accounts.create("Léa", EMAIL, PASSWORD)
    token = accounts.open_session(user, "Firefox")
    assert accounts.session_user(token, "Chrome") is None and accounts.session_user(token) is None
    assert accounts.session_user(token, "Firefox") == user


def test_unused_session_closes_after_twelve_hours(accounts, clock):
    user = accounts.create("Léa", EMAIL, PASSWORD)
    token = accounts.open_session(user, "Firefox")
    clock[0] += IDLE_HOURS * 3600 - 1
    assert accounts.session_user(token, "Firefox") == user  # cet usage repousse la fermeture
    clock[0] += IDLE_HOURS * 3600 - 1
    assert accounts.session_user(token, "Firefox") == user
    clock[0] += IDLE_HOURS * 3600
    assert accounts.session_user(token, "Firefox") is None


def test_used_session_still_closes_after_seven_days(accounts, clock):
    user = accounts.create("Léa", EMAIL, PASSWORD)
    token = accounts.open_session(user, "Firefox")
    for _ in range(SESSION_DAYS * 4 - 1):
        clock[0] += 6 * 3600
        assert accounts.session_user(token, "Firefox") == user
    clock[0] += 6 * 3600
    assert accounts.session_user(token, "Firefox") is None


def test_close_all_sessions_of_one_account(accounts):
    user, other = accounts.create("Léa", EMAIL, PASSWORD), accounts.create("Max", "max@example.com", PASSWORD)
    tokens, kept = [accounts.open_session(user, b) for b in "ab"], accounts.open_session(other, "a")
    accounts.close_all_sessions(user)
    assert [accounts.session_user(t, b) for t, b in zip(tokens, "ab")] == [None, None]
    assert accounts.session_user(kept, "a") == other


def test_address_limit(accounts, clock):
    for _ in range(MAX_PER_ADDRESS):
        accounts.count_address("192.0.2.1")
    with pytest.raises(AccountLocked):
        accounts.count_address("192.0.2.1")
    accounts.count_address("192.0.2.2")
    clock[0] += LOCK_SECONDS
    accounts.count_address("192.0.2.1")


def test_typed_email_cannot_fill_the_counter_of_an_address(accounts):
    for _ in range(5):
        accounts.verify("IP:192.0.2.1", "mauvais-mot")
    for _ in range(MAX_PER_ADDRESS):
        accounts.count_address("192.0.2.1")


def test_nothing_secret_is_written_in_clear(accounts):
    token = accounts.open_session(accounts.create("Léa", EMAIL, PASSWORD))
    written = b"".join(f.read_bytes() for f in accounts.path.parent.iterdir())
    assert EMAIL.encode() in written
    assert PASSWORD.encode() not in written and token.encode() not in written


def test_guest_has_three_questions(accounts):
    assert accounts.guest_left("a") == 3
    first, second, third, refused = [accounts.use_guest_question("a") for _ in range(4)]
    assert first == second == third and first.provider == "guest" and refused is None
    assert accounts.guest_left("a") == 0 and accounts.guest_left("b") == 3
    accounts.return_guest_question("a")
    accounts.return_guest_question("inconnu")
    assert accounts.guest_left("a") == 1


def test_guest_limit_holds_with_simultaneous_questions(accounts):
    with ThreadPoolExecutor(8) as pool:
        assert sum(bool(u) for u in pool.map(lambda _: accounts.use_guest_question("a"), range(16))) == 3


def test_released_guest_keeps_the_count_but_not_the_identity(accounts):
    guest = accounts.use_guest_question("a")
    assert accounts.use_guest_question("b").id != guest.id
    assert accounts.release_guest("a") == guest.id and accounts.release_guest("a") is None
    assert accounts.release_guest("inconnu") is None and accounts.guest_left("a") == 2
    assert accounts.use_guest_question("a").id != guest.id
