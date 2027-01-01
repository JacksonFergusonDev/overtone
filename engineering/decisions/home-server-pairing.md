# Home server: pairing from the terminal

Decided December 16, 2026. This records how a phone pairs with a headless `overtone-server`, which QR crate draws the code, and what the server listens on. See also [QR codes for pairing a phone](pairing-qr-codes.md) for the code's format and how the phone reads it.

## Decision

- **The pairing session lives in the library database.** Migration 0019 adds `companion_pairing` (one row: code, expiry, wrong-guess count). The desktop host used to keep it in process memory, which a second process cannot reach. `overtone-server pair` is a separate process, so the session and its count must be shared. Both the desktop app and the server now start and redeem pairing through the database (`CompanionServerRepo::start_companion_pairing` and `redeem_companion_pairing`). Redeeming is one write transaction, so guesses made through two connections count against the same five. Alternatives: a Unix socket on the server (a new surface to secure, a new protocol), or keeping both mechanisms (two code paths for the one security rule).
- **Same rules as before:** a 6-digit code, 5 minutes, one use, withdrawn after 5 wrong guesses, and a code meant for another host is refused without being used up. A code ends when the host stops: it lives in the database now, so a starting host removes any session it finds.
- **The terminal prints the QR code, the address, and the code.** The link is `PairingPayload::to_link`, which the phone parses with the same `parsePairingLink` as for a Mac. Both sides test against one example string.
- **The address comes from `--public-url`, not from detection.** A server on loopback behind `tailscale serve` is reached at `https://<machine>.<tailnet>.ts.net`, which only the operator knows. Without `--public-url`, `pair` uses the address the server listens on, which the server records in the library when it starts (`pair` is its own process and cannot see it otherwise; `--bind` overrides it), and refuses a loopback-only server rather than print an address no phone can reach. When the server listens on every address, it detects the LAN and Tailscale addresses as the desktop does.
- **Loopback by default, `tailscale serve` for HTTPS.** The server adds no TLS code. Binding anything else logs a warning. Plain HTTP over the Tailscale address is acceptable because WireGuard encrypts it; plain HTTP on a LAN is opt-in.
- **`devices list` and `devices revoke`** use the existing library functions. Revoking by name works only when one active phone has that name, because two phones can share a name.

## The QR crate

[`qrcode`](https://crates.io/crates/qrcode) 0.15.0 with default features off (it then has no dependencies). Facts checked on December 16, 2026:

| | `qrcode` 0.15.0 | `fast_qr` 0.15.0 |
| --- | --- | --- |
| License | MIT or Apache-2.0 | MIT (earlier versions listed a non-standard license) |
| MSRV | 1.85.0 | 1.60 |
| Downloads | about 31.5 million | about 482,000 |
| Last release | November 19, 2026 | December 15, 2026 |
| Terminal output | built in (`unicode::Dense1x2`) | built in |

Both are compatible with GPL-3.0-only. `qrcode` has about 65 times the adoption and the dual license. Its 34 open issues are about Kanji mode and Micro QR, which a byte-mode code does not use. The speed spike that AGENTS.md normally asks for was skipped: the work is encoding one code of about 45 modules a side, once, when an operator runs a command. Writing our own was rejected (Reed-Solomon coding, masking).

The printed code is drawn two modules per character row, with light blocks for the light modules by default (dark terminals), or dark blocks with `--light-terminal`.

## What was checked

- Both renderings of a printed code were decoded with `zxing-wasm`, the decoder the phone uses, after turning the characters back into pixels (8 pixels per module). Both returned the exact link. This is not a camera test: terminal font, size, and line spacing change how well a phone reads it (a manual check).
- `ureq` here uses the bundled `webpki-roots` (feature `rustls`, not `platform-verifier`), so a publicly trusted certificate such as the one `tailscale serve` gets from Let's Encrypt should validate. On macOS, a request to `letsencrypt.org` and `example.com` completed the handshake, and `expired.badssl.com` and `self-signed.badssl.com` were refused. It has not been tried against a real tailnet, or on Android.
- In the Debian 13 container (a library created before this migration, so 0019 applied on open): `overtone-server pair` run with `docker exec` while the server ran in the same container printed the QR code and code. Five wrong guesses over HTTP withdrew it, and the right code then failed, so the count is shared between the two processes. A fresh code paired a phone, a second use of it failed, `devices list` and `devices revoke "phone a"` worked, and the revoked token got 401 at once. `SIGTERM` stopped the server cleanly.

## Consequences

- `CompanionServerHandle::create_pairing` now returns a `Result`, because it writes the database.
- A machine name in `https://<machine>.<tailnet>.ts.net` appears in public certificate transparency logs. The user guide tells people to pick a neutral machine name.
