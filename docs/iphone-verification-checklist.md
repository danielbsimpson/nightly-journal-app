# Windows + Real iPhone Manual Verification Checklist

Use this concise end-to-end checklist to verify Nightly Journal on a Windows laptop running the Rust server alongside a real iPhone on the same Wi-Fi network (ADR-0006, ADR-0007).

---

## 1. Laptop Preparation (Windows)

- [ ] Copy `.env.example` to `.env` and configure `WHISPER_SERVER_URL` / `WHISPER_SERVER_BIN` and `LLAMA_SERVER_URL` / `LLAMA_SERVER_BIN` (or start `whisper-server` and `llama-server` separately).
- [ ] Set `BACKEND_HOST=0.0.0.0`, `TLS_ENABLED=true`, `MDNS_ENABLED=true`, and `MDNS_HOSTNAME=nightly-journal.local` in `.env`.
- [ ] Start the Rust server (`.\scripts\dev.ps1 start` or `cargo run --manifest-path server/Cargo.toml`) and confirm the system tray icon appears.
- [ ] Allow `nightly-journal-server.exe` through Windows Defender Firewall on **Private networks** when prompted (TCP port `8000` + mDNS UDP `5353`).
- [ ] From the tray menu, open **Admin UI** (`https://127.0.0.1:8000/admin`) and confirm both **Transcription** and **Processing** report Ready.

---

## 2. iOS Root CA Profile Trust (One-Time Setup)

- [ ] On the iPhone (same Wi-Fi network), open **Safari** and navigate to `https://nightly-journal.local:8000/setup/ca.mobileconfig` (if Safari warns before trust, tap **Show Details → visit this website** once to download the profile, or open the link from the laptop Admin UI QR/instructions).
- [ ] Tap **Allow** to download the configuration profile.
- [ ] Open iOS **Settings → General → VPN & Device Management**, select **Nightly Journal Local Root CA**, and tap **Install**.
- [ ] Open iOS **Settings → General → About → Certificate Trust Settings** and toggle **ON** full trust for **Nightly Journal Local Root CA**.
- [ ] Return to Safari and reload `https://nightly-journal.local:8000` — confirm HTTPS loads cleanly with **no certificate warning**.

---

## 3. QR Pairing & Home Screen PWA Install

- [ ] On the laptop Admin UI (`https://127.0.0.1:8000/admin`), enter a device label (e.g. `iPhone`) and click **Generate Pairing QR**.
- [ ] Scan the QR code with the iPhone Camera app and open the link in **Safari**.
- [ ] Confirm the `?pair=` token is exchanged automatically, stripped from the URL bar, and the journal loads with **Laptop online**.
- [ ] Re-scanning the same QR code fails with an invalid/already-used token message (one-time use).
- [ ] In Safari, tap **Share → Add to Home Screen** and tap **Add**.
- [ ] Launch **Nightly Journal** from the iPhone Home Screen and confirm it opens in standalone mode (no Safari URL bar), with the 4-tab bottom bar (`Entries`, `Record`, `Insights`, `Settings`) respecting the iPhone safe-area inset.

---

## 4. LAN Microphone Recording, Draft Review & Archive

- [ ] Open the **Record** tab, optionally cycle through a **Prompt**, and tap **Record**.
- [ ] Grant iOS microphone permission when prompted, speak for at least 5 seconds, and tap **Stop**.
- [ ] Confirm Whisper transcribes the Recording and `llama-server` produces a **Draft** (title, summary, mood, tags, action items).
- [ ] Edit one derived field (e.g. title or mood) in the Draft review card and tap **Save Entry**.
- [ ] Confirm the saved Entry opens in **Entries**, the verbatim **Transcript** is preserved unchanged, and a single `.json` file (with zero Recording files) exists in `journals/` on the laptop.
- [ ] Test search (`q`), Mood filter, Tag filter, inline editing of an existing Entry, Insights (Streak + Mood chart + Tag counts), and Weekly Reviews toggle/sync.

---

## 5. Passphrase Encryption, Phone Unlock & Sleep Auto-Lock

- [ ] On the laptop Admin UI, enable **Passphrase Encryption** and confirm existing plaintext `.json` files in `journals/` migrate atomically to slug-free `YYYY-MM-DD_<short-id>.enc` files with no leftover plaintext entries.
- [ ] Lock the journal from the laptop tray menu (**Lock Journal**) or Admin UI.
- [ ] On the iPhone PWA, pull/navigate and confirm the **Unlock Gate** appears with zero Entry content visible.
- [ ] Enter the passphrase on the iPhone to unlock, confirm Entries load, and verify plaintext export works from localhost Admin UI while unlocked.
- [ ] Put the Windows laptop to **Sleep** (lid close or Start → Sleep), wait ~15 seconds, and wake it up.
- [ ] Confirm the journal automatically locked on sleep/wake: the tray menu shows **Locked**, and tapping in the iPhone PWA immediately returns to the **Unlock Gate**.

---

## 6. Device Revocation & Laptop Offline State

- [ ] On the laptop Admin UI, click **Revoke** next to the paired iPhone.
- [ ] Tap any tab or Entry on the iPhone PWA and confirm access is immediately denied and the pairing gate reappears.
- [ ] (Optional) Re-pair the iPhone, then choose **Quit** from the Windows system tray menu.
- [ ] Tap in the iPhone PWA and confirm the **Laptop offline** banner appears cleanly with zero locally cached Entries or Recordings.

---

## 7. Optional: Tailscale / Manual Server URL Override

- [ ] If testing off-LAN via Tailscale, open the PWA **Settings** tab, enter your laptop's `https://<host>.ts.net:<port>` URL under **Server URL Override**, and confirm Entries load and the setting persists across reloads without storing any journal content.
