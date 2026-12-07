"""Tests for optional LAN phone capture over HTTPS (ADR 0004 / ticket #20)."""

from __future__ import annotations

import ipaddress
import socket
import ssl
import threading
import time
from pathlib import Path

import httpx
import uvicorn
from cryptography import x509
from cryptography.hazmat.primitives import hashes
from fastapi.testclient import TestClient

from backend import main, stt
from backend.config import Settings
from backend.lan import (
    LAN_SESSION_COOKIE_NAME,
    LanAuthManager,
    ensure_local_certificate,
    resolve_server_config,
)
from backend.models import Draft

# ─── Default-off localhost binding & local TLS certificate ──────────────


def test_lan_capture_is_off_by_default_and_binds_strictly_to_localhost(tmp_path):
    settings = Settings(journals_dir=str(tmp_path / "journals"))

    assert settings.lan_capture_enabled is False
    server_config = resolve_server_config(settings)

    assert server_config.host == "127.0.0.1"
    assert server_config.port == settings.backend_port
    assert server_config.use_https is False
    assert server_config.ssl_certfile is None
    assert server_config.ssl_keyfile is None


def test_disabled_lan_capture_forces_localhost_even_if_backend_host_is_wildcard(tmp_path):
    settings = Settings(
        journals_dir=str(tmp_path / "journals"),
        backend_host="0.0.0.0",
        lan_capture_enabled=False,
    )

    server_config = resolve_server_config(settings)

    assert server_config.host == "127.0.0.1"
    assert server_config.use_https is False
    assert server_config.ssl_certfile is None
    assert server_config.ssl_keyfile is None


def test_enabled_lan_capture_generates_local_https_certificate_and_binds_lan(tmp_path):
    settings = Settings(
        journals_dir=str(tmp_path / "journals"),
        lan_capture_enabled=True,
    )

    server_config = resolve_server_config(settings)

    assert server_config.host == "0.0.0.0"
    assert server_config.use_https is True
    assert server_config.ssl_certfile is not None
    assert server_config.ssl_keyfile is not None
    cert_path = Path(server_config.ssl_certfile)
    key_path = Path(server_config.ssl_keyfile)
    assert cert_path.is_file()
    assert key_path.is_file()

    # Verify the certificate can actually be loaded by Python's ssl module.
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(certfile=str(cert_path), keyfile=str(key_path))

    # Verify X.509 properties: CA-capable self-signed cert with localhost & IP SANs.
    cert = x509.load_pem_x509_certificate(cert_path.read_bytes())
    san = cert.extensions.get_extension_for_class(x509.SubjectAlternativeName).value
    dns_names = san.get_values_for_type(x509.DNSName)
    ip_addrs = san.get_values_for_type(x509.IPAddress)
    assert "localhost" in dns_names
    assert ipaddress.IPv4Address("127.0.0.1") in ip_addrs
    basic_constraints = cert.extensions.get_extension_for_class(x509.BasicConstraints).value
    assert basic_constraints.ca is True


def test_ensure_local_certificate_reuses_existing_valid_certificate(tmp_path):
    cert_dir = tmp_path / ".lan"
    first = ensure_local_certificate(cert_dir, lan_ips=["192.168.1.25"])
    second = ensure_local_certificate(cert_dir, lan_ips=["192.168.1.25"])

    assert first.cert_path == second.cert_path
    assert first.key_path == second.key_path
    assert first.fingerprint_sha256 == second.fingerprint_sha256

    cert = x509.load_pem_x509_certificate(first.cert_path.read_bytes())
    expected_fp = ":".join(f"{b:02X}" for b in cert.fingerprint(hashes.SHA256()))
    assert first.fingerprint_sha256 == expected_fp
    san = cert.extensions.get_extension_for_class(x509.SubjectAlternativeName).value
    assert ipaddress.IPv4Address("192.168.1.25") in san.get_values_for_type(x509.IPAddress)


# ─── LAN password auth, rotation & HTTP endpoint scoping ────────────────

_VALID_ENTRY = {
    "title": "Evening Walk",
    "summary": "A quiet walk around the neighborhood before bed.",
    "mood": "reflective",
    "tags": ["walk", "evening", "calm"],
    "action_items": [],
    "raw_transcript": "I took a quiet walk around the neighborhood before bed.",
    "audio_duration_seconds": 14.0,
}


class _FakeTranscriber:
    def __init__(self, device: str = "cpu") -> None:
        self.device = device

    def transcribe(self, _audio_path: str) -> stt.TranscriptionResult:
        return stt.TranscriptionResult(
            transcript="I took a quiet walk around the neighborhood before bed.",
            audio_duration_seconds=14.0,
        )


def _make_lan_app(
    monkeypatch,
    tmp_path,
    *,
    lan_enabled: bool = True,
    lan_password: str = "nightly-lan-secret",
):
    settings = Settings(
        journals_dir=str(tmp_path / "journals"),
        lan_capture_enabled=lan_enabled,
        lan_capture_password=lan_password,
    )
    monkeypatch.setattr(main, "check_llama_server", lambda *args, **kwargs: True)
    monkeypatch.setattr(
        main,
        "process_transcript",
        lambda transcript, settings, **kwargs: Draft(
            title="Evening Walk",
            summary="A quiet walk around the neighborhood before bed.",
            mood="reflective",
            tags=["walk", "evening", "calm"],
            action_items=[],
        ),
    )
    app = main.create_app(
        settings,
        transcriber_loader=lambda _s: _FakeTranscriber(),
    )
    return app, settings


def _desktop_client(app) -> TestClient:
    return TestClient(app, base_url="https://127.0.0.1:8000", client=("127.0.0.1", 50000))


def _phone_client(app, *, ip: str = "192.168.1.42", scheme: str = "https") -> TestClient:
    return TestClient(app, base_url=f"{scheme}://192.168.1.10:8000", client=(ip, 51000))


def test_lan_auth_manager_password_rotation_invalidates_all_sessions(tmp_path):
    manager = LanAuthManager(tmp_path / ".lan", initial_password="first-lan-password")

    token_a = manager.create_session("first-lan-password")
    token_b = manager.create_session("first-lan-password")
    assert token_a is not None
    assert token_b is not None
    assert manager.validate_session(token_a) is True
    assert manager.validate_session(token_b) is True
    assert manager.active_session_count() == 2

    revoked = manager.set_password("second-lan-password")

    assert revoked == 2
    assert manager.active_session_count() == 0
    assert manager.validate_session(token_a) is False
    assert manager.validate_session(token_b) is False
    assert manager.create_session("first-lan-password") is None
    assert manager.create_session("second-lan-password") is not None


def test_lan_login_is_rejected_when_lan_capture_is_disabled(monkeypatch, tmp_path):
    app, _ = _make_lan_app(monkeypatch, tmp_path, lan_enabled=False, lan_password="")

    with TestClient(app) as desktop:
        status = desktop.get("/lan/status")
        assert status.status_code == 200
        assert status.json()["enabled"] is False
        assert status.json()["host"] == "127.0.0.1"

        login = desktop.post("/lan/login", json={"password": "any-password"})
        assert login.status_code == 403
        assert login.json()["error"]["code"] == "LAN_DISABLED"


def test_lan_phone_requires_https_and_lan_password(monkeypatch, tmp_path):
    app, _ = _make_lan_app(monkeypatch, tmp_path, lan_enabled=True)

    with _phone_client(app, scheme="http") as plain_http_phone:
        res = plain_http_phone.get("/lan/session")
        assert res.status_code == 403
        assert res.json()["error"]["code"] == "HTTPS_REQUIRED"

    with _phone_client(app, scheme="https") as phone:
        # Session probe & cert download work before login.
        session_info = phone.get("/lan/session")
        assert session_info.status_code == 200
        body = session_info.json()
        assert body["client_mode"] == "phone"
        assert body["lan_enabled"] is True
        assert body["authenticated"] is False
        assert body["trust_instructions"]["ios"]
        assert body["trust_instructions"]["android"]

        cert_resp = phone.get("/lan/certificate")
        assert cert_resp.status_code == 200
        assert b"BEGIN CERTIFICATE" in cert_resp.content

        # Capture endpoints require authentication.
        for method, path in [
            ("GET", "/health"),
            ("GET", "/prompts"),
            ("POST", "/entries"),
        ]:
            unauth = phone.request(method, path)
            assert unauth.status_code == 401
            assert unauth.json()["error"]["code"] == "LAN_AUTH_REQUIRED"

        # Wrong password rejected.
        bad_login = phone.post("/lan/login", json={"password": "wrong-password"})
        assert bad_login.status_code == 401
        assert bad_login.json()["error"]["code"] == "INVALID_CREDENTIALS"

        # Correct password authenticates phone and sets cookie.
        good_login = phone.post("/lan/login", json={"password": "nightly-lan-secret"})
        assert good_login.status_code == 200
        assert good_login.json()["authenticated"] is True
        assert LAN_SESSION_COOKIE_NAME in phone.cookies


def test_authenticated_phone_can_only_capture_review_and_save(monkeypatch, tmp_path):
    app, _ = _make_lan_app(monkeypatch, tmp_path, lan_enabled=True)

    with _desktop_client(app) as desktop, _phone_client(app) as phone:
        # Seed an existing entry on desktop so archive endpoints have real data.
        seeded = desktop.post("/entries", json=_VALID_ENTRY)
        assert seeded.status_code == 201
        seeded_id = seeded.json()["id"]

        login = phone.post("/lan/login", json={"password": "nightly-lan-secret"})
        assert login.status_code == 200

        # Allowed phone capture workflow: static shell (no-store), health -> prompts -> transcribe -> process -> save.
        shell = phone.get("/")
        assert shell.status_code == 200
        assert shell.headers.get("cache-control") == "no-store"

        health = phone.get("/health")
        assert health.status_code == 200
        assert health.headers.get("cache-control") == "no-store"

        prompts = phone.get("/prompts")
        assert prompts.status_code == 200

        transcribe = phone.post(
            "/transcribe",
            files={"audio": ("phone.webm", b"fake-audio", "audio/webm")},
        )
        assert transcribe.status_code == 200
        assert transcribe.json()["transcript"]

        process = phone.post(
            "/process",
            json={"transcript": transcribe.json()["transcript"], "existing_tags": []},
        )
        assert process.status_code == 200
        draft = process.json()

        saved = phone.post(
            "/entries",
            json={
                "title": draft["title"],
                "summary": draft["summary"],
                "mood": draft["mood"],
                "tags": draft["tags"],
                "action_items": draft["action_items"],
                "raw_transcript": transcribe.json()["transcript"],
                "audio_duration_seconds": transcribe.json()["audio_duration_seconds"],
            },
        )
        assert saved.status_code == 201

        # Strictly disallowed archive, read, edit, delete, export, and admin endpoints.
        disallowed = [
            ("GET", "/entries"),
            ("GET", f"/entries/{seeded_id}"),
            ("PATCH", f"/entries/{seeded_id}"),
            ("DELETE", f"/entries/{seeded_id}"),
            ("POST", f"/entries/{seeded_id}/reprocess"),
            ("GET", f"/entries/{seeded_id}/export"),
            ("GET", "/export"),
            ("GET", "/tags"),
            ("GET", "/insights"),
            ("GET", "/lan/status"),
            ("POST", "/lan/password"),
            ("POST", "/lan/sessions/revoke"),
        ]
        for method, path in disallowed:
            resp = phone.request(method, path)
            assert resp.status_code == 403, f"Expected 403 for {method} {path}, got {resp.status_code}"
            assert resp.json()["error"]["code"] == "PHONE_SCOPE_FORBIDDEN"


def test_rotating_lan_password_immediately_signs_out_all_phones(monkeypatch, tmp_path):
    app, _ = _make_lan_app(monkeypatch, tmp_path, lan_enabled=True)

    with (
        _desktop_client(app) as desktop,
        _phone_client(app, ip="192.168.1.42") as phone_a,
        _phone_client(app, ip="192.168.1.43") as phone_b,
    ):
        assert phone_a.post("/lan/login", json={"password": "nightly-lan-secret"}).status_code == 200
        assert phone_b.post("/lan/login", json={"password": "nightly-lan-secret"}).status_code == 200
        assert phone_a.get("/health").status_code == 200
        assert phone_b.get("/health").status_code == 200

        status_before = desktop.get("/lan/status").json()
        assert status_before["active_phone_sessions"] == 2

        # Desktop rotates the LAN password.
        rotate = desktop.post("/lan/password", json={"password": "brand-new-lan-password"})
        assert rotate.status_code == 200
        assert rotate.json()["revoked_sessions"] == 2

        # Both phones are immediately signed out.
        assert phone_a.get("/health").status_code == 401
        assert phone_b.get("/health").status_code == 401
        assert phone_a.get("/lan/session").json()["authenticated"] is False
        assert phone_b.get("/lan/session").json()["authenticated"] is False

        # Old password fails; new password works.
        assert phone_a.post("/lan/login", json={"password": "nightly-lan-secret"}).status_code == 401
        assert phone_a.post("/lan/login", json={"password": "brand-new-lan-password"}).status_code == 200
        assert phone_a.get("/health").status_code == 200


def test_lan_phone_cannot_spoof_localhost_via_forwarded_headers(monkeypatch, tmp_path):
    app, _ = _make_lan_app(monkeypatch, tmp_path, lan_enabled=True)

    with _phone_client(app, ip="192.168.1.99") as phone:
        spoof_headers = {
            "X-Forwarded-For": "127.0.0.1",
            "X-Real-IP": "127.0.0.1",
            "Host": "127.0.0.1:8000",
        }
        res = phone.get("/entries", headers=spoof_headers)
        assert res.status_code == 401
        assert res.json()["error"]["code"] == "LAN_AUTH_REQUIRED"

        assert phone.post("/lan/login", json={"password": "nightly-lan-secret"}).status_code == 200
        res_authed = phone.get("/entries", headers=spoof_headers)
        assert res_authed.status_code == 403
        assert res_authed.json()["error"]["code"] == "PHONE_SCOPE_FORBIDDEN"


def test_phone_logout_and_desktop_revoke_all_sessions(monkeypatch, tmp_path):
    app, _ = _make_lan_app(monkeypatch, tmp_path, lan_enabled=True)

    with (
        _desktop_client(app) as desktop,
        _phone_client(app, ip="192.168.1.42") as phone_a,
        _phone_client(app, ip="192.168.1.43") as phone_b,
    ):
        assert phone_a.post("/lan/login", json={"password": "nightly-lan-secret"}).status_code == 200
        assert phone_b.post("/lan/login", json={"password": "nightly-lan-secret"}).status_code == 200

        # Phone A logs out; Phone B stays signed in.
        assert phone_a.post("/lan/logout").status_code == 200
        assert phone_a.get("/health").status_code == 401
        assert phone_b.get("/health").status_code == 200

        # Desktop revokes all remaining sessions.
        revoke = desktop.post("/lan/sessions/revoke")
        assert revoke.status_code == 200
        assert revoke.json()["revoked_sessions"] == 1
        assert phone_b.get("/health").status_code == 401


def test_live_https_server_serves_with_local_certificate(monkeypatch, tmp_path):
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]

    settings = Settings(
        journals_dir=str(tmp_path / "journals"),
        backend_port=port,
        lan_capture_enabled=True,
        lan_capture_host="127.0.0.1",
        lan_capture_password="nightly-lan-secret",
    )
    server_config = resolve_server_config(settings, lan_ips=["127.0.0.1"])
    monkeypatch.setattr(main, "check_llama_server", lambda *args, **kwargs: True)
    app = main.create_app(
        settings,
        transcriber_loader=lambda _s: _FakeTranscriber(),
    )

    config = uvicorn.Config(
        app,
        host=server_config.host,
        port=server_config.port,
        ssl_certfile=server_config.ssl_certfile,
        ssl_keyfile=server_config.ssl_keyfile,
        log_level="error",
        lifespan="on",
    )
    server = uvicorn.Server(config)
    thread = threading.Thread(target=server.run, daemon=True)
    thread.start()
    try:
        url = f"https://127.0.0.1:{port}/health"
        deadline = time.monotonic() + 10.0
        response = None
        ssl_context = ssl.create_default_context(cafile=server_config.ssl_certfile)
        while time.monotonic() < deadline:
            try:
                response = httpx.get(url, verify=ssl_context, timeout=1.0)
                if response.status_code == 200:
                    break
            except httpx.HTTPError:
                time.sleep(0.05)
        assert response is not None
        assert response.status_code == 200
        assert response.json()["status"] == "ready"
    finally:
        server.should_exit = True
        thread.join(timeout=5.0)
