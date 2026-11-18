"""Remove generated development caches without touching journal data or the venv."""

from __future__ import annotations

import shutil
from pathlib import Path


ROOT = Path(__file__).resolve().parent.parent


def main() -> None:
    removed = []
    for relative_path in (".pytest_cache", ".ruff_cache"):
        path = ROOT / relative_path
        if path.is_dir():
            shutil.rmtree(path)
            removed.append(relative_path)

    backend_dir = ROOT / "backend"
    for path in backend_dir.rglob("__pycache__"):
        if path.is_dir():
            shutil.rmtree(path)
            removed.append(path.relative_to(ROOT).as_posix())

    print("Removed development caches." if removed else "No development caches to remove.")


if __name__ == "__main__":
    main()
