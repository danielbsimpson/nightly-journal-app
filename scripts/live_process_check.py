"""Live smoke test for process_transcript against a running llama-server.

Usage: python scripts/live_process_check.py <model-label>
Temporary Phase 4 verification helper.
"""

import json
import sys
import time

from backend.config import Settings
from backend.llm import process_transcript

TRANSCRIPT = (
    "So today was honestly kind of a mess, um, I woke up late because I stayed up "
    "doomscrolling again which I keep saying I'll stop doing. Work was fine I guess, "
    "the standup ran long and I got pulled into a meeting about the migration project "
    "that I really didn't need to be in. But then in the afternoon I actually got into "
    "a good flow state and finished the API endpoint I'd been stuck on for two days, "
    "which felt amazing honestly. Oh and I called my mom on the walk home, she's doing "
    "better after the surgery which is a big relief. I want to remember to send her "
    "those photos from the lake trip, and I should really book that dentist appointment "
    "I've been putting off for like a month now. Overall feeling pretty good about "
    "things, tired but good."
)

EXISTING_TAGS = ["work", "family", "health", "sleep"]


def main() -> None:
    label = sys.argv[1] if len(sys.argv) > 1 else "unknown-model"
    settings = Settings(_env_file=None)
    start = time.monotonic()
    draft = process_transcript(TRANSCRIPT, settings, existing_tags=EXISTING_TAGS)
    elapsed = time.monotonic() - start
    print(f"=== {label} ({elapsed:.1f}s) ===")
    print(json.dumps(draft.model_dump(mode="json"), indent=2))


if __name__ == "__main__":
    main()
