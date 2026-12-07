"""Application configuration loaded from the environment and ``.env``.

Field names mirror the variables documented in ``.env.example``; pydantic-settings
maps them case-insensitively (``whisper_model`` ← ``WHISPER_MODEL``).
"""

from __future__ import annotations

from functools import lru_cache

from pydantic import Field
from pydantic_settings import BaseSettings, SettingsConfigDict

# The browser stops capture at 10 minutes; the backend treats its own measurement
# as authoritative and rejects anything longer. This is a hard ceiling, not config.
MAX_RECORDING_SECONDS: float = 600.0

# Hard ceilings for HTTP request payloads to prevent unbounded buffering.
MAX_RECORDING_UPLOAD_BYTES: int = 50 * 1024 * 1024
MAX_JSON_BODY_BYTES: int = 1 * 1024 * 1024


class Settings(BaseSettings):
    """Runtime configuration for the backend."""

    model_config = SettingsConfigDict(
        env_file=".env",
        env_file_encoding="utf-8",
        extra="ignore",
    )

    # ─── llama.cpp (llama-server) ────────────────────────────────────────
    llama_server_url: str = "http://localhost:8080"
    llama_model: str = ""
    llama_temperature: float = 0.5

    # ─── Whisper ─────────────────────────────────────────────────────────
    whisper_model: str = "base"
    whisper_device: str = "auto"
    whisper_language: str = "en"
    min_recording_seconds: float = 2.0

    # ─── Storage ─────────────────────────────────────────────────────────
    journals_dir: str = "./journals"
    retain_audio: bool = False

    # ─── Journaling ──────────────────────────────────────────────────────
    day_boundary_hour: int = Field(default=4, ge=0, le=23)
    # Opt-in Weekly Reviews spanning Monday–Sunday Journal Days (off by default).
    weekly_reviews_enabled: bool = False

    # ─── Backend ─────────────────────────────────────────────────────────
    backend_host: str = "127.0.0.1"
    backend_port: int = 8000
    max_recording_upload_bytes: int = Field(default=MAX_RECORDING_UPLOAD_BYTES, ge=1)
    max_json_body_bytes: int = Field(default=MAX_JSON_BODY_BYTES, ge=1)

    # ─── Optional LAN phone capture (ADR 0004) ───────────────────────────
    # Off by default: when False, the server binds strictly to localhost.
    lan_capture_enabled: bool = False
    lan_capture_host: str = "0.0.0.0"
    # Shared LAN password (separate from any journal passphrase).
    lan_capture_password: str = ""
    # Directory for the local TLS certificate and hashed LAN password state.
    # Defaults to <journals_dir>/.lan when left blank.
    lan_state_dir: str = ""
    lan_session_ttl_seconds: int = Field(default=12 * 60 * 60, ge=60)


@lru_cache
def get_settings() -> Settings:
    """Return the process-wide settings, loaded once."""

    return Settings()
