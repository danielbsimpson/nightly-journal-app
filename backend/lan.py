"""Optional LAN phone capture over HTTPS (ADR 0004).

This module isolates the security boundary for optional local-network phone
capture:

* ``resolve_server_config`` guarantees that when ``lan_capture_enabled`` is
  ``False`` (the default), the backend binds strictly to loopback over HTTP.
* ``ensure_local_certificate`` generates and reuses a local self-signed X.509
  TLS certificate suitable for trusting once on iOS or Android.
* ``LanAuthManager`` stores a salted scrypt hash of the shared LAN password
  (separate from any journal passphrase) and tracks active phone sessions.
  Rotating the LAN password immediately invalidates every active phone session.
* ``is_loopback_host`` classifies peers strictly by TCP client IP so LAN phones
  cannot impersonate the desktop Author.
"""

from __future__ import annotations

import base64
import hashlib
import hmac
import ipaddress
import json
import os
import secrets
import socket
import threading
import time
from dataclasses import dataclass
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Any

from cryptography import x509
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.x509.oid import ExtendedKeyUsageOID, NameOID

from backend.config import Settings

_UTC = timezone.utc  # noqa: UP017

LAN_SESSION_COOKIE_NAME = "vj_phone_session"
MIN_LAN_PASSWORD_LENGTH = 8
MAX_LAN_PASSWORD_LENGTH = 128

_CERT_FILENAME = "lan-cert.pem"
_KEY_FILENAME = "lan-key.pem"
_AUTH_STATE_FILENAME = "lan-auth.json"
_CERT_VALIDITY_DAYS = 365
_CERT_RENEW_THRESHOLD_DAYS = 7

_SCRYPT_N = 2**14
_SCRYPT_R = 8
_SCRYPT_P = 1
_SCRYPT_DKLEN = 32


@dataclass(frozen=True)
class LocalCertificate:
    """Metadata and file paths for the locally generated LAN HTTPS certificate."""

    cert_path: Path
    key_path: Path
    fingerprint_sha256: str
    san_ips: tuple[str, ...]


@dataclass(frozen=True)
class ServerBindConfig:
    """Resolved network bind and TLS settings for the backend server."""

    host: str
    port: int
    use_https: bool
    ssl_certfile: str | None
    ssl_keyfile: str | None
    cert_fingerprint_sha256: str | None
    lan_urls: tuple[str, ...]


def lan_state_directory(settings: Settings) -> Path:
    """Return the directory storing local LAN TLS and password state."""

    if settings.lan_state_dir.strip():
        return Path(settings.lan_state_dir.strip())
    return Path(settings.journals_dir) / ".lan"


def is_loopback_host(host: str | None) -> bool:
    """Return True only when ``host`` is a loopback address or TestClient default."""

    if not host:
        return False
    normalized = host.strip().lower()
    if normalized in {"localhost", "testclient"}:
        return True
    # Strip IPv6 zone identifier if present (e.g. ::1%lo0)
    if "%" in normalized:
        normalized = normalized.split("%", 1)[0]
    try:
        addr = ipaddress.ip_address(normalized)
    except ValueError:
        return False
    if isinstance(addr, ipaddress.IPv6Address) and addr.ipv4_mapped is not None:
        return addr.ipv4_mapped.is_loopback
    return addr.is_loopback


def detect_lan_ipv4_addresses() -> list[str]:
    """Best-effort discovery of local non-loopback IPv4 addresses for this host."""

    discovered: list[str] = []

    def _add(candidate: str) -> None:
        try:
            addr = ipaddress.ip_address(candidate)
        except ValueError:
            return
        if (
            isinstance(addr, ipaddress.IPv4Address)
            and not addr.is_loopback
            and not addr.is_link_local
            and not addr.is_unspecified
            and str(addr) not in discovered
        ):
            discovered.append(str(addr))

    # Primary outbound interface IP (no packets are sent over UDP connect).
    try:
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
            sock.connect(("192.0.2.1", 80))
            _add(sock.getsockname()[0])
    except OSError:
        pass

    try:
        for info in socket.getaddrinfo(socket.gethostname(), None, socket.AF_INET):
            _add(info[4][0])
    except OSError:
        pass

    return discovered


def _format_fingerprint(cert: x509.Certificate) -> str:
    digest = cert.fingerprint(hashes.SHA256())
    return ":".join(f"{byte:02X}" for byte in digest)


def _extract_san_ips(cert: x509.Certificate) -> set[str]:
    try:
        san = cert.extensions.get_extension_for_class(x509.SubjectAlternativeName).value
    except x509.ExtensionNotFound:
        return set()
    return {str(addr) for addr in san.get_values_for_type(x509.IPAddress)}


def _existing_cert_is_usable(
    cert_path: Path,
    key_path: Path,
    required_ips: set[str],
) -> LocalCertificate | None:
    if not (cert_path.is_file() and key_path.is_file()):
        return None
    try:
        cert = x509.load_pem_x509_certificate(cert_path.read_bytes())
        serialization.load_pem_private_key(key_path.read_bytes(), password=None)
    except (OSError, ValueError, TypeError):
        return None

    now = datetime.now(_UTC)
    if cert.not_valid_after_utc <= now + timedelta(days=_CERT_RENEW_THRESHOLD_DAYS):
        return None

    san_ips = _extract_san_ips(cert)
    if not required_ips.issubset(san_ips):
        return None

    return LocalCertificate(
        cert_path=cert_path,
        key_path=key_path,
        fingerprint_sha256=_format_fingerprint(cert),
        san_ips=tuple(sorted(san_ips)),
    )


def ensure_local_certificate(
    cert_dir: Path,
    *,
    lan_ips: list[str] | None = None,
) -> LocalCertificate:
    """Load or generate a local self-signed TLS certificate for LAN HTTPS."""

    cert_dir.mkdir(parents=True, exist_ok=True)
    cert_path = cert_dir / _CERT_FILENAME
    key_path = cert_dir / _KEY_FILENAME

    ip_list = list(lan_ips) if lan_ips is not None else detect_lan_ipv4_addresses()
    required_ips = {"127.0.0.1", "::1"}
    parsed_ips: list[ipaddress.IPv4Address | ipaddress.IPv6Address] = [
        ipaddress.IPv4Address("127.0.0.1"),
        ipaddress.IPv6Address("::1"),
    ]
    for raw_ip in ip_list:
        try:
            addr = ipaddress.ip_address(raw_ip)
        except ValueError:
            continue
        if str(addr) not in required_ips:
            required_ips.add(str(addr))
            parsed_ips.append(addr)

    existing = _existing_cert_is_usable(cert_path, key_path, required_ips)
    if existing is not None:
        return existing

    private_key = ec.generate_private_key(ec.SECP256R1())
    subject = issuer = x509.Name(
        [
            x509.NameAttribute(NameOID.ORGANIZATION_NAME, "Nightly Journal"),
            x509.NameAttribute(NameOID.COMMON_NAME, "Nightly Journal Local LAN"),
        ]
    )

    dns_names: list[str] = ["localhost"]
    hostname = socket.gethostname().strip()
    if hostname and hostname.lower() != "localhost":
        dns_names.append(hostname)
        if "." not in hostname:
            dns_names.append(f"{hostname}.local")

    san_entries: list[x509.GeneralName] = [x509.DNSName(name) for name in dns_names]
    san_entries.extend(x509.IPAddress(addr) for addr in parsed_ips)

    now = datetime.now(_UTC)
    cert = (
        x509.CertificateBuilder()
        .subject_name(subject)
        .issuer_name(issuer)
        .public_key(private_key.public_key())
        .serial_number(x509.random_serial_number())
        .not_valid_before(now - timedelta(minutes=5))
        .not_valid_after(now + timedelta(days=_CERT_VALIDITY_DAYS))
        .add_extension(x509.BasicConstraints(ca=True, path_length=0), critical=True)
        .add_extension(
            x509.KeyUsage(
                digital_signature=True,
                content_commitment=False,
                key_encipherment=False,
                data_encipherment=False,
                key_agreement=False,
                key_cert_sign=True,
                crl_sign=True,
                encipher_only=False,
                decipher_only=False,
            ),
            critical=True,
        )
        .add_extension(
            x509.ExtendedKeyUsage([ExtendedKeyUsageOID.SERVER_AUTH]),
            critical=False,
        )
        .add_extension(x509.SubjectAlternativeName(san_entries), critical=False)
        .sign(private_key=private_key, algorithm=hashes.SHA256())
    )

    key_pem = private_key.private_bytes(
        encoding=serialization.Encoding.PEM,
        format=serialization.PrivateFormat.PKCS8,
        encryption_algorithm=serialization.NoEncryption(),
    )
    cert_pem = cert.public_bytes(serialization.Encoding.PEM)

    key_path.write_bytes(key_pem)
    cert_path.write_bytes(cert_pem)
    try:
        os.chmod(key_path, 0o600)
    except OSError:
        pass

    return LocalCertificate(
        cert_path=cert_path,
        key_path=key_path,
        fingerprint_sha256=_format_fingerprint(cert),
        san_ips=tuple(sorted(required_ips)),
    )


def resolve_server_config(
    settings: Settings,
    *,
    lan_ips: list[str] | None = None,
) -> ServerBindConfig:
    """Resolve the bind host, port, and TLS files for starting the backend.

    When ``settings.lan_capture_enabled`` is ``False`` (the default), the host
    is forced to loopback regardless of ``settings.backend_host`` so the journal
    archive is never exposed to the local network by accident.
    """

    if not settings.lan_capture_enabled:
        host = "::1" if settings.backend_host.strip() == "::1" else "127.0.0.1"
        return ServerBindConfig(
            host=host,
            port=settings.backend_port,
            use_https=False,
            ssl_certfile=None,
            ssl_keyfile=None,
            cert_fingerprint_sha256=None,
            lan_urls=(),
        )

    effective_ips = list(lan_ips) if lan_ips is not None else detect_lan_ipv4_addresses()
    cert = ensure_local_certificate(lan_state_directory(settings), lan_ips=effective_ips)
    bind_host = settings.lan_capture_host.strip() or "0.0.0.0"
    urls = tuple(f"https://{ip}:{settings.backend_port}" for ip in effective_ips)
    return ServerBindConfig(
        host=bind_host,
        port=settings.backend_port,
        use_https=True,
        ssl_certfile=str(cert.cert_path),
        ssl_keyfile=str(cert.key_path),
        cert_fingerprint_sha256=cert.fingerprint_sha256,
        lan_urls=urls,
    )


def certificate_trust_instructions(
    *,
    lan_urls: list[str] | tuple[str, ...],
    fingerprint_sha256: str | None,
    port: int = 8000,
) -> dict[str, Any]:
    """Return clear in-app instructions for trusting the local cert once on a phone."""

    primary_url = lan_urls[0] if lan_urls else f"https://<your-computer-lan-ip>:{port}"
    return {
        "summary": (
            "Your phone browser needs to trust this computer's locally generated "
            "HTTPS certificate once so microphone recording works securely over your LAN."
        ),
        "primary_url": primary_url,
        "cert_download_path": "/lan/certificate",
        "fingerprint_sha256": fingerprint_sha256,
        "ios": [
            f"On your iPhone (same Wi-Fi), open Safari and go to {primary_url}/lan/certificate.",
            "Allow the configuration profile download when prompted.",
            "Open Settings → General → VPN & Device Management and install 'Nightly Journal Local LAN'.",
            "Open Settings → General → About → Certificate Trust Settings and enable full trust for 'Nightly Journal Local LAN'.",
            f"Verify the SHA-256 fingerprint matches, then open {primary_url} in Safari and sign in with your LAN password.",
        ],
        "android": [
            f"On your Android phone (same Wi-Fi), open Chrome and download the certificate from {primary_url}/lan/certificate.",
            "Open Settings → Security & privacy → More security & privacy → Encryption & credentials → Install a certificate → CA certificate.",
            "Confirm the warning and select the downloaded nightly-journal-lan.crt file.",
            f"Verify the SHA-256 fingerprint matches, then open {primary_url} in Chrome and sign in with your LAN password.",
        ],
    }


def _hash_password(password: str, salt: bytes) -> str:
    derived = hashlib.scrypt(
        password.encode("utf-8"),
        salt=salt,
        n=_SCRYPT_N,
        r=_SCRYPT_R,
        p=_SCRYPT_P,
        dklen=_SCRYPT_DKLEN,
    )
    return base64.b64encode(derived).decode("ascii")


@dataclass
class _PhoneSession:
    password_version: int
    expires_at: float


class LanAuthManager:
    """Manages the shared LAN password hash and active phone capture sessions.

    Changing the LAN password increments ``password_version`` and clears every
    active session immediately so all phones are signed out at once.
    """

    def __init__(
        self,
        state_dir: Path,
        *,
        initial_password: str = "",
        session_ttl_seconds: int = 12 * 60 * 60,
    ) -> None:
        self._state_dir = state_dir
        self._state_file = state_dir / _AUTH_STATE_FILENAME
        self._session_ttl_seconds = session_ttl_seconds
        self._lock = threading.Lock()
        self._salt: bytes | None = None
        self._password_hash: str | None = None
        self._password_version: int = 0
        self._sessions: dict[str, _PhoneSession] = {}

        self._load_state()
        if initial_password and not self.is_password_configured():
            self.set_password(initial_password)

    def _load_state(self) -> None:
        if not self._state_file.is_file():
            return
        try:
            data = json.loads(self._state_file.read_text(encoding="utf-8"))
            salt_b64 = data.get("salt")
            pw_hash = data.get("password_hash")
            version = int(data.get("password_version", 0))
            if isinstance(salt_b64, str) and isinstance(pw_hash, str) and version >= 1:
                self._salt = base64.b64decode(salt_b64.encode("ascii"))
                self._password_hash = pw_hash
                self._password_version = version
        except (OSError, ValueError, TypeError, json.JSONDecodeError):
            self._salt = None
            self._password_hash = None
            self._password_version = 0

    def _save_state(self) -> None:
        self._state_dir.mkdir(parents=True, exist_ok=True)
        payload = {
            "salt": base64.b64encode(self._salt).decode("ascii") if self._salt else None,
            "password_hash": self._password_hash,
            "password_version": self._password_version,
        }
        tmp_path = self._state_file.with_suffix(".json.tmp")
        tmp_path.write_text(json.dumps(payload, indent=2), encoding="utf-8")
        try:
            os.chmod(tmp_path, 0o600)
        except OSError:
            pass
        os.replace(tmp_path, self._state_file)

    def is_password_configured(self) -> bool:
        with self._lock:
            return self._salt is not None and self._password_hash is not None

    @property
    def password_version(self) -> int:
        with self._lock:
            return self._password_version

    def set_password(self, new_password: str) -> int:
        """Set or rotate the shared LAN password and sign out all active phones.

        Returns the number of active phone sessions that were invalidated.
        """

        if len(new_password) < MIN_LAN_PASSWORD_LENGTH:
            raise ValueError(
                f"LAN password must be at least {MIN_LAN_PASSWORD_LENGTH} characters."
            )
        if len(new_password) > MAX_LAN_PASSWORD_LENGTH:
            raise ValueError(
                f"LAN password must be at most {MAX_LAN_PASSWORD_LENGTH} characters."
            )
        if not new_password.strip():
            raise ValueError("LAN password must not be blank.")

        with self._lock:
            self._prune_expired_locked()
            revoked = len(self._sessions)
            self._sessions.clear()
            self._salt = secrets.token_bytes(16)
            self._password_hash = _hash_password(new_password, self._salt)
            self._password_version += 1
            self._save_state()
            return revoked

    def _verify_password_locked(self, candidate: str) -> bool:
        if self._salt is None or self._password_hash is None:
            return False
        candidate_hash = _hash_password(candidate, self._salt)
        return hmac.compare_digest(candidate_hash, self._password_hash)

    def verify_password(self, candidate: str) -> bool:
        with self._lock:
            return self._verify_password_locked(candidate)

    def create_session(self, password: str) -> str | None:
        """Verify ``password`` and issue a new phone session token, or return None."""

        with self._lock:
            if not self._verify_password_locked(password):
                return None
            self._prune_expired_locked()
            token = secrets.token_urlsafe(32)
            self._sessions[token] = _PhoneSession(
                password_version=self._password_version,
                expires_at=time.monotonic() + self._session_ttl_seconds,
            )
            return token

    def validate_session(self, token: str | None) -> bool:
        if not token:
            return False
        with self._lock:
            self._prune_expired_locked()
            session = self._sessions.get(token)
            if session is None:
                return False
            if session.password_version != self._password_version:
                self._sessions.pop(token, None)
                return False
            return True

    def revoke_session(self, token: str | None) -> None:
        if not token:
            return
        with self._lock:
            self._sessions.pop(token, None)

    def revoke_all_sessions(self) -> int:
        with self._lock:
            self._prune_expired_locked()
            revoked = len(self._sessions)
            self._sessions.clear()
            return revoked

    def active_session_count(self) -> int:
        with self._lock:
            self._prune_expired_locked()
            return len(self._sessions)

    def _prune_expired_locked(self) -> None:
        now = time.monotonic()
        expired = [
            token
            for token, session in self._sessions.items()
            if session.expires_at <= now
            or session.password_version != self._password_version
        ]
        for token in expired:
            self._sessions.pop(token, None)



_PHONE_PUBLIC_STATIC_PATHS = frozenset(
    {"/", "/index.html", "/style.css", "/app.js", "/favicon.ico"}
)
_PHONE_PUBLIC_API_ROUTES = frozenset(
    {
        ("GET", "/lan/session"),
        ("GET", "/lan/certificate"),
        ("POST", "/lan/login"),
        ("POST", "/lan/logout"),
    }
)
_PHONE_ALLOWED_CAPTURE_ROUTES = frozenset(
    {
        ("GET", "/health"),
        ("GET", "/prompts"),
        ("POST", "/transcribe"),
        ("POST", "/process"),
        ("POST", "/entries"),
    }
)


def _extract_cookie(headers: Any, cookie_name: str) -> str | None:
    for header_name, header_value in headers:
        if header_name.lower() != b"cookie":
            continue
        raw = header_value.decode("latin-1")
        for part in raw.split(";"):
            name, sep, value = part.strip().partition("=")
            if sep and name.strip() == cookie_name:
                return value.strip()
    return None


class LanPhoneAccessMiddleware:
    """Enforce HTTPS, LAN password auth, and strict capture-only scoping for phones.

    Loopback peers (the desktop Author) pass through untouched. Every non-loopback
    peer is classified strictly by its TCP peer IP (never ``X-Forwarded-For``)
    and restricted to the phone capture allowlist.
    """

    def __init__(
        self,
        app: Any,
        *,
        lan_enabled: bool,
        auth_manager: LanAuthManager,
    ) -> None:
        self.app = app
        self.lan_enabled = lan_enabled
        self.auth_manager = auth_manager

    async def __call__(self, scope: dict[str, Any], receive: Any, send: Any) -> None:
        if scope["type"] != "http":
            await self.app(scope, receive, send)
            return

        client = scope.get("client")
        client_host = client[0] if client else None
        if is_loopback_host(client_host):
            await self.app(scope, receive, send)
            return

        from backend.errors import error_response

        if not self.lan_enabled:
            response = error_response(
                403,
                code="LAN_DISABLED",
                message="LAN phone capture is disabled on this desktop.",
                retryable=False,
            )
            await response(scope, receive, send)
            return

        if scope.get("scheme") != "https":
            response = error_response(
                403,
                code="HTTPS_REQUIRED",
                message="LAN phone capture requires HTTPS.",
                retryable=False,
            )
            await response(scope, receive, send)
            return

        method = str(scope.get("method", "GET")).upper()
        path = str(scope.get("path", "/"))

        is_static = method in {"GET", "HEAD"} and path in _PHONE_PUBLIC_STATIC_PATHS
        is_public_api = (method, path) in _PHONE_PUBLIC_API_ROUTES

        if not is_static and not is_public_api:
            token = _extract_cookie(scope.get("headers", ()), LAN_SESSION_COOKIE_NAME)
            if not self.auth_manager.validate_session(token):
                response = error_response(
                    401,
                    code="LAN_AUTH_REQUIRED",
                    message="Sign in with your LAN password to capture from your phone.",
                    retryable=False,
                )
                await response(scope, receive, send)
                return

            if (method, path) not in _PHONE_ALLOWED_CAPTURE_ROUTES:
                response = error_response(
                    403,
                    code="PHONE_SCOPE_FORBIDDEN",
                    message="Phone sessions can only record, review a Draft, and save an Entry.",
                    retryable=False,
                )
                await response(scope, receive, send)
                return

        async def send_no_store(message: dict[str, Any]) -> None:
            if message.get("type") == "http.response.start":
                headers = [
                    (k, v)
                    for k, v in message.get("headers", [])
                    if k.lower() != b"cache-control"
                ]
                headers.append((b"cache-control", b"no-store"))
                message = {**message, "headers": headers}
            await send(message)

        await self.app(scope, receive, send_no_store)
