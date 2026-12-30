"""Historique : base SQLite, enregistrement depuis le fil de réponse et vue, sans réseau."""
import sys
import threading
import time
import types
from datetime import datetime, timedelta

import pytest
import streamlit as st
from PIL import Image
from streamlit.testing.v1 import AppTest

from docagent.accounts import User
from docagent.history import History
from docagent.schemas import AgentEvent, DocumentInfo, Source
from docagent.ui import jobs
from docagent.ui.history import period, when
from docagent.ui.jobs import Turn

from .test_ui import FakeAgent, FakeLibrary, settle, shown


def _turn(question="Quelle cible ?", text="HbA1c à 7 % [S1].", status="termine", **more):
    return Turn(question, text=text, status=status, **more)


@pytest.fixture
def history(tmp_path):
    return History(tmp_path / "data" / "docagent.db")


# ---------- base ----------
def test_a_turn_comes_back_as_it_was(history):
    turn = _turn(doc_ids=["d1"], scope="cas_patient", problem="à voir", seconds=12.5, calls=4, error="",
                 sources=[Source(n=1, doc_id="d1", doc_name="Guide", page=4, image_path="x.jpg", kinds=["schema"])],
                 steps=[AgentEvent(type="search", data={"query": "cible", "pages": 3})])
    turn.model, turn.models = "a", ["b"]
    number = history.save(1, None, turn)
    [again] = history.load(1, number)
    for name in ("question", "text", "mode", "doc_ids", "scope", "problem", "seconds", "calls", "sources", "steps",
                 "status", "model", "models"):
        assert getattr(again, name) == getattr(turn, name), name
    assert again.shown and not again.running and again.id != turn.id and again.conversation == number


def test_first_question_gives_the_title_and_later_turns_join(history):
    number = history.save(1, None, _turn("mot " * 40))
    assert history.save(1, number, _turn("Et ensuite ?")) == number
    [c] = history.list(1)
    assert len(c.title) <= 80 and c.title.endswith("…") and c.questions == 2 and not c.comparison
    assert [t.question for t in history.load(1, number)][1] == "Et ensuite ?"
    assert len(jobs.history_of(history.load(1, number))) == 4  # la conversation rouverte garde son contexte


def test_only_finished_turns_are_kept(history):
    for status, text in (("attente", ""), ("en_cours", "début"), ("arrete", "")):
        assert history.save(1, None, _turn(text=text, status=status)) is None
    assert history.list(1) == []
    history.save(1, None, _turn(text="début", status="arrete"))
    history.save(1, None, _turn(text="", status="erreur", error="Service saturé"))
    assert len(history.list(1)) == 2


def test_most_recent_first(history):
    first, second = (history.save(1, None, _turn(q)) for q in ("a", "b"))
    assert [c.id for c in history.list(1)] == [second, first]
    time.sleep(0.01)
    history.save(1, first, _turn("c"))
    assert [c.id for c in history.list(1)] == [first, second]


def test_search_ignores_accents_and_case(history):
    a = history.save(1, None, _turn("Insuffisance cardiaque du cœur", text="Bêtabloquant en première intention"))
    history.save(1, None, _turn("Otite", text="Amoxicilline, 50 % des cas"))
    found = lambda s: [c.id for c in history.list(1, s)]
    assert found("COEUR") == found("betabloquant") == found("intention insuffisance") == [a]
    assert found("otite cardiaque") == [] and found("%") != found("") and found("' OR 1=1") == []


def test_another_user_cannot_read_rename_delete_or_extend(history):
    number = history.save(1, None, _turn())
    assert history.load(2, number) == [] and history.list(2) == [] and history.list(2, "cible") == []
    assert not history.owns(2, number)
    history.rename(2, number, "Pris")
    history.delete(2, number)
    history.delete_all(2)
    assert history.save(2, number, _turn("Intrus")) is None
    [c] = history.list(1)
    assert c.title == "Quelle cible ?" and len(history.load(1, number)) == 1


def test_rename_and_delete(history):
    number, other = history.save(1, None, _turn()), history.save(1, None, _turn("Autre"))
    history.rename(1, number, "  Mon   titre ")
    assert history.list(1, "titre")[0].title == "Mon titre"
    with pytest.raises(ValueError):
        history.rename(1, number, "  ")
    history.delete(1, number)
    assert history.load(1, number) == [] and [c.id for c in history.list(1)] == [other]
    assert history.save(1, number, _turn()) is None  # une conversation supprimée ne revient pas
    history.delete_all(1)
    assert history.list(1) == []
    assert history.save(1, None, _turn()) > other


def test_several_threads_can_save(history):
    number = history.save(1, None, _turn())
    threads = [threading.Thread(target=history.save, args=(1, number, _turn(f"q{i}"))) for i in range(12)]
    [t.start() for t in threads], [t.join() for t in threads]
    assert history.list(1)[0].questions == 13


# ---------- fil de réponse ----------
def test_turn_stays_running_until_it_is_saved():
    seen = []

    class Agent:
        def run(self, *args):
            yield AgentEvent(type="error", data={"message": "panne"})

    turn = Turn("q")
    jobs.start(Agent(), [turn], on_done=lambda t: seen.append((t.running, t.status))).join(5)
    assert seen == [(True, "erreur")] and not turn.running


def test_a_failed_save_does_not_block_the_answer():
    class Agent:
        def run(self, *args):
            yield AgentEvent(type="token", data={"text": "ok"})

    def broken(turn):
        raise OSError("disque plein")

    turns = [Turn("a"), Turn("b")]
    jobs.start(Agent(), turns, on_done=broken).join(5)
    assert [(t.status, t.running, t.text) for t in turns] == [("termine", False, "ok")] * 2


# ---------- dates ----------
def test_periods_and_dates_in_french():
    now = datetime(2026, 12, 24, 0, 30)
    at = lambda **ago: now - timedelta(**ago)
    assert [period(at(**a), now) for a in ({"minutes": 5}, {"hours": 1}, {"days": 7}, {"days": 8})] == [
        "Aujourd'hui", "Hier", "7 derniers jours", "Plus ancien"]
    assert when(at(hours=1), now) == "23:30" and when(at(days=3), now) == "lundi 21 décembre"
    assert when(datetime(2025, 8, 1), now) == "1er août 2025"


# ---------- interface ----------
def _app():
    import streamlit as st
    from docagent.ui import compare, documents, history, questions

    st.session_state["pages"] = {
        "questions": st.Page(questions.render, title="Questions", url_path="questions", default=True),
        "documents": st.Page(documents.render, title="Documents", url_path="documents"),
        "comparaison": st.Page(compare.render, title="Comparaison", url_path="comparaison"),
        "historique": st.Page(history.render, title="Historique", url_path="historique"),
    }
    page = st.navigation(list(st.session_state["pages"].values()), position="top")
    if target := st.session_state.pop("test_go", None):
        st.switch_page(st.session_state["pages"][target])
    page.run()


@pytest.fixture
def app(tmp_path, monkeypatch, history):
    image = tmp_path / "page.jpg"
    Image.new("RGB", (40, 56), "white").save(image)
    services = types.SimpleNamespace(
        llm=types.SimpleNamespace(ready=True, models=[], failures={}), agent=FakeAgent(image), history=history,
        accounts=types.SimpleNamespace(session_user=lambda *_: st.session_state["user"]),  # session toujours ouverte
        library=FakeLibrary(image, [DocumentInfo(id="d1", name="Guide.pdf", status="pret", pages=3, pages_done=3, pages_read=3),
                                    DocumentInfo(id="d2", name="Autre.pdf", status="pret", pages=1, pages_done=1, pages_read=1)]))
    module = types.ModuleType("docagent.services")
    module.get_services = lambda: services
    monkeypatch.setitem(sys.modules, "docagent.services", module)
    monkeypatch.setattr("docagent.ui.shell.services_module", module)

    def make(user=1):
        test = AppTest.from_function(_app, default_timeout=20)
        test.session_state["user"] = User(user, "A", "a@exemple.test", "local")
        return test.run()

    return make, services


def go(test, page):
    test.session_state["test_go"] = page
    test.run()
    assert not test.exception
    return test


def ask(test, question):
    test.chat_input[0].set_value(question).run()
    return settle(test, "turns")


def test_questions_are_saved_and_reopened(app):
    make, services = app
    test = make()
    ask(ask(test, "Quelle cible ?"), "Et ensuite ?")
    [c] = services.history.list(1)
    assert c.questions == 2 and test.session_state["conversation"] == c.id

    test.button(key="reset").click().run()
    assert test.session_state["conversation"] is None
    ask(test, "Autre sujet")
    assert len(services.history.list(1)) == 2

    fresh = go(make(), "historique")  # nouvelle session du navigateur
    assert "Aujourd'hui" in [s.value for s in fresh.subheader]
    fresh.button(key=f"open_conv_{c.id}").click().run()
    assert not fresh.exception and len(fresh.session_state["turns"]) == 2
    assert "Réponse multimodal" in shown(fresh) and fresh.session_state["view"] == {"doc": "d1", "page": 2}
    ask(fresh, "Suite")
    assert services.agent.asked[-1][1] == 4  # contexte repris
    assert len(services.history.load(1, c.id)) == 3 and len(services.history.list(1)) == 2


def test_answer_finished_after_a_reload_is_saved_for_the_right_user(app):
    make, services = app
    release, normal = threading.Event(), services.agent.run

    def slow(*args):
        release.wait(10)
        yield from normal(*args)

    services.agent.run = slow
    test = make(user=7)
    test.chat_input[0].set_value("Longue question").run()
    turn = test.session_state["turns"][0]
    reloaded = make(user=7)
    other = make(user=8)
    assert "turns" not in reloaded.session_state or reloaded.session_state["turns"] == []
    release.set()
    for _ in range(100):
        if not turn.running:
            break
        time.sleep(0.05)
    assert [c.title for c in services.history.list(7)] == ["Longue question"] and services.history.list(8) == []
    go(reloaded, "historique")
    assert any(b.label == "Longue question" for b in reloaded.button)
    go(other, "historique")
    assert "Aucune conversation" in shown(other)


def test_deleted_document_does_not_break_an_old_answer(app):
    make, services = app
    test = make()
    ask(test, "Quelle cible ?")
    number = services.history.list(1)[0].id
    for left in (services.library.docs[1:], []):  # document supprimé, puis bibliothèque vide
        services.library.docs = left
        test = go(make(), "historique")
        test.button(key=f"open_conv_{number}").click().run()
        assert not test.exception and "Réponse multimodal" in shown(test)
        assert any("supprimé de la bibliothèque" in c.value for c in test.caption)
        turn = test.session_state["turns"][0]
        test.button(key=f"answer_source_{turn.id}_1").click().run()
        assert not test.exception and any("supprimé de la bibliothèque" in c.value for c in test.caption)
        if left:
            test.selectbox(key="view_doc").set_value("d2").run()
            assert not test.exception and test.session_state["view"] == {"doc": "d2", "page": 1}


def test_comparison_is_one_conversation_and_reopens_in_its_view(app):
    make, services = app
    test = go(make(), "comparaison")
    test.text_input[0].set_value("Quelle cible ?")
    test.button[0].click().run()
    settle(test, "compare")
    [c] = services.history.list(1)
    assert c.comparison and c.questions == 1
    assert [t.mode for t in services.history.load(1, c.id)] == ["texte", "multimodal"]

    services.library.docs = services.library.docs[1:]
    fresh = go(make(), "historique")
    fresh.button(key=f"open_conv_{c.id}").click().run()
    assert not fresh.exception
    assert "Réponse texte" in shown(fresh) and "Réponse multimodal" in shown(fresh)
    assert fresh.text_input(key="compare_question").value == "Quelle cible ?"
    turn = fresh.session_state["compare"][0]
    fresh.button(key=f"texte_source_{turn.id}_1").click().run()
    assert not fresh.exception and any("supprimé de la bibliothèque" in x.value for x in fresh.caption)


def test_rename_search_and_delete_in_the_view(app):
    make, services = app
    a, b = (services.history.save(1, None, _turn(q)) for q in ("Otite de l'enfant", "Angine"))
    other = services.history.save(2, None, _turn("Privé"))
    test = go(make(), "historique")
    assert not any(x.label == "Privé" for x in test.button)

    test.button(key=f"rename_conv_{a}").click().run()
    test.text_input[1].set_value("Otite")
    next(x for x in test.button if x.label == "Enregistrer").click().run()
    assert {c.title for c in services.history.list(1)} == {"Otite", "Angine"}

    test.text_input(key="history_search").set_value("ANGÎNE").run()
    keys = [x.key for x in test.button]
    assert f"open_conv_{b}" in keys and f"open_conv_{a}" not in keys
    test.text_input(key="history_search").set_value("zona").run()
    assert "Aucune conversation ne contient" in shown(test)
    test.text_input(key="history_search").set_value("").run()

    test.button(key=f"delete_conv_{b}").click().run()
    assert len(services.history.list(1)) == 2  # rien avant la confirmation
    test.button(key="confirm_delete").click().run()
    assert [c.id for c in services.history.list(1)] == [a]
    test.button(key="delete_all").click().run()
    test.button(key="confirm_delete_all").click().run()
    assert not test.exception and services.history.list(1) == [] and "Aucune conversation" in shown(test)
    assert services.history.owns(2, other)


def test_deleting_the_open_conversation_clears_it_and_drops_the_running_answer(app):
    make, services = app
    test = make()
    ask(test, "Quelle cible ?")
    number = test.session_state["conversation"]
    release, normal = threading.Event(), services.agent.run

    def slow(*args):
        for event in normal(*args):
            yield event
        release.wait(10)

    services.agent.run = slow
    test.chat_input[0].set_value("Et ensuite ?").run()
    running = test.session_state["turns"][1]
    go(test, "historique")
    test.button(key=f"delete_conv_{number}").click().run()
    test.button(key="confirm_delete").click().run()
    assert test.session_state["turns"] == [] and test.session_state["conversation"] is None
    release.set()
    for _ in range(100):
        if not running.running:
            break
        time.sleep(0.05)
    assert services.history.list(1) == []


def test_conversation_deleted_in_another_tab_starts_a_new_one(app):
    make, services = app
    test = make()
    ask(test, "Quelle cible ?")
    services.history.delete_all(1)
    ask(test, "Et ensuite ?")
    [c] = services.history.list(1)
    assert c.title == "Et ensuite ?" and test.session_state["conversation"] == c.id
