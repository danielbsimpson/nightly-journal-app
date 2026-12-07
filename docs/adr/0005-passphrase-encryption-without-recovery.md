# Encrypt the journal with a non-recoverable passphrase

Entries and the search index are encrypted at rest with a journal passphrase, separate from device pairing/LAN auth. Passphrase encryption is opt-in so existing plaintext journals remain readable until the Author enables it. There is no recovery mechanism: a forgotten passphrase means the journal is unrecoverable, in exchange for preventing anyone with filesystem access or a recovery secret from reading it. Explicit plaintext export remains available after unlocking.

## Consequences

- When locked, the server holds no key material and wipes the in-memory search index from RAM. The journal can be unlocked from either the laptop tray/localhost UI or a paired phone over TLS; the derived key lives in laptop RAM only (never persisted on disk or on the phone) and auto-locks on sleep or idle.
- Encrypted Entry files omit the Title slug (`YYYY-MM-DD_<short-id>.enc`) so Titles are not leaked in directory listings, departing from ADR-0001's slugged filenames for encrypted journals while keeping ADR-0001 unchanged for plaintext journals.
