# Export formats

Exports are available from localhost only (`GET /export`, `GET /entries/{id}/export`) and are always plaintext, even when passphrase encryption is on (the journal must be unlocked). They contain only **saved** Entries and **saved** Weekly Reviews: Drafts are never written to disk, and anything in `.trash/` or `.weekly-reviews/.trash/` is never exported.

Saved Weekly Reviews are exported whether or not Weekly Review generation is currently enabled.

## Bulk JSON (`GET /export?format=json`), schema version 2

```json
{
  "schema_version": 2,
  "exported_at": "2026-05-11T09:00:00Z",
  "entry_count": 1,
  "entries": [
    {
      "id": "uuid",
      "created_at": "RFC 3339 UTC",
      "edited_at": "RFC 3339 UTC or null",
      "title": "string",
      "summary": "string",
      "mood": "grateful | excited | hopeful | reflective | neutral | anxious | frustrated | sad",
      "tags": ["string"],
      "action_items": ["string"],
      "raw_transcript": "verbatim Transcript, never altered by export",
      "audio_duration_seconds": 18.2,
      "prompt": "Prompt the Author answered, or null",
      "journal_day": "YYYY-MM-DD",
      "valence": 2
    }
  ],
  "weekly_review_count": 1,
  "weekly_reviews": [
    {
      "id": "uuid",
      "week_start": "YYYY-MM-DD (Monday)",
      "week_end": "YYYY-MM-DD (Sunday)",
      "generated_at": "RFC 3339 UTC",
      "is_model_interpretation": true,
      "interpretation_label": "Model interpretation",
      "title": "string",
      "overview": "string",
      "themes": ["string"],
      "highlights": ["string"],
      "open_threads": ["string"],
      "source_entry_ids": ["uuid"],
      "source_entry_count": 1,
      "source_fingerprint": "SHA-256 hex over the source Entries",
      "outdated": false,
      "outdated_at": "RFC 3339 UTC or null"
    }
  ]
}
```

- `entries` are ordered by `created_at`, then `id`. `weekly_reviews` are ordered by `week_start`, then `id`.
- Each Weekly Review object has the same shape as the files in `.weekly-reviews/`.
- `outdated: true` means a source Entry changed after the Weekly Review was generated.

### Changes from schema version 1

Version 2 adds `weekly_review_count` and `weekly_reviews`. Entry objects are unchanged: `prompt` was already present.

## Importing a backup

On the destination laptop open Admin, unlock the journal if needed, and select **Import JSON backup**. Choose the bulk JSON file. **Restore** requires an empty journal. **Merge** adds missing records, keeps existing versions on ID or week conflicts, and skips Entries still in Trash. Preview shows counts and how source links will be handled. Cancel discards the preview. Confirm writes the new records using the destination encryption settings. Keep the original plaintext backup private.

Journal Days are recalculated using local settings. A Weekly Review that refers to a conflicting Entry is skipped. When sources have changed or disappeared, the saved interpretation retains the original IDs and is marked outdated.

The localhost endpoint accepts a JSON object with `mode` (`restore` or `merge`) and `backup` (the version 2 export). To apply the preview, repeat the request with its `token` as `confirm`. A changed plan requires another preview. Requests are limited to 128 MiB. The journal filesystem must support hard links for no-overwrite publication and interrupted import recovery.

## Bulk Markdown (`GET /export?format=markdown`)

One document. Each Entry is rendered as a `#` heading followed by a metadata line and the sections `## Prompt` (only when the Entry has one), `## Summary`, `## Action Items` (only when there are any), and `## Transcript`. Entries are separated by `---`.

If there are saved Weekly Reviews, a `# Weekly Reviews` section follows the Entries. Each Weekly Review has a `##` title, its Monday–Sunday range, and a blockquote that starts with its interpretation label (for example **Model interpretation**), so it can't be mistaken for the Author's own words. It then has `### Overview`, `### Themes`, and, when present, `### Highlights` and `### Open Threads`.

## Bulk ZIP (`GET /export?format=zip`)

- One Markdown file per Entry at the archive root, named `YYYY-MM-DD_<title-slug>_<first 8 of id>.md`. Each has YAML frontmatter followed by the same body as the bulk Markdown export.
- One Markdown file per Weekly Review at `weekly-reviews/YYYY-MM-DD_weekly-review.md`, keyed by `week_start`. The frontmatter includes `type: weekly_review`, `is_model_interpretation`, `interpretation_label`, `outdated`, and `source_entry_ids`.

## Single Entry (`GET /entries/{id}/export?format=markdown|text|pdf|json`)

All four formats are built from the same Entry. When the Entry has a Prompt, each format includes it in its own Prompt section (or the `prompt` field in JSON), before the Summary and apart from the Transcript. The Transcript is always reproduced verbatim.
