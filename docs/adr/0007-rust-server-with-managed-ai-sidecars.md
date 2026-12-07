---
status: accepted
---

# Rewrite the laptop server in Rust with managed AI sidecars

The Python/FastAPI/`faster-whisper` backend is replaced side-by-side with a cross-platform Rust server (Windows and macOS from day one) running as a lightweight background/system-tray app with a minimal localhost UI for setup, pairing, device revocation, export, and fallback. Speech-to-text and LLM processing run as managed local sidecar processes (`whisper-server` and `llama-server`) spawned and monitored by the Rust app rather than linked in-process.

## Considered Options

- **Keep the Python backend** — fastest short-term path, but keeps a Python runtime/venv and `faster-whisper` dependency chain that is heavier to package as a native background tray app.
- **Embed `whisper-rs` (`whisper.cpp` bindings) in the Rust binary** — yields a single binary, but pulls a fragile C++/CUDA build toolchain into `cargo build` on Windows and couples Whisper crashes/upgrades to the server binary.
- **Build a second full native desktop UI** — unnecessary once the phone PWA is the primary daily interface.

## Consequences

- Sidecar isolation preserves ADR-0003's independent `/health` readiness and stage-specific error handling.
- Using cross-platform Rust crates (`axum`, `rustls`, `mdns-sd`, `tray-icon`) and platform-agnostic sidecar launchers means migrating from Windows to a Mac Studio later only requires a macOS build and Metal-enabled `whisper-server`/`llama-server` binaries.
- The Rust server is built side-by-side in this repo until parity against existing `journals/` and API contracts is verified, after which the Python `backend/` is removed.
