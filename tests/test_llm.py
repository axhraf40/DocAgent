"""LLMClient face à un petit serveur HTTP au format OpenAI."""
import json
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import httpx
import pytest
from openai import APITimeoutError

from docagent.config import Settings
from docagent.llm import FormatError, LLMClient, LLMError, parse_json, reader, same_model

PNG = b"\x89PNG\r\n\x1a\n"


def completion(text):
    return 200, {"id": "x", "object": "chat.completion", "created": 0, "model": "m",
                 "choices": [{"index": 0, "finish_reason": "stop", "message": {"role": "assistant", "content": text}}]}


def failure(status):
    return status, {"error": {"message": "non", "code": status}}


@pytest.fixture
def api():
    """api.reply(path, body) -> (statut, corps JSON ou texte SSE) ; api.seen garde les requêtes."""

    class Handler(BaseHTTPRequestHandler):
        def do_POST(self):
            body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
            server.seen.append((self.path, body))
            status, reply = server.reply(self.path, body)
            sse = isinstance(reply, str)
            data = (reply if sse else json.dumps(reply)).encode()
            self.send_response(status)
            self.send_header("Content-Type", "text/event-stream" if sse else "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def log_message(self, *args):
            pass

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.seen = []
    threading.Thread(target=server.serve_forever, daemon=True).start()
    yield server
    server.shutdown()
    server.server_close()


def client(api, **kw):
    values = {"openrouter_api_key": "cle", "vision_models": "premier,second", "embedding_model": "emb",
              "openrouter_base_url": f"http://127.0.0.1:{api.server_port}/v1", **kw}
    return LLMClient(Settings(_env_file=None, **values), retry_delay=0)


ASK = [{"role": "user", "content": "bonjour"}]


@pytest.mark.parametrize("status", [404, 402, 429, 500])
def test_falls_back_to_second_model(api, status):
    api.reply = lambda path, body: failure(status) if body["model"] == "premier" else completion("ok")
    llm = client(api)
    assert llm.chat(ASK) == "ok"
    assert llm.last_model == "second"


def test_empty_reply_falls_back(api):
    api.reply = lambda path, body: completion("" if body["model"] == "premier" else "ok")
    assert client(api).chat(ASK) == "ok"


def test_retries_same_model_on_429(api):
    api.reply = lambda path, body: failure(429) if len(api.seen) < 3 else completion("ok")
    llm = client(api)
    assert llm.chat(ASK) == "ok"
    assert [b["model"] for _, b in api.seen] == ["premier"] * 3
    assert llm.calls == 3


def test_bad_key_stops_at_once(api):
    api.reply = lambda path, body: failure(401)
    with pytest.raises(LLMError, match="clé API est refusée"):
        client(api).chat(ASK)
    assert len(api.seen) == 1


def test_all_models_limited(api):
    api.reply = lambda path, body: failure(429)
    with pytest.raises(LLMError, match="limite d'utilisation"):
        client(api).chat(ASK)


def test_missing_key_makes_no_call(api):
    with pytest.raises(LLMError, match="Aucune clé API"):
        client(api, openrouter_api_key="").chat(ASK)
    assert api.seen == []


def sse(*pieces):
    chunk = {"id": "x", "object": "chat.completion.chunk", "created": 0, "model": "m"}
    lines = [json.dumps({**chunk, "choices": [{"index": 0, "delta": {"content": p}}]}) for p in pieces]
    return "".join(f"data: {line}\n\n" for line in lines)


def test_stream_with_fallback(api):
    api.reply = lambda path, body: failure(429) if body["model"] == "premier" else (
        200, sse("", "bon", "jour") + "data: [DONE]\n\n")
    assert list(client(api).stream(ASK)) == ["bon", "jour"]


def test_stream_interrupted_is_reported(api):
    api.reply = lambda path, body: (200, sse("bon") + 'data: {"error": {"message": "coupure", "code": 502}}\n\n')
    pieces = client(api).stream(ASK)
    assert next(pieces) == "bon"
    with pytest.raises(LLMError, match="interrompue"):
        list(pieces)


def test_embeds_image_and_text(api, tmp_path):
    image = tmp_path / "page.png"
    image.write_bytes(PNG)
    api.reply = lambda path, body: (200, {"object": "list", "model": "emb", "data": [
        {"object": "embedding", "index": i, "embedding": [float(i), 1.0]}
        for i in reversed(range(len(body["input"])))]})
    llm = client(api)

    assert llm.embed_image(image) == [0.0, 1.0]
    path, body = api.seen[-1]
    assert path == "/v1/embeddings"
    assert (body["model"], body["dimensions"], body["encoding_format"]) == ("emb", 768, "float")
    part = body["input"][0]["content"][0]
    assert part["type"] == "image_url"
    assert part["image_url"]["url"].startswith("data:image/png;base64,")

    assert [v[0] for v in llm.embed_texts([f"t{i}" for i in range(33)])] == [float(i) for i in range(32)] + [0.0]
    llm.embed_query("metformine")
    assert api.seen[-1][1]["input"][0]["content"][0]["text"].endswith("query: metformine")


@pytest.mark.parametrize("reply", [failure(400), (200, {"object": "list", "data": []})])
def test_embedding_failure_is_readable(api, reply):
    api.reply = lambda path, body: reply
    with pytest.raises(LLMError):
        client(api).embed_query("x")


def test_parse_json():
    assert parse_json('Voici {ceci} :\n```json\n{"a": {"b": 1}}\n``` fin') == {"a": {"b": 1}}
    with pytest.raises(FormatError):
        parse_json("aucun objet")


def test_thoughts_are_removed(api):
    api.reply = lambda path, body: completion('<think>{"a": 0}</think>{"a": 1}')
    assert client(api).chat_json(ASK) == {"a": 1}


def test_reasoning_is_limited_only_on_openrouter(api):
    api.reply = lambda path, body: completion("ok")
    llm = client(api)
    llm.chat(ASK)
    assert "reasoning" not in api.seen[0][1]
    assert "reasoning" in LLMClient(Settings(_env_file=None)).options


def test_cut_before_first_word_falls_back(api):
    def broken():
        raise httpx.ReadError("coupure")
        yield

    api.reply = lambda path, body: (200, sse("ok"))
    llm = client(api)
    create = llm.client.chat.completions.create
    llm.client.chat.completions.create = lambda **kw: broken() if kw["model"] == "premier" else create(**kw)
    assert list(llm.stream(ASK)) == ["ok"]


def test_timeout_goes_to_next_model(api):
    api.reply = lambda path, body: completion("ok")
    llm, tried = client(api), []
    create = llm.client.chat.completions.create

    def slow(**kw):
        tried.append(kw["model"])
        if kw["model"] == "premier":
            raise APITimeoutError(request=httpx.Request("POST", "http://x"))
        return create(**kw)

    llm.client.chat.completions.create = slow
    assert llm.chat(ASK) == "ok" and tried == ["premier", "second"]


def test_last_model_is_per_thread(api):
    api.reply = lambda path, body: failure(404) if body["model"] == "premier" else completion("ok")
    llm = client(api)
    thread = threading.Thread(target=llm.chat, args=(ASK,))
    thread.start()
    thread.join()
    assert llm.last_model == ""


def nvidia(api, **kw):
    return client(api, nvidia_base_url=f"http://127.0.0.1:{api.server_port}/nvidia",
                  vision_models="nvidia:vision,premier", **kw)


def test_nvidia_model_goes_to_nvidia_then_openrouter_takes_over(api):
    api.reply = lambda path, body: failure(404) if path.startswith("/nvidia") else completion("ok")
    llm = nvidia(api, nvidia_api_key="nvapi-a")
    assert llm.chat(ASK) == "ok" and llm.last_model == "premier"
    assert [(path, b["model"]) for path, b in api.seen] == [
        ("/nvidia/chat/completions", "vision"), ("/v1/chat/completions", "premier")]


def test_model_without_a_key_is_skipped(api):
    api.reply = lambda path, body: completion("ok")
    assert nvidia(api).chat(ASK) == "ok" and len(api.seen) == 1
    only = nvidia(api, nvidia_api_key="nvapi-a", openrouter_api_key="")
    assert only.models == ["nvidia:vision"] and only.ready


def test_the_writer_never_checks_its_own_answer(api):
    api.reply = lambda path, body: failure(429) if body["model"] == "second" else completion('{"correct": true}')
    llm = client(api, vision_models="premier,second,troisieme")
    assert llm.second_opinion(ASK, "premier") == ({"correct": True}, "troisieme")
    assert [b["model"] for _, b in api.seen] == ["second", "troisieme"]  # un seul essai par modèle
    for models in ("premier,second", "premier"):
        with pytest.raises(LLMError):
            client(api, vision_models=models).second_opinion(ASK, "premier")
    assert "premier" not in [b["model"] for _, b in api.seen]


def test_same_model_from_two_services_is_not_a_second_opinion():
    assert same_model("nvidia/nemotron-3.5-super-vl:free", "nvidia:nvidia/nemotron-3.5-super-vl-120b-a12b")
    assert not same_model("google/gemma-4-31b-it:free", "google/gemma-4-26b-a4b-it:free")
    assert not same_model("premier", "")


def test_a_slow_checker_leaves_time_for_the_next_one(api):
    api.reply = lambda path, body: (time.sleep(1.5) if body["model"] == "second" else None) or completion('{"correct": true}')
    llm = client(api, vision_models="premier,second,troisieme")
    llm.check_seconds, start = 1, time.monotonic()
    assert llm.second_opinion(ASK, "premier")[1] == "troisieme"
    api.reply = lambda path, body: time.sleep(1.5) or completion('{"correct": true}')
    with pytest.raises(LLMError):
        llm.second_opinion(ASK, "premier")
    assert time.monotonic() - start < 2.5


def test_reading_can_use_other_models_than_answers(api):
    llm = client(api)
    assert reader(llm.s, llm) is llm
    other = reader(llm.s.model_copy(update={"reading_models": "second"}), llm)
    assert other.models == ["second"] and llm.models == ["premier", "second"]
    assert llm.models[0] == "premier"


def test_gemini_model_goes_to_google_then_openrouter_takes_over(api):
    api.reply = lambda path, body: failure(401) if path.startswith("/google") else completion("ok")
    llm = client(api, gemini_base_url=f"http://127.0.0.1:{api.server_port}/google", gemini_api_key="AIza-a",
                 vision_models="gemini:flash,gemini:lite,premier")
    assert llm.chat(ASK) == "ok"
    assert [(path, b["model"]) for path, b in api.seen] == [("/google/chat/completions", "flash"), ("/v1/chat/completions", "premier")]
    assert "reasoning_effort" in api.seen[0][1] and "reasoning_effort" not in api.seen[1][1]


def test_gemini_key_in_a_file_wins_over_a_windows_variable(tmp_path, monkeypatch):
    monkeypatch.setenv("GEMINI_API_KEY", "cle-d-un-autre-projet")
    file = tmp_path / "cle.txt"
    for key in ("AIza" + "b-_1" * 9, "AQ." + "Ab_1" * 12):
        file.write_text(f"gemini {key}\n", encoding="utf-8")
        assert (Settings(_env_file=None, gemini_api_key_file=str(file)).gemini_key == key) is True
    assert (Settings(_env_file=None, gemini_api_key_file=str(tmp_path / "absent")).gemini_key == "") is True


def test_nvidia_key_can_stay_in_a_file(tmp_path):
    file = tmp_path / "cle.txt"
    file.write_text("ma clé : nvapi-Ab_1-2\n", encoding="utf-8")
    assert Settings(_env_file=None, nvidia_api_key_file=str(file)).nvidia_key == "nvapi-Ab_1-2"
    assert Settings(_env_file=None, nvidia_api_key_file=str(tmp_path / "absent")).nvidia_key == ""


def test_chosen_model_is_tried_first(api):
    api.reply = lambda path, body: completion("ok")
    llm = client(api, vision_models="un,deux,trois")
    with llm.prefer("trois") as used:
        llm.chat(ASK)
        llm.chat(ASK)
        assert llm.used == used == ["trois"]
    llm.chat(ASK)
    assert [b["model"] for _, b in api.seen] == ["trois", "trois", "un"]
    assert llm.used == [] and used == ["trois"] and llm.models == ["un", "deux", "trois"]


def test_busy_chosen_model_is_replaced_in_the_usual_order(api):
    api.reply = lambda path, body: completion("ok") if body["model"] == "deux" else failure(429)
    llm = client(api, vision_models="un,deux,trois")
    with llm.prefer("trois") as used:
        assert llm.chat(ASK) == "ok"
    assert list(dict.fromkeys(b["model"] for _, b in api.seen)) == ["trois", "un", "deux"]
    assert used == ["deux"] and set(llm.failures) == {"un", "trois"}
    api.reply = lambda path, body: completion("ok")
    llm.resting.clear()  # la minute d'attente est passée
    llm.chat(ASK)
    assert set(llm.failures) == {"trois"}  # une réponse efface l'échec


def test_unknown_chosen_model_leaves_the_usual_order(api):
    api.reply = lambda path, body: completion("ok")
    llm = client(api)
    with llm.prefer("retire") as used:
        llm.chat(ASK)
    assert used == ["premier"] and len(api.seen) == 1


def test_choice_does_not_reach_other_threads(api):
    api.reply = lambda path, body: completion("ok")
    llm = client(api)
    with llm.prefer("second") as used:
        thread = threading.Thread(target=llm.chat, args=(ASK,))  # comme l'indexation
        thread.start()
        thread.join()
        assert used == []
        llm.chat(ASK)
    assert [b["model"] for _, b in api.seen] == ["premier", "second"] and used == ["second"]


def test_a_lite_model_is_another_model():
    assert not same_model("gemini:gemini-3.5-flash", "gemini:gemini-3.5-flash-lite")
    assert same_model("nvidia:nvidia/nemotron-3.5-super-vl-120b-a12b", "nvidia/nemotron-3.5-super-vl:free")
    assert same_model("gemini:gemini-3.5-flash", "google/gemini-3.5-flash:free")


def test_reading_has_its_own_gemini_key(api, tmp_path):
    (tmp_path / "lecture.txt").write_text("AIza" + "l" * 30)
    llm = client(api, gemini_api_key="AIza" + "r" * 30, vision_models="gemini:flash")
    other = reader(llm.s.model_copy(update={"reading_gemini_api_key_file": str(tmp_path / "lecture.txt")}), llm)
    assert (other.gemini_client.api_key == "AIza" + "l" * 30, llm.gemini_client.api_key == "AIza" + "r" * 30) == (True, True)
    assert other.models == ["gemini:flash"]
    absent = reader(llm.s.model_copy(update={"reading_gemini_api_key_file": str(tmp_path / "absent.txt")}), llm)
    assert absent.gemini_client.api_key == "cle-absente"


def test_a_model_at_its_daily_limit_is_not_called_again(api):
    limit = (429, {"error": {"message": "Quota exceeded: GenerateRequestsPerDayPerProjectPerModel-FreeTier", "code": 429}})
    api.reply = lambda path, body: limit if body["model"] == "premier" else completion('{"correct": true}')
    llm = client(api, vision_models="premier,second,troisieme")
    assert llm.chat(ASK) and llm.chat(ASK)
    assert [b["model"] for _, b in api.seen] == ["premier", "second", "second"]
    assert llm.second_opinion(ASK, "second")[1] == "troisieme"
    assert sum(b["model"] == "premier" for _, b in api.seen) == 1


def test_free_openrouter_models_share_their_daily_limit(api):
    api.reply = lambda path, body: (429, {"error": {"message": "Rate limit exceeded: free-models-per-day", "code": 429}}) \
        if body["model"].endswith(":free") else completion("ok")
    llm = client(api, vision_models="a:free,b:free,payant")
    assert llm.chat(ASK) == "ok" and llm.awake(llm.models) == ["payant"]


def test_an_answer_cut_by_the_service_says_so(api):
    def end(reason):
        chunk = {"id": "x", "object": "chat.completion.chunk", "created": 0, "model": "m", "choices": [{"index": 0, "delta": {}, "finish_reason": reason}]}
        return f"data: {json.dumps(chunk)}\n\n"
    for reason, cut in (("stop", False), ("length", True), ("content_filter", True)):
        api.reply = lambda path, body: (200, sse("bon") + end(reason) + "data: [DONE]\n\n")
        assert ("Réponse coupée" in "".join(client(api).stream(ASK))) is cut


def test_a_silent_gemini_is_replaced(api, monkeypatch):
    monkeypatch.setattr("docagent.llm.GEMINI_SECONDS", 0.5)
    api.reply = lambda path, body: (time.sleep(1.5) if path.startswith("/google") else None) or (200, sse("ok") + "data: [DONE]\n\n")
    llm = client(api, gemini_base_url=f"http://127.0.0.1:{api.server_port}/google", gemini_api_key="AIza-a", vision_models="gemini:flash,premier")
    start = time.monotonic()
    assert list(llm.stream(ASK)) == ["ok"] and time.monotonic() - start < 1.4
