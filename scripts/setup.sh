#!/usr/bin/env sh
set -eu

script_dir=$(dirname -- "$0")
repo_root=$(CDPATH= cd -- "$script_dir/.." && pwd)
cd "$repo_root"

if ! command -v cargo >/dev/null 2>&1; then
  echo "Rust/Cargo (edition 2024 / Rust 1.85+) is required. Install via https://rustup.rs and retry." >&2
  exit 1
fi

mkdir -p journals/.trash

if command -v whisper-server >/dev/null 2>&1; then
  echo "Found whisper-server: $(command -v whisper-server)"
else
  echo "Warning: whisper-server was not found on PATH. Transcription will be unavailable until WHISPER_SERVER_BIN or WHISPER_SERVER_URL is configured." >&2
fi

if command -v llama-server >/dev/null 2>&1; then
  echo "Found llama-server: $(command -v llama-server)"
else
  echo "Warning: llama-server was not found on PATH. Processing will be unavailable until LLAMA_SERVER_BIN or LLAMA_SERVER_URL is configured." >&2
fi

echo "Building Nightly Journal Rust server..."
cargo build --manifest-path server/Cargo.toml

echo "Setup complete. Copy .env.example to .env, then run: make start"
