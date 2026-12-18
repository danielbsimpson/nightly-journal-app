# Voice Journal (Nightly Journal)

A local-first journaling app that turns your spoken thoughts into structured, searchable journal entries. Speak into your iPhone (or desktop browser), let `whisper-server` transcribe and `llama-server` summarize, tag, and organize everything — running entirely on your own laptop via a single cross-platform Rust server and embedded iOS PWA.

```
iPhone PWA / Browser → Rust Laptop Server (HTTPS + mDNS) → whisper-server (STT) → llama-server (LLM) → Local journals/
```

No cloud. No subscriptions. Everything stays on your machine — see [Privacy & Threat Model](#privacy--threat-model) for exact guarantees and boundaries.

---

## What It Does

1. **Record** — open the installed iOS PWA (or local web UI), optionally pick a **Prompt**, hit record, and speak freely
2. **Transcribe** — `whisper-server` converts speech to text locally; the Recording is discarded immediately after transcription
3. **Process** — `llama-server` reads the Transcript and produces an unsaved **Draft** containing:
   - A clean, first-person **Summary**
   - A meaningful **Title**
   - A **Mood** from a fixed vocabulary (`grateful`, `excited`, `hopeful`, `reflective`, `neutral`, `anxious`, `frustrated`, `sad`)
   - **Tags** (reusing your existing vocabulary where it fits)
   - Any **Action Items** you mentioned
4. **Review & save** — review or tweak any derived field, then commit it to your local `journals/` folder (or discard it)
5. **Revisit & reflect** — browse by **Journal Day**, search or filter by Mood/Tag, view **Insights** (Mood valence trends, frequent Tags, non-gamified **Streaks**), and opt into **Weekly Reviews**

The Draft lives in memory until you save it. Once saved, the verbatim **Transcript** is never altered.

---

## Features

- **Cross-platform Rust laptop server** (`axum`, `rustls`, `mdns-sd`, `tray-icon`) for Windows and macOS with a native system tray app and localhost Admin UI (`/admin`)
- **Embedded zero-build iOS PWA** — installable to the iPhone Home Screen with safe-area bottom tabs (`Entries`, `Record`, `Insights`, `Settings`), strictly online-only with zero Entry/Recording browser storage
- **Managed AI sidecars** — supervises `whisper-server` and `llama-server` independently so an LLM outage never blocks recording or transcription ([ADR-0003](./docs/adr/0003-stage-specific-readiness-and-process-errors.md), [ADR-0007](./docs/adr/0007-rust-server-with-managed-ai-sidecars.md))
- **Local Root CA, HTTPS & mDNS `.local` discovery** — one-time iOS `.mobileconfig` Root CA trust for full HTTPS + microphone access over LAN, plus a manual Server URL override for Tailscale ([ADR-0006](./docs/adr/0006-full-featured-ios-pwa-with-qr-pairing.md))
- **One-time QR pairing & instant revocation** — pair phones from localhost `/admin` with long-lived revocable `HttpOnly; Secure` cookies (and `Authorization: Bearer` support for future native clients)
- **Opt-in passphrase encryption at rest** — Argon2id + XChaCha20-Poly1305 with RAM-only key material, slug-free `.enc` files, idle auto-lock, and OS sleep/suspend auto-lock ([ADR-0005](./docs/adr/0005-passphrase-encryption-without-recovery.md))
- **Plain JSON storage & recoverable deletes** — unencrypted mode uses human-readable `YYYY-MM-DD_slug_ab12cd34.json` files ([ADR-0001](./docs/adr/0001-entry-filename-identity.md)); deleted Entries move to `journals/.trash/`. Open Trash on the Entries tab to restore one. The Journal Day calendar marks saved days and works alongside search, Mood and Tag filters.
- **Portable plaintext export** — export from localhost in JSON, Markdown, ZIP, plain text, or PDF (Entries with their Prompts, plus saved Weekly Reviews; see [docs/export-schema.md](./docs/export-schema.md))
- **Insights & opt-in Weekly Reviews** — Mood valence trends, frequent Tags, Streaks respecting `DAY_BOUNDARY_HOUR` ([ADR-0002](./docs/adr/0002-journal-day-boundary.md)), and Monday–Sunday model interpretations stored separately from Entries

---

## Requirements

- **OS:** Windows or macOS (Linux also supported in `--no-tray` headless mode)
- **Rust:** 1.85+ (Rust edition 2024, via [rustup](https://rustup.rs))
- **AI sidecars:**
  - [`whisper.cpp`](https://github.com/ggml-org/whisper.cpp) (`whisper-server`) for local speech-to-text
  - [`llama.cpp`](https://github.com/ggml-org/llama.cpp) (`llama-server`) for local LLM processing
- **Node.js (optional, for E2E tests):** Node 20+ and Chrome/Edge for the mobile-viewport CDP acceptance suite

---

## Project Structure

```
nightly-journal-app/
├── server/
│   ├── Cargo.toml                  # Rust server crate (edition 2024)
│   ├── src/
│   │   ├── main.rs                 # Native system tray + HTTPS/mDNS/sleep-lock entrypoint
│   │   ├── router.rs               # Axum REST API, auth/vault middleware, CORS, exports
│   │   ├── config.rs               # Environment & .env configuration
│   │   ├── models.rs               # Entry, Draft, Insights, WeeklyReview domain models
│   │   ├── journal.rs              # Plaintext/encrypted Entry persistence & Journal Day math
│   │   ├── index.rs                # In-memory Entry index & Insights/Streak aggregation
│   │   ├── vault.rs                # Opt-in Argon2id + XChaCha20-Poly1305 encryption
│   │   ├── auth.rs                 # One-time QR pairing & revocable device sessions
│   │   ├── tls.rs                  # Local Root CA, leaf cert & iOS .mobileconfig generator
│   │   ├── mdns.rs                 # .local mDNS advertisement
│   │   ├── sidecar.rs              # Managed whisper-server / llama-server supervisor
│   │   ├── stt.rs                  # whisper-server client & duration validation
│   │   ├── llm.rs                  # llama-server client with JSON-schema repair retry
│   │   ├── weekly_reviews.rs       # Opt-in Monday–Sunday Weekly Review lifecycle
│   │   ├── export.rs               # JSON, Markdown, ZIP, text, and PDF exporters
│   │   ├── tray.rs                 # Cross-platform native system tray controller
│   │   ├── sleep.rs                # OS sleep/suspend auto-lock observer
│   │   ├── pwa.rs                  # Embedded iOS PWA asset server
│   │   └── admin.rs                # Embedded localhost Admin UI asset server
│   ├── pwa/                        # Embedded zero-build iOS PWA (HTML/CSS/ES modules/icons)
│   ├── admin/                      # Embedded localhost Admin UI (pairing, encryption, export)
│   └── tests/                      # Rust integration/parity tests & mobile CDP suite
├── journals/                       # Your Entries live here (gitignored)
│   └── .trash/                     # Deleted Entries, kept for recovery
├── docs/
│   ├── adr/                        # Architecture decision records
│   └── iphone-verification-checklist.md
├── scripts/
│   ├── setup.sh                    # Setup helper (macOS / Linux)
│   ├── setup.ps1                   # Setup helper (Windows PowerShell)
│   └── dev.ps1                     # Dev & test launcher (Windows PowerShell)
├── Makefile
├── .env.example
├── GLOSSARY.md                     # Project vocabulary — read this first
└── README.md
```

---

## Quickstart

### 1. Build the Rust server

```bash
# macOS / Linux
sh scripts/setup.sh
cp .env.example .env
```

```powershell
# Windows PowerShell
.\scripts\setup.ps1
Copy-Item .env.example .env
```

### 2. Configure AI sidecars

Either run `whisper-server` and `llama-server` manually on the URLs in `.env`, or set `WHISPER_SERVER_BIN` / `LLAMA_SERVER_BIN` (and `*_ARGS`) in `.env` so the Rust server spawns and supervises them automatically:

```bash
# Example external sidecars
whisper-server -m /path/to/ggml-base.bin --port 8178
llama-server -m /path/to/model.gguf --port 8080 --jinja
```

### 3. Start the server

```bash
# macOS / Linux
make start          # System tray mode
make headless       # Headless mode (--no-tray)
```

```powershell
# Windows PowerShell
.\scripts\dev.ps1 start      # System tray mode
.\scripts\dev.ps1 headless   # Headless mode (--no-tray)
```

Open the localhost Admin UI at `https://127.0.0.1:8000/admin` (or `http://127.0.0.1:8000/admin` if `TLS_ENABLED=false`) to inspect sidecar readiness, pair your iPhone via QR code, enable optional passphrase encryption, or export your journal.

### 4. Pair and verify on a real iPhone

Follow the step-by-step [Windows + Real iPhone Manual Verification Checklist](./docs/iphone-verification-checklist.md) for setting `BACKEND_HOST=0.0.0.0`, trusting the Local Root CA `.mobileconfig` profile, installing the Home Screen PWA, testing LAN microphone recording over `.local`, and verifying sleep auto-lock & device revocation.

---

## Configuration

See [`.env.example`](./.env.example) for the complete list of environment variables:

| Variable | Default | Purpose |
|---|---|---|
| `WHISPER_SERVER_URL` | `http://127.0.0.1:8178` | URL of `whisper-server` |
| `WHISPER_SERVER_BIN` / `_ARGS` | *(empty)* | Optional binary + args to supervise automatically |
| `LLAMA_SERVER_URL` | `http://127.0.0.1:8080` | URL of `llama-server` |
| `LLAMA_SERVER_BIN` / `_ARGS` | *(empty)* | Optional binary + args to supervise automatically |
| `JOURNALS_DIR` | `./journals` | Directory storing Entries, `.trash/`, `.weekly-reviews/`, `.auth/` |
| `DAY_BOUNDARY_HOUR` | `4` | Local hour dividing Journal Days (04:00 → 04:00) |
| `WEEKLY_REVIEWS_ENABLED` | `false` | Default opt-in state for Weekly Reviews |
| `BACKEND_HOST` / `BACKEND_PORT` | `127.0.0.1` / `8000` | Bind address (`0.0.0.0` to accept LAN/iPhone connections) |
| `TLS_ENABLED` / `TLS_CERT_DIR` | `true` / `./certs` | Local Root CA & HTTPS leaf certificate |
| `MDNS_ENABLED` / `MDNS_HOSTNAME` | `true` / `nightly-journal.local` | `.local` mDNS advertisement |
| `PAIRING_TOKEN_TTL_SECS` | `300` | One-time QR pairing token expiry |
| `IDLE_LOCK_SECS` | `900` | Inactivity auto-lock timeout when encryption is enabled |
| `TRAY_ENABLED` | `true` | Enable native system tray (override with `--no-tray`) |

The Mood vocabulary is deliberately **not** configurable — see [Mood vocabulary](#mood-vocabulary).

---

## API Reference

| Endpoint | Method | Description |
|---|---|---|
| `/health` | GET | HTTP 200 when responsive; independent transcription and processing readiness |
| `/setup/ca.mobileconfig`, `/setup/ca.crt` | GET | Download the Local Root CA profile (iOS) or PEM certificate |
| `/auth/pair`, `/auth/session` | POST, GET | Exchange a one-time QR pairing token for a revocable device session; inspect session |
| `/vault/status`, `/vault/unlock`, `/vault/lock` | GET, POST | Inspect encryption status, unlock in RAM, or immediately lock & wipe index |
| `/prompts` | GET | List optional pre-recording Prompts |
| `/transcribe` | POST | Upload `audio` multipart field → returns Transcript + measured `audio_duration_seconds` |
| `/process` | POST | Send Transcript → returns an unsaved **Draft** (never writes to disk) |
| `/entries` | POST, GET | Save a reviewed Draft as an Entry; list Entry metadata (`q`, `mood`, `tag` filters) |
| `/entries/{id}` | GET, PATCH, DELETE | Read full Entry, edit derived fields (never Transcript), or move to `.trash/` |
| `/entries/{id}/reprocess` | POST | Re-run `llama-server` on a saved Entry's stored Transcript → returns a new unsaved Draft |
| `/tags` | GET | Unique Tags ordered by frequency, then alphabetically |
| `/trash`, `/trash/{id}/restore` | GET, POST | Browse deleted Entries and restore one without overwriting existing writing |
| `/insights` | GET | Filter by inclusive Journal Days with `start` and `end` or recent `days`. Current Streak always uses the full journal. |
| `/admin/api/import` | POST | Localhost-only [backup preview and confirmation](./docs/export-schema.md#importing-a-backup) |
| `/weekly-reviews`, `/weekly-reviews/sync` | GET, POST | List Weekly Reviews and catch up completed Monday–Sunday weeks |
| `/weekly-reviews/settings` | GET, PUT | Read or toggle opt-in Weekly Reviews |
| `/weekly-reviews/{week_start}/regenerate`, `DELETE` | POST, DELETE | Regenerate (requires `confirmed: true`) or trash a Weekly Review |
| `/export`, `/entries/{id}/export` | GET | Localhost-only plaintext export (`json`, `markdown`, `zip`, `text`, `pdf`) |
| `/admin` & `/admin/api/*` | GET, POST, PUT, DELETE | Localhost-only Admin UI, QR pairing, device revocation, encryption management |

All error responses use a consistent, Author-safe envelope: `{ "error": { "code": "...", "message": "...", "retryable": true|false } }` (plus `"fields"` on `422 VALIDATION_ERROR`).

---

## Mood Vocabulary

Mood is a closed set fixed in code so the mood chart keeps a stable axis across every Entry ever written:

| Mood | Valence |
|---|---|
| `grateful`, `excited`, `hopeful` | `+1` |
| `reflective`, `neutral` | `0` |
| `anxious`, `frustrated`, `sad` | `-1` |

---

## Privacy & Threat Model

- **Local-only:** no Recording, Transcript, or Entry ever leaves your local network (or your laptop if `BACKEND_HOST=127.0.0.1`). Recordings are transient and never stored.
- **Stateless phone client:** the iOS PWA never caches Entries, Transcripts, Recordings, or passphrases in `localStorage`, `sessionStorage`, `IndexedDB`, or Cache Storage (only an optional manual Server URL override is stored if configured).
- **Device trust boundary:** remote LAN access requires one-time QR pairing over HTTPS using the laptop's Local Root CA; paired devices can be revoked immediately from localhost `/admin`. Admin and plaintext export routes are restricted to loopback (`127.0.0.1` / `::1`).
- **Opt-in encryption at rest:** when enabled in `/admin`, Entries and Weekly Reviews are encrypted with Argon2id + XChaCha20-Poly1305 using slug-free `.enc` filenames. The derived key lives strictly in RAM and is zeroized on explicit lock, idle timeout, OS sleep/suspend, or server shutdown. There is no passphrase recovery.

---

## Testing

```bash
# macOS / Linux
make test          # All Rust unit, integration, and parity tests
make test-pwa      # Mobile-viewport (390x844) headless Chrome/Edge CDP acceptance suite
make check         # Cargo clippy across all targets
```

```powershell
# Windows PowerShell
.\scripts\dev.ps1 test
.\scripts\dev.ps1 test-pwa
.\scripts\dev.ps1 check
```

All tests use isolated temporary `journals/` directories and mock AI sidecars — no model downloads or live `whisper-server`/`llama-server` instances are required.

---

## Contributing

Read [GLOSSARY.md](./GLOSSARY.md) before contributing — terms like *Entry*, *Draft*, *Transcript*, *Prompt*, *Weekly Review*, and *Journal Day* have precise meanings here. Architectural decisions are recorded in [docs/adr/](./docs/adr/).

---

## License

MIT — free to use, modify, and distribute. No warranty implied.

---

> *"The act of writing is the act of discovering what you believe."* — Flannery O'Connor
