"""Consistent, Author-safe error responses for the Voice Journal API.

Every API error uses the same JSON envelope::

    {
        "error": {
            "code": "VALIDATION_ERROR",
            "message": "A clear, Author-safe description.",
            "retryable": false,
            "fields": [{"field": "mood", "message": "..."}]  # validation errors only
        },
        "detail": "A clear, Author-safe description."
    }

Raw tracebacks, internal provider errors, and echoed raw inputs are kept out of
HTTP responses; unexpected exceptions are logged server-side only.
"""

from __future__ import annotations

import logging
from typing import Any

from fastapi import FastAPI, Request
from fastapi.exceptions import RequestValidationError
from fastapi.responses import JSONResponse
from starlette.exceptions import HTTPException as StarletteHTTPException

logger = logging.getLogger(__name__)

_STATUS_DEFAULTS: dict[int, tuple[str, str, bool]] = {
    400: ("BAD_REQUEST", "The request could not be understood.", False),
    401: ("UNAUTHORIZED", "Authentication is required.", False),
    403: ("FORBIDDEN", "This action is not allowed.", False),
    404: ("NOT_FOUND", "The requested resource was not found.", False),
    405: ("METHOD_NOT_ALLOWED", "This HTTP method is not allowed for this endpoint.", False),
    413: ("PAYLOAD_TOO_LARGE", "The request payload exceeds the maximum allowed size.", False),
    415: ("UNSUPPORTED_MEDIA_TYPE", "The request media type is not supported.", False),
    422: ("VALIDATION_ERROR", "The request could not be validated.", False),
    500: ("INTERNAL_ERROR", "An unexpected error occurred. Please try again.", True),
    502: ("BAD_GATEWAY", "An upstream local service returned an invalid response.", True),
    503: ("SERVICE_UNAVAILABLE", "This local service is currently unavailable.", True),
    504: ("GATEWAY_TIMEOUT", "The request timed out. Please try again.", True),
}

_LOCATION_ROOTS = frozenset({"body", "query", "path", "header", "cookie"})


def error_response(
    status_code: int,
    *,
    code: str,
    message: str,
    retryable: bool,
    fields: list[dict[str, str]] | None = None,
    headers: dict[str, str] | None = None,
) -> JSONResponse:
    """Build a JSONResponse using the standard Voice Journal error envelope."""

    error_body: dict[str, Any] = {
        "code": code,
        "message": message,
        "retryable": retryable,
    }
    if fields is not None:
        error_body["fields"] = fields

    return JSONResponse(
        status_code=status_code,
        content={"error": error_body, "detail": message},
        headers=headers,
    )


def _format_field_path(loc: tuple[Any, ...] | list[Any]) -> str:
    parts = [str(part) for part in loc]
    if parts and parts[0] in _LOCATION_ROOTS:
        parts = parts[1:]
    if not parts:
        return "request"
    return ".".join(parts)


def _format_validation_message(err: dict[str, Any]) -> str:
    err_type = str(err.get("type", ""))
    ctx = err.get("ctx") if isinstance(err.get("ctx"), dict) else {}

    if err_type == "json_invalid":
        return "Request body must be valid JSON."
    if err_type == "uuid_parsing":
        return "Must be a valid UUID."
    if err_type == "enum":
        expected = ctx.get("expected")
        if isinstance(expected, str) and expected:
            return f"Must be one of {expected}."
        return "Must be one of the allowed values."
    if err_type == "extra_forbidden":
        return "This field is not allowed."
    if err_type == "missing":
        return "This field is required."
    if err_type == "string_too_short":
        min_len = ctx.get("min_length")
        if min_len is not None:
            return f"Must be at least {min_len} character(s)."
    if err_type == "string_too_long":
        max_len = ctx.get("max_length")
        if max_len is not None:
            return f"Must be at most {max_len} characters."
    if err_type == "too_short":
        min_len = ctx.get("min_length")
        if min_len is not None:
            return f"Must contain at least {min_len} item(s)."
    if err_type == "too_long":
        max_len = ctx.get("max_length")
        if max_len is not None:
            return f"Must contain at most {max_len} item(s)."
    if err_type == "greater_than":
        gt = ctx.get("gt")
        if gt is not None:
            return f"Must be greater than {gt}."
    if err_type == "less_than_equal":
        le = ctx.get("le")
        if le is not None:
            return f"Must be at most {le}."

    raw_msg = str(err.get("msg", "Invalid value.")).removeprefix("Value error, ")
    if not raw_msg:
        return "Invalid value."
    return raw_msg[0].upper() + raw_msg[1:] if raw_msg[0].islower() else raw_msg


def _summarize_validation_errors(fields: list[dict[str, str]]) -> str:
    if not fields:
        return "The request could not be validated."
    if len(fields) == 1:
        item = fields[0]
        if item["field"] == "request":
            return item["message"]
        return f"Invalid {item['field']}: {item['message']}"
    return "One or more request fields are invalid."


class BodySizeLimitMiddleware:
    """Reject oversized HTTP request bodies with a structured 413 response."""

    _MULTIPART_OVERHEAD_BYTES = 64 * 1024

    def __init__(
        self,
        app: Any,
        *,
        max_json_body_bytes: int,
        max_recording_upload_bytes: int,
    ) -> None:
        self.app = app
        self.max_json_body_bytes = max_json_body_bytes
        self.max_recording_upload_bytes = max_recording_upload_bytes

    async def __call__(self, scope: dict[str, Any], receive: Any, send: Any) -> None:
        if scope["type"] != "http" or scope.get("method") not in {"POST", "PUT", "PATCH"}:
            await self.app(scope, receive, send)
            return

        path = scope.get("path", "")
        is_recording_upload = path == "/transcribe"
        limit = (
            self.max_recording_upload_bytes + self._MULTIPART_OVERHEAD_BYTES
            if is_recording_upload
            else self.max_json_body_bytes
        )

        content_length_raw = _header_value(scope.get("headers", ()), b"content-length")
        if content_length_raw is not None:
            content_length = _parse_content_length(content_length_raw)
            if content_length is None:
                await _bad_content_length_response()(scope, receive, send)
                return
            if content_length > limit:
                await _payload_too_large_response()(scope, receive, send)
                return

        if is_recording_upload:
            await self.app(scope, receive, send)
            return

        # Read and bound non-upload bodies before FastAPI parses them, since
        # FastAPI converts arbitrary exceptions during request.body() into 400.
        buffered = bytearray()
        while True:
            message = await receive()
            if message.get("type") != "http.request":
                break
            chunk = message.get("body", b"")
            if len(buffered) + len(chunk) > limit:
                await _payload_too_large_response()(scope, receive, send)
                return
            buffered.extend(chunk)
            if not message.get("more_body", False):
                break

        body_bytes = bytes(buffered)
        sent = False

        async def replay_receive() -> dict[str, Any]:
            nonlocal sent
            if not sent:
                sent = True
                return {"type": "http.request", "body": body_bytes, "more_body": False}
            return {"type": "http.disconnect"}

        await self.app(scope, replay_receive, send)


def _parse_content_length(raw: str) -> int | None:
    try:
        value = int(raw)
    except ValueError:
        return None
    return value if value >= 0 else None


def _bad_content_length_response() -> JSONResponse:
    return error_response(
        400,
        code="BAD_REQUEST",
        message="Invalid Content-Length header.",
        retryable=False,
    )


def _payload_too_large_response() -> JSONResponse:
    return error_response(
        413,
        code="PAYLOAD_TOO_LARGE",
        message="The request payload exceeds the maximum allowed size.",
        retryable=False,
    )


def _header_value(headers: Any, name: bytes) -> str | None:
    for header_name, header_value in headers:
        if header_name.lower() == name:
            return header_value.decode("latin-1").strip()
    return None


def register_error_handlers(app: FastAPI) -> None:
    """Attach consistent, Author-safe exception handlers to ``app``."""

    @app.exception_handler(StarletteHTTPException)
    async def handle_http_exception(
        _request: Request,
        exc: StarletteHTTPException,
    ) -> JSONResponse:
        code, default_message, retryable = _STATUS_DEFAULTS.get(
            exc.status_code,
            ("HTTP_ERROR", "The request could not be completed.", exc.status_code >= 500),
        )
        message = (
            exc.detail.strip()
            if isinstance(exc.detail, str) and exc.detail.strip()
            else default_message
        )
        headers = dict(exc.headers) if exc.headers else None
        return error_response(
            exc.status_code,
            code=code,
            message=message,
            retryable=retryable,
            headers=headers,
        )

    @app.exception_handler(RequestValidationError)
    async def handle_validation_error(
        _request: Request,
        exc: RequestValidationError,
    ) -> JSONResponse:
        fields = [
            {
                "field": _format_field_path(err.get("loc", ())),
                "message": _format_validation_message(err),
            }
            for err in exc.errors()
        ]
        summary = _summarize_validation_errors(fields)
        return error_response(
            422,
            code="VALIDATION_ERROR",
            message=summary,
            retryable=False,
            fields=fields,
        )

    @app.exception_handler(Exception)
    async def handle_unexpected_exception(
        request: Request,
        _exc: Exception,
    ) -> JSONResponse:
        logger.exception("Unhandled error on %s %s", request.method, request.url.path)
        return error_response(
            500,
            code="INTERNAL_ERROR",
            message="An unexpected error occurred. Please try again.",
            retryable=True,
        )
