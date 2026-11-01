"""Tests for the llama.cpp processing client.

llama-server is an external HTTP service, so it is faked with an httpx
MockTransport. Draft payloads are abbreviated variants of the README's worked
/process example.
"""

from __future__ import annotations

import json

import httpx
import pytest

from backend import llm
from backend.config import Settings
from backend.models import Mood


def _probe_with(handler, **kwargs) -> bool:
    return llm.check_llama_server(
        "http://localhost:8080",
        transport=httpx.MockTransport(handler),
        **kwargs,
    )


def test_reports_ready_when_llama_server_answers():
    assert _probe_with(lambda request: httpx.Response(200, json={"status": "ok"})) is True


def test_reports_not_ready_while_model_is_loading():
    assert _probe_with(lambda request: httpx.Response(503, json={"status": "loading model"})) is False


def test_reports_unreachable_when_connection_refused():
    def refuse(request):
        raise httpx.ConnectError("connection refused", request=request)

    assert _probe_with(refuse) is False


def test_reports_unreachable_on_timeout():
    def time_out(request):
        raise httpx.TimeoutException("timed out", request=request)

    assert _probe_with(time_out) is False


# ─── process_transcript ──────────────────────────────────────────────────────

TRANSCRIPT = (
    "Today was really tough at work, I kept second-guessing my decisions on the "
    "project. But the evening run cleared my head. I should block some focus "
    "time tomorrow morning."
)

VALID_DRAFT_JSON = {
    "title": "A Tough Day Redeemed by an Evening Run",
    "summary": (
        "Work felt overwhelming with self-doubt around project decisions. "
        "An evening run helped reset mentally."
    ),
    "mood": "reflective",
    "tags": ["work", "mental health", "exercise"],
    "action_items": ["Block focus time tomorrow morning"],
}


def _completion(content: dict | str) -> httpx.Response:
    if isinstance(content, dict):
        content = json.dumps(content)
    return httpx.Response(
        200, json={"choices": [{"message": {"role": "assistant", "content": content}}]}
    )


def _settings(**overrides) -> Settings:
    return Settings(_env_file=None, **overrides)


def _process_with(handler, *, existing_tags=(), **kwargs):
    return llm.process_transcript(
        TRANSCRIPT,
        _settings(**kwargs),
        existing_tags=existing_tags,
        transport=httpx.MockTransport(handler),
    )


def test_returns_a_validated_draft_from_the_chat_completion():
    requests = []

    def handler(request):
        requests.append(request)
        return _completion(VALID_DRAFT_JSON)

    draft = _process_with(handler)

    assert draft.title == VALID_DRAFT_JSON["title"]
    assert draft.mood is Mood.REFLECTIVE
    assert draft.tags == VALID_DRAFT_JSON["tags"]
    assert draft.action_items == VALID_DRAFT_JSON["action_items"]
    assert len(requests) == 1
    assert requests[0].url.path == "/v1/chat/completions"


def test_request_uses_json_schema_constrained_output():
    captured = {}

    def handler(request):
        captured.update(json.loads(request.content))
        return _completion(VALID_DRAFT_JSON)

    _process_with(handler, llama_temperature=0.3, llama_model="qwen2.5")

    assert captured["temperature"] == 0.3
    assert captured["model"] == "qwen2.5"
    response_format = captured["response_format"]
    assert response_format["type"] == "json_schema"
    schema = response_format["json_schema"]["schema"]
    assert set(schema["required"]) == {"title", "summary", "mood", "tags", "action_items"}
    # The closed mood vocabulary must be enforced by the grammar itself.
    assert set(schema["properties"]["mood"]["enum"]) == {mood.value for mood in Mood}
    # So must the 3-5 tag count, so a sparse transcript can't under-tag.
    assert schema["properties"]["tags"]["minItems"] == 3
    assert schema["properties"]["tags"]["maxItems"] == 5


def test_prompt_contains_transcript_and_preferred_tags():
    captured = {}

    def handler(request):
        captured.update(json.loads(request.content))
        return _completion(VALID_DRAFT_JSON)

    _process_with(handler, existing_tags=["work", "mental health"])

    user_message = next(m for m in captured["messages"] if m["role"] == "user")
    assert TRANSCRIPT in user_message["content"]
    assert "work, mental health" in user_message["content"]
    system_message = next(m for m in captured["messages"] if m["role"] == "system")
    assert "journaling assistant" in system_message["content"]


def test_invalid_output_is_repaired_once():
    bad = {**VALID_DRAFT_JSON, "mood": "melancholy"}
    responses = [_completion(bad), _completion(VALID_DRAFT_JSON)]
    requests = []

    def handler(request):
        requests.append(json.loads(request.content))
        return responses[len(requests) - 1]

    draft = _process_with(handler)

    assert draft.mood is Mood.REFLECTIVE
    assert len(requests) == 2
    # The repair request shows the model its own bad output and asks again.
    roles = [m["role"] for m in requests[1]["messages"]]
    assert roles == ["system", "user", "assistant", "user"]
    assert "melancholy" in requests[1]["messages"][2]["content"]


def test_fails_clearly_when_repair_also_returns_invalid_output():
    bad = {**VALID_DRAFT_JSON, "mood": "melancholy"}
    requests = []

    def handler(request):
        requests.append(request)
        return _completion(bad)

    with pytest.raises(llm.ProcessingFailedError):
        _process_with(handler)

    assert len(requests) == 2  # exactly one repair attempt, then give up


def test_unparseable_content_also_triggers_repair():
    responses = [_completion("I'm sorry, here is your JSON:"), _completion(VALID_DRAFT_JSON)]
    count = {"n": 0}

    def handler(request):
        count["n"] += 1
        return responses[count["n"] - 1]

    assert _process_with(handler).mood is Mood.REFLECTIVE


def test_connection_failure_raises_llm_unavailable():
    def refuse(request):
        raise httpx.ConnectError("connection refused", request=request)

    with pytest.raises(llm.LLMUnavailableError):
        _process_with(refuse)


def test_server_not_ready_raises_llm_unavailable():
    with pytest.raises(llm.LLMUnavailableError):
        _process_with(lambda request: httpx.Response(503, json={"error": "loading model"}))


def test_timeout_raises_processing_timeout():
    def time_out(request):
        raise httpx.TimeoutException("timed out", request=request)

    with pytest.raises(llm.ProcessingTimeoutError):
        _process_with(time_out)
