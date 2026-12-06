"""Client for the local llama.cpp server (llama-server).

The backend stays responsive when the LLM server is down (see ADR 0003):
processing is reported as not ready, while recording and transcription continue.
``check_llama_server`` is the cheap readiness probe used by startup and
``/health``; ``process_transcript`` is the full processing client behind
``POST /process``.

Processing sends one structured prompt and expects one JSON object back,
constrained server-side with llama.cpp's JSON-schema support (backed by GBNF
grammars) and validated here against the ``Draft`` schema.
"""

from __future__ import annotations

import json
import logging
import time
from collections.abc import Sequence

import httpx
from pydantic import ValidationError

from backend.config import Settings
from backend.models import Draft, Mood

logger = logging.getLogger(__name__)

# Keep this well under the /health budget so an unreachable server never makes the
# health check hang.
DEFAULT_TIMEOUT_SECONDS = 2.0

# One total deadline for /process, including the optional repair attempt.
PROCESS_DEADLINE_SECONDS = 120.0

_MOODS = ", ".join(mood.value for mood in Mood)

SYSTEM_PROMPT = (
    "You are a thoughtful, non-judgmental journaling assistant. The author "
    "speaks their thoughts aloud; you turn the raw spoken transcript into a "
    "structured journal draft. You never advise, diagnose, or judge — you "
    "condense and reflect back what was said, in the author's own voice. "
    "If an optional Prompt is provided, use it only as context for what the "
    "author was responding to; base the draft on the transcript.\n"
    "Return ONLY a JSON object with these fields:\n"
    "- title: a short, meaningful title (max 10 words)\n"
    "- summary: a clear, first-person summary (2-4 sentences) condensing the "
    "rambling transcript into clean paragraphs\n"
    f"- mood: exactly one of [{_MOODS}]\n"
    "- tags: array of 3-5 lowercase topic tags\n"
    "- action_items: array of any tasks or commitments the author mentioned "
    "(empty if none)"
)


class ProcessingError(Exception):
    """Base class for /process failures. All are retryable by the Author."""


class LLMUnavailableError(ProcessingError):
    """llama-server could not be reached or is not ready."""


class ProcessingFailedError(ProcessingError):
    """The model produced invalid output, even after the repair attempt."""


class ProcessingTimeoutError(ProcessingError):
    """The total processing deadline was exceeded."""


def check_llama_server(
    base_url: str,
    *,
    timeout: float = DEFAULT_TIMEOUT_SECONDS,
    transport: httpx.BaseTransport | None = None,
) -> bool:
    """Return ``True`` if llama-server reports ready, ``False`` otherwise.

    llama-server answers ``GET /health`` with 200 once the model is loaded and
    503 while it is still loading, so a 200 means genuinely ready to process.
    """

    url = base_url.rstrip("/") + "/health"
    try:
        with httpx.Client(timeout=timeout, transport=transport) as client:
            response = client.get(url)
        return response.status_code == 200
    except httpx.HTTPError as error:
        logger.debug("llama-server probe to %s failed: %s", url, error)
        return False


def process_transcript(
    transcript: str,
    settings: Settings,
    *,
    existing_tags: Sequence[str] = (),
    prompt: str | None = None,
    transport: httpx.BaseTransport | None = None,
) -> Draft:
    """Turn a Transcript into a Draft via llama-server. Never touches disk.

    Sends one structured prompt with JSON-schema constrained output. If the
    response fails ``Draft`` validation, retries once with a repair prompt.
    The whole call — including the repair attempt — shares one
    ``PROCESS_DEADLINE_SECONDS`` deadline.

    Raises :class:`LLMUnavailableError`, :class:`ProcessingFailedError`, or
    :class:`ProcessingTimeoutError`; never returns a partial Draft.
    """

    deadline = time.monotonic() + PROCESS_DEADLINE_SECONDS
    messages = [
        {"role": "system", "content": SYSTEM_PROMPT},
        {"role": "user", "content": _user_prompt(transcript, existing_tags, prompt=prompt)},
    ]

    with httpx.Client(transport=transport) as client:
        content = _complete(client, settings, messages, deadline)
        try:
            return _validate(content)
        except (json.JSONDecodeError, ValidationError) as error:
            logger.warning("Draft failed validation; retrying with repair prompt: %s", error)
            messages += [
                {"role": "assistant", "content": content},
                {"role": "user", "content": _repair_prompt(error)},
            ]
            content = _complete(client, settings, messages, deadline)
            try:
                return _validate(content)
            except (json.JSONDecodeError, ValidationError) as repair_error:
                logger.error("Draft still invalid after repair: %s", repair_error)
                raise ProcessingFailedError(
                    "The model returned invalid output, even after a repair attempt."
                ) from repair_error


def _user_prompt(
    transcript: str,
    existing_tags: Sequence[str],
    *,
    prompt: str | None = None,
) -> str:
    parts = []
    if existing_tags:
        # Preferred vocabulary: without it the model invents `mental health`,
        # `mental-health`, and `wellbeing` for the same idea.
        parts.append(
            "Prefer these existing tags where they fit: " + ", ".join(existing_tags)
        )
    if prompt and prompt.strip():
        parts.append(f'Prompt (context only): "{prompt.strip()}"')
    parts.append(f'Transcript: "{transcript}"')
    return "\n\n".join(parts)


def _repair_prompt(error: Exception) -> str:
    return (
        "That response was not a valid draft. Error:\n"
        f"{error}\n\n"
        "Respond again with ONLY the corrected JSON object, with exactly the "
        f"fields title, summary, mood (one of [{_MOODS}]), tags, action_items."
    )


def _complete(
    client: httpx.Client,
    settings: Settings,
    messages: list[dict],
    deadline: float,
) -> str:
    """Make one chat-completion request within the remaining deadline."""

    remaining = deadline - time.monotonic()
    if remaining <= 0:
        raise ProcessingTimeoutError("Processing exceeded the 120-second deadline.")

    body: dict = {
        "messages": messages,
        "temperature": settings.llama_temperature,
        "response_format": {
            "type": "json_schema",
            "json_schema": {"name": "draft", "strict": True, "schema": _draft_schema()},
        },
    }
    if settings.llama_model:
        body["model"] = settings.llama_model

    url = settings.llama_server_url.rstrip("/") + "/v1/chat/completions"
    try:
        response = client.post(url, json=body, timeout=remaining)
    except httpx.TimeoutException as error:
        raise ProcessingTimeoutError(
            "Processing exceeded the 120-second deadline."
        ) from error
    except httpx.HTTPError as error:
        raise LLMUnavailableError(
            "The LLM server could not be reached."
        ) from error

    if response.status_code != 200:
        logger.error(
            "llama-server answered %s: %s", response.status_code, response.text[:500]
        )
        raise LLMUnavailableError("The LLM server is not ready to process requests.")

    try:
        return response.json()["choices"][0]["message"]["content"]
    except (KeyError, IndexError, TypeError, json.JSONDecodeError) as error:
        raise ProcessingFailedError(
            "The LLM server returned an unexpected response shape."
        ) from error


def _draft_schema() -> dict:
    schema = Draft.model_json_schema()
    # llama.cpp's grammar engine wants a self-contained object schema; inline the
    # Mood enum $defs/$ref indirection.
    defs = schema.pop("$defs", {})
    mood_enum = defs.get("Mood", {})
    mood = schema["properties"]["mood"]
    mood.pop("$ref", None)
    mood.pop("allOf", None)
    mood.update({k: v for k, v in mood_enum.items() if k != "title"})
    mood.pop("title", None)
    schema["required"] = ["title", "summary", "mood", "tags", "action_items"]
    return schema


def _validate(content: str) -> Draft:
    return Draft.model_validate(json.loads(content))
