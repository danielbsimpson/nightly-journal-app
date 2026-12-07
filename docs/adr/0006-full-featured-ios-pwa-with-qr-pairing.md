---
status: accepted
---

# Full-featured installable iOS PWA with QR pairing over mDNS

The phone is promoted from a capture-only remote to the primary, full-featured client (recording, Draft review, archive browsing, search, streaks/insights, Weekly Reviews, and editing), superseding ADR-0004. Because development currently runs on Windows with a later move to a Mac Studio planned, the phone client is an installable, zero-build vanilla HTML/CSS/ES-modules iOS PWA embedded in the server binary rather than a SwiftUI app today; the REST API also accepts `Authorization: Bearer` tokens so a future native SwiftUI client can plug into the same backend.

Discovery and trust use an mDNS `.local` hostname (with a manual URL override for Tailscale) and a locally generated Root CA profile trusted once on iOS, giving Safari full HTTPS, microphone access, and Home Screen PWA support without IP-change breakage. One-time QR pairing replaces the 12-hour shared LAN password with a long-lived, revocable device cookie (`HttpOnly; Secure`). The phone remains strictly online-only and stateless when the laptop is off or unreachable, preserving single-machine storage and transient Recordings.

## Considered Options

- **Native SwiftUI iOS app immediately** — ideal UX, Keychain, and Face ID, but requires macOS/Xcode for local builds and signing; deferred until the server moves to a Mac Studio.
- **Tailscale-only networking** — avoids installing a local Root CA profile on iOS and works away from home, but adds a third-party dependency; kept viable via the manual server URL override.
- **Offline Recording queue / Entry cache on the phone** — would allow journaling while the laptop is off, but contradicts transient Recordings and spreads journal data across devices.

## Consequences

- Paired devices can read and modify the full journal, so device revocation from the laptop tray/localhost UI is mandatory.
- iOS Safari PWAs cannot perform custom TLS cert pinning or direct Keychain/Face ID calls, making the one-time local Root CA install and revocable `HttpOnly; Secure` cookie the security boundary until a native SwiftUI client exists.
