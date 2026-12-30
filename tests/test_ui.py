"""Interface : parcours principaux avec de faux services, sans réseau."""
import sys
import time
import types
from pathlib import Path

import pytest
from PIL import Image
import streamlit as st
from streamlit.testing.v1 import AppTest

from docagent.accounts import Accounts, User
from docagent.history import History
from docagent.owners import Owners
from docagent.schemas import AgentEvent, DocumentInfo, PageElement, PageReading, PageRecord, Source
from docagent.ui import jobs, text
from docagent.ui.viewer import shown_sources
from docagent.web.cookies import GUEST_COOKIE, SESSION_COOKIE

APP = str(Path(__file__).resolve().parents[1] / "interface.py")


class FakeLibrary:
    def __init__(self, image: Path, documents):
        self.image, self.docs = image, documents
        self.resumed = []
        self.corpus, self.missing = types.SimpleNamespace(documents=[]), []

    def missing_corpus(self):
        return self.missing

    def add_corpus(self):
        self.missing = []

    def documents(self):
        return self.docs

    def page(self, doc_id, page):
        reading = PageReading(summary="Résumé lu", elements=[PageElement(kind="tableau", title="Cibles", content="|A|\n|-|")])
        return PageRecord(doc_id=doc_id, doc_name="Guide.pdf", page=page, image_path=str(self.image), reading=reading)

    def resume(self, doc_id):
        self.resumed.append(doc_id)

    def remove(self, doc_id):
        self.docs = [d for d in self.docs if d.id != doc_id]


class FakeAgent:
    def __init__(self, image: Path):
        self.image, self.asked = image, []

    def run(self, question, history, doc_ids, mode, model=""):
        self.asked.append((question, len(history), mode))
        if question == "panne":
            yield AgentEvent(type="error", data={"message": "Service saturé"})
            return
        source = Source(n=1, doc_id="d1", doc_name="Guide.pdf", page=2, image_path=str(self.image))
        yield AgentEvent(type="plan", data={"queries": ["cible"], "scope": "document"})
        yield AgentEvent(type="sources", data={"sources": [source.model_dump()]})
        yield AgentEvent(type="token", data={"text": "Brouillon"})
        yield AgentEvent(type="verify", data={"ok": False, "problem": "chiffre absent"})
        yield AgentEvent(type="revise")
        yield AgentEvent(type="token", data={"text": f"Réponse {mode} [S1]."})
        yield AgentEvent(type="done", data={"seconds": 1.5, "calls": 3})


@pytest.fixture
def app(tmp_path, monkeypatch):
    image = tmp_path / "page.jpg"
    Image.new("RGB", (40, 56), "white").save(image)

    made, cookies = [], {}
    # Le navigateur : les tests changent ses cookies, comme le fait le serveur.
    monkeypatch.setattr(type(st.context), "cookies", property(lambda _: cookies))
    monkeypatch.setattr(type(st.context), "headers", property(lambda _: {"User-Agent": "Firefox"}))

    def make(documents=None, ready=True):
        if documents is None:
            documents = [DocumentInfo(id="d1", name="Guide.pdf", status="pret", pages=3, pages_done=3, pages_read=3)]
        services = types.SimpleNamespace(llm=types.SimpleNamespace(ready=ready, models=[], failures={}), agent=FakeAgent(image),
                                         library=FakeLibrary(image, documents),
                                         accounts=Accounts(tmp_path / "docagent.db"), history=History(tmp_path / "docagent.db"),
                                         settings=types.SimpleNamespace(google_client_id=""))
        services.owners = Owners(tmp_path / "docagent.db", services.accounts, services.library)
        module = types.ModuleType("docagent.services")
        module.get_services = lambda: services
        monkeypatch.setitem(sys.modules, "docagent.services", module)
        monkeypatch.setattr("docagent.ui.shell.services_module", module)
        test = AppTest.from_file(APP, default_timeout=20)
        user = services.accounts.create("Lina", f"lina{len(made)}@exemple.test", "motdepasse")
        cookies[SESSION_COOKIE] = services.accounts.open_session(user, "Firefox")
        services.cookies = cookies
        made.append(test)
        return test.run(), services

    return make


def settle(test, key):
    for _ in range(50):
        if not any(turn.running for turn in test.session_state[key]):
            return test.run()
        time.sleep(0.05)
    raise AssertionError("la réponse ne se termine pas")


def shown(test):
    return "\n".join(m.value for m in test.markdown)


def test_question_shows_corrected_answer_and_opens_cited_page(app):
    test, services = app()
    test.chat_input[0].set_value("Quelle cible ?").run()
    settle(test, "turns")
    assert not test.exception
    turn = test.session_state["turns"][0]
    assert f"[p.\u00a02](#source-{turn.id}-1)" in shown(test)
    assert "Brouillon" not in shown(test)
    assert test.session_state["view"] == {"doc": "d1", "page": 2}
    assert test.number_input[0].value == 2

    test.chat_input[0].set_value("Et ensuite ?").run()
    settle(test, "turns")
    assert services.agent.asked[1][1] == 2  # la question suivante reçoit l'échange précédent


def visitor(app):
    _, services = app()
    services.cookies.clear()
    services.cookies[GUEST_COOKIE] = "visiteur"
    return AppTest.from_file(APP, default_timeout=20).run(), services


def links(test):
    return "\n".join(h.proto.body for h in test.get("html"))


def test_visitor_asks_three_questions_then_must_sign_in(app):
    test, services = visitor(app)
    for question in ("Un ?", "panne", "Deux ?", "Trois ?"):
        test.chat_input[0].set_value(question).run()
        settle(test, "turns")
    assert not test.exception and not test.chat_input  # la panne n'a pas été comptée
    assert "Vous avez posé vos 3 questions" in shown(test)
    assert 'href="/login"' in links(test) and 'href="/signup"' in links(test)
    assert [(c.title, c.questions) for c in services.history.list(test.session_state["user"].id)] == [("Un ?", 4)]
    assert not AppTest.from_file(APP, default_timeout=20).run().chat_input  # recharger la page ne redonne rien


def test_visitor_cannot_ask_from_a_second_tab_after_the_limit(app):
    test, services = visitor(app)
    for _ in range(3):
        services.accounts.use_guest_question("visiteur")
    test.chat_input[0].set_value("Quatre ?").run()
    assert services.agent.asked == [] and not test.exception


def test_visitor_without_cookie_cannot_ask(app):
    test, services = visitor(app)
    services.cookies.clear()
    test.chat_input[0].set_value("Un ?").run()
    assert services.agent.asked == [] and not test.exception


@pytest.mark.parametrize("path", ["/documents", "/history", "/compare"])
def test_member_pages_only_invite_the_visitor_to_sign_in(app, path):
    """Le menu de l'application change de page sans repasser par le serveur : la vue vérifie aussi."""
    entered = []

    def page(path, entered):
        import streamlit as st
        from docagent.ui import account, shell
        account.current_user(shell.load_services())
        account.members_only(lambda: entered.append(1), "Titre", "Raison", path)()

    _, services = visitor(app)
    test = AppTest.from_function(page, args=(path, entered), default_timeout=20).run()
    assert not test.exception and not entered and f'href="/login?next={path}"' in links(test)


def test_conversation_opens_only_for_its_owner(app):
    test, services = app()
    owner = test.session_state["user"]
    number = services.history.save(owner.id, None, jobs.Turn("Secret ?", text="Oui", status="termine"))

    def reopen(value):
        page = AppTest.from_function(_questions_page, default_timeout=20)
        page.query_params["conversation"] = value
        page.run()
        assert not page.exception
        return "Secret" in shown(page)

    assert reopen(str(number)) and not reopen("9" * 40) and not reopen("-1") and not reopen("abc")
    other = services.accounts.create("Max", "max@exemple.test", "motdepasse")
    services.cookies[SESSION_COOKIE] = services.accounts.open_session(other, "Firefox")
    assert not reopen(str(number))
    del services.cookies[SESSION_COOKIE]
    assert not reopen(str(number))


def test_sign_out_clears_every_open_tab(app):
    test, services = app()
    test.chat_input[0].set_value("Secret ?").run()
    settle(test, "turns")
    token = services.cookies[SESSION_COOKIE]
    test.session_state["other"] = "x"
    tab = AppTest.from_file(APP, default_timeout=20).run()
    tab.button(key="sign_out").click().run()
    assert services.accounts.session_user(token, "Firefox") is None
    test.run()
    assert not test.exception and "Secret" not in shown(test) and "other" not in test.session_state
    assert test.session_state["user"].provider == "guest"


def test_fragment_stops_when_the_session_is_closed(app, monkeypatch):
    """Un fragment se réaffiche seul, sans repasser par interface.py."""
    test, services = app()
    services.accounts.close_session(services.cookies[SESSION_COOKIE])
    page = AppTest.from_function(_checked_page, default_timeout=20)
    page.session_state["user"] = test.session_state["user"]
    restarted = []

    def rerun():
        restarted.append(1)
        st.stop()

    monkeypatch.setattr(st, "rerun", rerun)
    page.run()
    assert restarted and "Contenu" not in shown(page)


def _questions_page():
    from docagent.ui import account, questions, shell
    account.current_user(shell.load_services())
    questions.render()


def _checked_page():
    import streamlit as st
    from docagent.ui import shell
    shell.check_session()
    st.markdown("Contenu")


def test_long_question_is_cut(app):
    from docagent.ui.questions import MAX_QUESTION
    test, services = app()
    test.chat_input[0].set_value("a" * (MAX_QUESTION + 50)).run()
    settle(test, "turns")
    assert len(services.agent.asked[0][0]) == MAX_QUESTION


def test_viewer_moves_between_pages(app):
    test, _ = app()
    assert test.button(key="previous").disabled
    test.button(key="next").click().run()
    test.button(key="next").click().run()
    assert test.number_input[0].value == 3 and test.button(key="next").disabled


def test_error_is_displayed(app):
    test, _ = app()
    test.chat_input[0].set_value("panne").run()
    settle(test, "turns")
    assert "Service saturé" in test.error[0].value


def test_missing_key_and_empty_library_block_questions(app):
    test, _ = app(ready=False)
    assert "OPENROUTER_API_KEY" in test.warning[0].value and test.chat_input[0].disabled
    test, _ = app(documents=[])
    assert not test.exception and test.chat_input[0].disabled
    assert "Aucun document" in shown(test)


def documents_view(services, user=None):
    """Vue Documents, par défaut pour l'administrateur (le premier compte créé)."""
    page = AppTest.from_function(_documents_page, default_timeout=20)
    user = user or User(services.accounts.administrator(), "Lina", "lina0@exemple.test", "local")
    services.cookies[SESSION_COOKIE] = services.accounts.open_session(user, "Firefox")
    page.session_state["user"] = user
    return page.run()


def test_documents_view_resumes_and_removes(app):
    docs = [DocumentInfo(id="d1", name="Guide *2024*.pdf", status="incomplet", pages=3, pages_done=3, pages_read=1)]
    _, services = app(documents=docs)
    page = documents_view(services)
    assert not page.exception
    assert r"Guide \*2024\*" in shown(page) and "2\u00a0pages à relire" in shown(page)
    page.button(key="resume_d1").click().run()
    assert services.library.resumed == ["d1"]
    page.button(key="remove_d1").click().run()
    next(b for b in page.button if b.label == "Supprimer" and b.key is None).click().run()
    assert services.library.docs == [] and not page.exception


def test_documents_view_hides_what_the_user_cannot_do(app):
    docs = [DocumentInfo(id="d1", name="Guide.pdf", status="incomplet", pages=3, pages_done=3, pages_read=1)]
    _, services = app(documents=docs)
    page = documents_view(services, services.accounts.create("Léa", "lea@exemple.test", "motdepasse"))
    assert not page.exception
    assert {b.key for b in page.button} == {"resume_d1", "open_d1"}


def test_all_incomplete_documents_can_be_resumed_at_once(app):
    docs = [DocumentInfo(id=i, name=f"{i}.pdf", status=s, pages=n, pages_done=n)
            for i, s, n in (("long", "incomplet", 9), ("court", "incomplet", 2), ("lu", "pret", 1))]
    _, services = app(documents=docs)
    page = documents_view(services)
    next(b for b in page.button if b.label == "Reprendre les 2 documents incomplets").click().run()
    assert services.library.resumed == ["court", "long"]


HAS = dict(title="Diabète – synthèse", year="2024", publisher="Haute Autorité de santé (HAS)", date="30 mai 2024",
           url="https://exemple.test/a.pdf", reference_from="corpus")


def test_viewer_shows_source_date_and_old_document_note(app):
    doc = DocumentInfo(id="d1", name="a.pdf", status="pret", pages=2, pages_done=1, pages_read=1, skip_pages=[1],
                       note="Document ancien : les seuils ont évolué", **HAS)
    test, _ = app(documents=[doc])
    captions = "\n".join(c.value for c in test.caption)
    assert "Haute Autorité de santé (HAS), validé le 30 mai 2024. [Document original](https://exemple.test/a.pdf)" in captions
    assert "les seuils ont évolué" in captions and "sans contenu médical" in captions


def test_added_document_shows_its_own_source_and_asks_to_check_it(app):
    doc = DocumentInfo(id="d1", name="a.pdf", status="pret", pages=2, pages_done=2, pages_read=2, title="Vaccination",
                       publisher="Santé publique", date="mars 2025", reference_from="lecture")
    test, _ = app(documents=[doc])
    captions = [c.value for c in test.caption]
    assert "Santé publique, mars 2025" in captions and any("à vérifier" in c for c in captions)


def test_source_can_be_edited_from_the_documents_view(app):
    doc = DocumentInfo(id="d1", name="a.pdf", status="pret", pages=2, publisher="Santé publique")
    _, services = app(documents=[doc])
    page = documents_view(services)
    page.button(key="reference_d1").click().run()
    assert not page.exception and page.text_input[1].value == "Santé publique"


def test_link_with_parentheses_stays_in_the_markdown_link():
    assert text.safe_url("https://a.test/x_(1).pdf") == "https://a.test/x_%281%29.pdf"


def test_documents_view_offers_missing_corpus(app):
    _, services = app(documents=[])
    services.library.missing = [types.SimpleNamespace(pages_to_read=6), types.SimpleNamespace(pages_to_read=2)]
    page = documents_view(services)
    button = next(b for b in page.button if b.label == "Ajouter les 2 documents d'exemple")
    assert "8\u00a0pages à lire" in page.caption[0].value
    button.click().run()
    assert services.library.missing == [] and not page.exception


def test_short_title_puts_the_document_type_first():
    assert text.short_title("Parcours de soins – guide (2025)") == "Guide (2025), parcours de soins"
    assert text.short_title("Note de service") == "Note de service"


def _documents_page():
    from docagent.ui import documents
    documents.render()


def _compare_page():
    from docagent.ui import compare
    compare.render()


def test_comparison_runs_both_modes(app):
    _, services = app()
    page = AppTest.from_function(_compare_page, default_timeout=20).run()
    page.text_input[0].set_value("Quelle cible ?")
    page.button[0].click().run()
    settle(page, "compare")
    assert [mode for _, _, mode in services.agent.asked] == ["texte", "multimodal"]
    assert "Réponse texte" in shown(page) and "Réponse multimodal" in shown(page)
    assert "1,5\u00a0s, 3\u00a0appels aux modèles" in shown(page)


def _source(n, page):
    return Source(n=n, doc_id="d", doc_name="Guide.pdf", page=page, image_path="")


def test_citations_become_page_links():
    sources = [_source(1, 14), _source(2, 22)]
    out = text.link_citations("Vrai [S1, S2]. Faux [S7].", sources, turn_id=5)
    assert out == "Vrai [p.\u00a014](#source-5-1) [p.\u00a022](#source-5-2). Faux (source introuvable)."
    assert text.link_citations("Début [S", sources, 5, streaming=True) == "Début "
    assert text.cited_numbers("[S2] puis [S1; S2]") == [2, 1]


def test_model_text_cannot_load_images_or_use_directives():
    assert text.model_text("![x](http://exemple.test/a.png) :red[a] $5") == r"x \:red[a] \$5"


def test_sources_list_keeps_cited_pages_once():
    turn = jobs.Turn("q", text="a [S2] b [S3]", sources=[_source(1, 1), _source(2, 4), _source(3, 4)])
    assert [s.page for s in shown_sources(turn)] == [4]


def test_agent_failure_does_not_leave_the_turn_running():
    class Broken:
        def run(self, *args):
            raise RuntimeError("coupure")
            yield

    turn = jobs.Turn("q")
    jobs.start(Broken(), [turn]).join(5)
    assert turn.status == "erreur" and turn.error == "coupure"
