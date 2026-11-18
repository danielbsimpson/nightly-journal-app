#!/usr/bin/env sh
set -eu

script_dir=$(dirname -- "$0")
repo_root=$(CDPATH= cd -- "$script_dir/.." && pwd)
cd "$repo_root"

python_command=${PYTHON:-python3}
if ! command -v "$python_command" >/dev/null 2>&1; then
  echo "Python 3.10 or newer is required. Install Python and retry." >&2
  exit 1
fi

if ! "$python_command" -c 'import sys; raise SystemExit(sys.version_info < (3, 10))'; then
  echo "Python 3.10 or newer is required." >&2
  exit 1
fi

if [ ! -x .venv/bin/python ]; then
  "$python_command" -m venv .venv
fi

.venv/bin/python -m pip install -r requirements.txt
mkdir -p journals/.trash

if command -v llama-server >/dev/null 2>&1; then
  echo "Found llama-server: $(command -v llama-server)"
else
  echo "Warning: llama-server was not found on PATH. Processing will be unavailable until it is installed and running." >&2
fi

echo "Setup complete. Configure .env, then run: make start"
