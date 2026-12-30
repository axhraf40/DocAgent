import json
import threading
from contextlib import contextmanager
from types import SimpleNamespace

import httpx
import pytest

from docagent import prompts
from docagent.agent import Agent, graph_mermaid
from docagent.config import Settings
from docagent.llm import LLMClient, LLMError, parse_json
from docagent.schemas import Message, PageHit, TextHit


class ScriptedLLM:
    """Rejoue des réponses dans l'ordre et garde les messages reçus."""

    def __init__(self, json_replies=(), answers=()):
        self.json_replies, self.answers = list(json_replies), list(answers)
        self.json_seen, self.stream_seen, self.calls = [], [], 0
        self.last_model, self.writers = "ecrivain", []

    @contextmanager
    def prefer(self, model):
        yield []

    def second_opinion(self, messages, writer):
        self.writers.append(writer)
        return self.chat_json(messages), "relecteur"

    def chat_json(self, messages, max_tokens=3000):
        self.calls += 1
        self.json_seen.append(messages)
        reply = self.json_replies.pop(0)
        if isinstance(reply, Exception):
            raise reply
        return parse_json(reply) if isinstance(reply, str) else reply

    def stream(self, messages, temperature=0.1):
        self.calls += 1
        self.stream_seen.append(messages)
        answer = self.answers.pop(0)
        if isinstance(answer, Exception):
            raise answer
        yield from answer.split(" ")


class FakeStore:
    def __init__(self, pages=None, passages=()):
        self.pages, self.passages, self.queries = pages or {}, list(passages), []

    def search_pages(self, query, limit, doc_ids=None):
        self.queries.append((query, limit, doc_ids))
        return self.pages.get(query, [])[:limit]

    def search_text(self, query, limit, doc_ids=None):
        self.queries.append((query, limit, doc_ids))
        return self.passages[:limit]


@pytest.fixture
def page(tmp_path):
    def make(n):
        image = tmp_path / f"{n}.jpg"
        image.write_bytes(b"\xff\xd8page%d" % n)
        return PageHit(doc_id="d", doc_name="HAS.pdf", page=n, image_path=str(image), text=f"texte {n}",
                       visual_text="| HbA1c | 7 % |", kinds=["tableau"])
    return make


def run(llm, store, question="Quelle cible d'HbA1c ?", settings=None, **kw):
    settings = settings or Settings(_env_file=None)
    return list(Agent(settings, llm, store).run(question, kw.pop("history", []), **kw))


def kinds(events):
    return [e.type for e in events if e.type != "token"]


def text(events):
    out = ""
    for e in events:
        out = "" if e.type == "revise" else out + e.data.get("text", "")
    return out


def images(messages):
    return [p for m in messages if isinstance(m["content"], list) for p in m["content"] if p["type"] == "image_url"]


PLAN = {"portee": "document", "requetes": ["cible HbA1c"]}
OK = {"correct": True, "probleme": ""}


def review(useful, enough=True, queries=()):
    return {"utiles": useful, "suffisant": enough, "manque": "" if enough else "le sujet âgé",
            "requetes": list(queries)}


def test_a_stored_reading_is_used_only_when_the_image_is_missing(page, tmp_path):
    for hit, expected in ((page(1), False), (page(1).model_copy(update={"image_path": str(tmp_path / "absente.jpg")}), True)):
        llm = ScriptedLLM([PLAN, review([1]), OK], ["Cible 7% [S1]"])
        run(llm, FakeStore({"cible HbA1c": [hit]}))
        assert ("| HbA1c | 7 % |" in str(llm.stream_seen[0][-1])) is expected


def test_another_model_checks_the_answer(page):
    llm = ScriptedLLM([PLAN, review([2]), OK], ["Cible 7% [S1]"])
    events = run(llm, FakeStore({"cible HbA1c": [page(1), page(2)]}), doc_ids=["d"])
    assert llm.writers == ["ecrivain"] and events[-2].data == {"ok": True, "problem": "", "checker": "relecteur"}


def test_images_reach_review_answer_and_check(page):
    llm = ScriptedLLM([PLAN, review([2]), OK], ["Cible 7% [S1]"])
    store = FakeStore({"cible HbA1c": [page(1), page(2)]})
    events = run(llm, store, doc_ids=["d"])
    assert kinds(events) == ["plan", "search", "review", "sources", "verify", "done"]
    assert store.queries == [("cible HbA1c", 4, ["d"])]
    assert [s["page"] for e in events if e.type == "sources" for s in e.data["sources"]] == [2]
    assert len(images(llm.json_seen[1])) == 2
    assert len(images(llm.stream_seen[0])) == 1
    assert len(images(llm.json_seen[2])) == 1
    assert events[-1].data["calls"] == 4


def test_searches_again_when_something_is_missing(page):
    llm = ScriptedLLM([PLAN, review([1], False, ["HbA1c sujet âgé"]), review([1]), OK], ["a [S1] b [S2]"])
    store = FakeStore({"cible HbA1c": [page(1)], "HbA1c sujet âgé": [page(1), page(5)]})
    events = run(llm, store)
    assert kinds(events) == ["plan", "search", "review", "search", "review", "sources", "verify", "done"]
    assert [s["page"] for e in events if e.type == "sources" for s in e.data["sources"]] == [1, 5]
    assert len(images(llm.json_seen[2])) == 1  # la page 1 n'est pas examinée deux fois


def test_search_rounds_are_bounded(page):
    reviews = [review([], False, [f"q{i}"]) for i in range(1, 4)]
    llm = ScriptedLLM([PLAN, *reviews])
    store = FakeStore({"cible HbA1c": [page(1)], "q1": [page(2)], "q2": [page(3)], "q3": [page(4)]})
    events = run(llm, store)
    assert kinds(events).count("search") == 3
    assert text(events) == prompts.NOT_FOUND


def test_wrong_answer_is_corrected_once(page):
    llm = ScriptedLLM([PLAN, review([1]), {"correct": False, "probleme": "La page dit 7 %."}],
                      ["Cible 8% [S1]", "Cible 7% [S1]"])
    events = run(llm, FakeStore({"cible HbA1c": [page(1)]}))
    assert kinds(events) == ["plan", "search", "review", "sources", "verify", "revise", "done"]
    assert text(events) == "Cible7%[S1]"
    assert "La page dit 7 %." in llm.stream_seen[1][-1]["content"]


def test_failed_correction_keeps_first_answer(page):
    llm = ScriptedLLM([PLAN, review([1]), {"correct": False, "probleme": "x"}], ["Cible [S1]", LLMError("panne")])
    events = run(llm, FakeStore({"cible HbA1c": [page(1)]}))
    assert "revise" not in kinds(events)
    assert kinds(events)[-2:] == ["error", "done"]
    assert text(events) == "Cible[S1]"


def test_unknown_citation_is_caught_without_the_model(page):
    llm = ScriptedLLM([PLAN, review([1])], ["Cible [S7]", "Cible [S1]"])
    events = run(llm, FakeStore({"cible HbA1c": [page(1)]}))
    assert "[S7]" in next(e for e in events if e.type == "verify").data["problem"]
    assert text(events) == "Cible[S1]"


def test_unreadable_json_does_not_stop_the_agent(page):
    question = "Quelle cible d'HbA1c ?"
    llm = ScriptedLLM(["pas de json", '{"utiles": "toutes"}', "?"], ["Cible 7% [S1]"])
    events = run(llm, FakeStore({question: [page(1), page(2)]}), question)
    assert kinds(events) == ["plan", "search", "review", "sources", "verify", "done"]
    assert events[-2].data["ok"] is None  # sans verdict, la réponse est dite non vérifiée
    assert events[0].data["queries"] == [question]


def test_out_of_scope_is_declined_without_search():
    store = FakeStore()
    events = run(ScriptedLLM([{"portee": "hors_sujet", "requetes": []}]), store, "Qui a gagné le match ?")
    assert kinds(events) == ["plan", "sources", "done"]
    assert text(events) == prompts.OUT_OF_SCOPE and store.queries == []


def test_out_of_scope_is_answered_when_a_tool_replied():
    llm, store = ScriptedLLM([{"portee": "hors_sujet", "requetes": []}, OK], ["Image."]), FakeStore()
    events = list(Agent(Settings(_env_file=None), llm, store, lambda ids: []).run("Dessine un paysage", tools="Résultat de canva"))
    assert text(events) == "Image." and store.queries == []
    assert "Résultat de canva" in str(llm.stream_seen[0])


def test_planner_knows_the_documents_and_their_language():
    llm = ScriptedLLM([{"portee": "hors_sujet", "requetes": []}])
    agent = Agent(Settings(_env_file=None), llm, FakeStore(), lambda ids: ["Asthma guide (anglais)"] * 45)
    list(agent.run("Quel traitement ?"))
    prompt = llm.json_seen[0][0]["content"]
    assert "- Asthma guide (anglais)" in prompt and "- et 5 autres" in prompt


def test_patient_case_adds_the_no_diagnosis_rule(page):
    llm = ScriptedLLM([{**PLAN, "portee": "cas_patient"}, review([1]), OK], ["x [S1]"])
    run(llm, FakeStore({"cible HbA1c": [page(1)]}))
    assert prompts.ANSWER_CASE in llm.stream_seen[0][0]["content"]


def test_text_mode_is_one_pass_without_images():
    llm = ScriptedLLM(answers=["Cible 7% [S1]"])
    store = FakeStore(passages=[TextHit(doc_id="d", doc_name="HAS.pdf", page=3, text="cible 7 %")])
    events = run(llm, store, mode="texte")
    assert kinds(events) == ["search", "sources", "done"]
    assert store.queries[0][0] == "Quelle cible d'HbA1c ?"
    assert images(llm.stream_seen[0]) == [] and llm.json_seen == []


def test_errors_become_events(page):
    events = run(ScriptedLLM([LLMError("Aucune clé API.")]), FakeStore())
    assert [(e.type, e.data.get("message")) for e in events[:-1]] == [("error", "Aucune clé API.")]
    events = run(ScriptedLLM([KeyError("bug")]), FakeStore())
    assert kinds(events) == ["error", "done"] and "bug" not in events[0].data["message"]


def test_history_loses_old_source_numbers(page):
    llm = ScriptedLLM([PLAN, review([1]), OK], ["x [S1]"])
    history = [Message(role="user", content="Et la metformine ?"), Message(role="assistant", content="Oui [S3]")]
    run(llm, FakeStore({"cible HbA1c": [page(1)]}), history=history)
    assert "metformine" in llm.json_seen[0][0]["content"]
    assert [m["content"] for m in llm.stream_seen[0][1:3]] == ["Et la metformine ?", "Oui "]


def test_missing_image_file(page, tmp_path):
    lost = page(1).model_copy(update={"image_path": str(tmp_path / "absente.jpg")})
    llm = ScriptedLLM([PLAN, review([1]), OK], ["x [S1]"])
    assert "error" not in kinds(run(llm, FakeStore({"cible HbA1c": [lost]})))


def test_tokens_arrive_one_by_one(page):
    sent = []

    class Slow(ScriptedLLM):
        def stream(self, messages, temperature=0.1):
            for piece in ("a", "b", "c"):
                sent.append(piece)
                yield piece
                gate.wait(5)
                gate.clear()

    gate = threading.Event()
    events = Agent(Settings(_env_file=None), Slow([PLAN, review([1]), OK]),
                   FakeStore({"cible HbA1c": [page(1)]})).run("q", [])
    first = next(e for e in events if e.type == "token")
    assert first.data["text"] == "a" and sent == ["a"]
    gate.set()
    for e in events:
        gate.set()


def test_graph_can_be_drawn():
    drawing = graph_mermaid()
    assert "examiner" in drawing and "verifier" in drawing


def test_grouped_citations_are_understood(page):
    store = {"cible HbA1c": [page(1), page(2), page(3)]}
    llm = ScriptedLLM([PLAN, review([1, 2, 3]), OK], ["Cible [S1,S3]"])
    run(llm, FakeStore(store))
    assert len(images(llm.json_seen[2])) == 2  # les deux pages citées sont contrôlées
    events = run(ScriptedLLM([PLAN, review([1])], ["Cible [S1;S9]", "Cible [S1]"]), FakeStore(store))
    assert "[S9]" in next(e for e in events if e.type == "verify").data["problem"]


def test_correction_cut_halfway_keeps_first_answer(page):
    class Cut(ScriptedLLM):
        def stream(self, messages, temperature=0.1):
            yield "nouvelle" if self.stream_seen else "Cible [S1]"
            self.stream_seen.append(messages)
            if len(self.stream_seen) == 2:
                raise LLMError("coupure")

    events = run(Cut([PLAN, review([1]), {"correct": False, "probleme": "x"}]), FakeStore({"cible HbA1c": [page(1)]}))
    assert text(events) == "Cible [S1]" and kinds(events)[-2:] == ["error", "done"]


def test_chosen_model_is_kept_for_every_step_and_reported(page):
    """Vrai LLMClient, faux service : LangGraph peut exécuter les étapes dans d'autres fils."""
    llm = LLMClient(Settings(_env_file=None, openrouter_api_key="cle", vision_models="a,b,c"), retry_delay=0)
    replies = iter([PLAN, review([1]), "Cible 7% [S1]", OK])
    asked, elsewhere = [], []

    def create(model, stream=False, **request):
        asked.append(model)
        # Une indexation appelle les modèles au même moment, dans son propre fil.
        thread = threading.Thread(target=lambda: elsewhere.append(([*llm.used], next(iter(llm.models)))))
        thread.start()
        thread.join()
        if model == "b" and stream:
            raise LimitReached()
        reply = next(replies)
        reply = reply if isinstance(reply, str) else json.dumps(reply)
        return [_chunk(reply)] if stream else _chunk(reply)

    llm._create = create
    events = run(llm, FakeStore({"cible HbA1c": [page(1)]}), model="b")
    # b est occupé pendant la rédaction : a écrit, et c vérifie, ni auteur ni en panne
    assert asked == ["b", "b", "b", "a", "c"]
    assert events[-1].type == "done" and events[-1].data["models"] == ["b", "a"]
    assert elsewhere == [([], "a")] * 5 and llm.used == []


def test_done_event_reports_models_even_after_an_error():
    llm = LLMClient(Settings(_env_file=None, openrouter_api_key=""), retry_delay=0)
    events = run(llm, FakeStore())
    assert kinds(events) == ["error", "done"] and events[-1].data["models"] == []


class LimitReached(httpx.HTTPError):
    def __init__(self):
        super().__init__("limite")


def _chunk(text):
    part = SimpleNamespace(content=text)
    return SimpleNamespace(choices=[SimpleNamespace(message=part, delta=part)])


NOTE = "L'outil canva · generate-image a créé une image. Elle est affichée sous cette réponse et ne vient pas de vos documents."


@pytest.mark.parametrize("scope", ["outil", "hors_sujet"])
def test_an_image_made_by_a_tool_is_announced_without_searching(scope):
    llm, store = ScriptedLLM([{"portee": scope, "requetes": []}]), FakeStore()
    events = run(llm, store, "Génère une image de chat", tools="résultat", note=NOTE)
    assert text(events) == NOTE
    assert kinds(events) == ["plan", "sources", "done"] and events[0].data["scope"] == "outil"
    assert llm.calls == 1 and not store.queries
    assert NOTE in llm.json_seen[0][0]["content"]


def test_a_health_question_with_an_image_still_comes_from_the_documents(page):
    llm = ScriptedLLM([PLAN, review([1]), OK], ["Cible 7% [S1]"])
    events = run(llm, FakeStore({"cible HbA1c": [page(1)]}), tools="résultat", note=NOTE)
    rules = llm.stream_seen[0][0]["content"]
    assert NOTE in rules and "d'elles seules" in rules and "n'en tire aucun fait" in rules
    assert NOTE in str(llm.json_seen[-1]) and "verify" in kinds(events)


def test_a_model_cannot_choose_the_tool_path_without_a_tool():
    llm, store = ScriptedLLM([{"portee": "outil", "requetes": []}]), FakeStore()
    events = run(llm, store)
    assert events[0].data["scope"] == "document" and store.queries
    assert text(events) == prompts.NOT_FOUND
