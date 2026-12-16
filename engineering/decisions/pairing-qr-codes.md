# QR codes for pairing a phone

Decided December 15, 2026. This records how the Mac's pairing code becomes a QR code, and how Overtone on Android reads it.

## Decision

- **Reading:** the page opens the back camera with `getUserMedia` and decodes frames with [`zxing-wasm`](https://github.com/Sec-ant/zxing-wasm) 3.1.9 (MIT, built from zxing-cpp, Apache-2.0).
- **Drawing:** the Mac draws the code as an SVG with [`uqr`](https://github.com/unjs/uqr) 0.1.3 (MIT, no dependencies, 3.9 kB gzipped).
- **Typing stays:** the address and 6-digit code still work without a camera or the permission.

## What the code holds

`overtone://pair?host=<host_id>&code=<6 digits>&url=<address>&url=<address>`. The phone tries the addresses in order, so one code works on Wi-Fi and over Tailscale. Addresses leave out `http://` to keep the code small (45 modules a side). The scheme isn't registered with Android, so the phone's own camera app can't open it.

`host` lets the phone check which host is at an address before it sends anything secret: away from home, the Mac's Wi-Fi address can belong to any device. It asks `GET /v1/identity`, which needs no token and returns only the host's random ID, and sends the code and its old token to the host with that ID alone. The first matching host's answer is final, so a wrong code costs one guess and not one per address. A desktop also refuses a request meant for another one before its code is used up. A phone that pairs again sends its old token, and the desktop revokes that entry, so the phone appears once in the list.

## Decoders compared

Each decoder read 12 simulated 640 × 640 camera frames per condition, with a 41-module code, in Node on Apple Silicon. Cells show codes read and the mean time per frame. No decoder returned a wrong text.

| Frames | jsQR 1.4.0 | `@zxing/library` 0.23.0 | `zxing-wasm` 3.1.9 |
| --- | --- | --- | --- |
| Clean | 12, 17.0 ms | 12, 2.2 ms | 12, 1.6 ms |
| Small (15% of the frame) | 12, 9.8 ms | 12, 3.3 ms | 12, 1.4 ms |
| Blurred | 12, 10.0 ms | 7, 2.6 ms | 12, 1.6 ms |
| Tilted | 0, 13.2 ms | 0, 3.4 ms | 10, 1.9 ms |
| Noisy | 0, 157.6 ms | 0, 6.3 ms | 12, 2.1 ms |
| Low contrast | 0, 115.7 ms | 0, 4.7 ms | 12, 2.3 ms |
| All of these, mild | 0, 188.9 ms | 0, 5.3 ms | 1, 2.2 ms |
| No code | 0, 235.8 ms | 0, 5.4 ms | 0, 2.2 ms |

## Rejected

- **`tauri-plugin-barcode-scanner`** depends on Google's closed-source ML Kit through Play services, which doesn't fit a GPL-3.0-only app and fails on phones without Play services.
- **A Rust decoder (`rqrr`, `rxing`)** would need every frame sent to Rust. Tauri can't pass raw bytes from the page on Android, so each frame would go through JSON.
- **`BarcodeDetector`** isn't available in every Android WebView.

## Consequences

- The content security policy allows `'wasm-unsafe-eval'`, which permits compiling WebAssembly but not `eval`. The decoder is served from the app. `zxing-wasm` would otherwise download it from a CDN, so `app/src/lib/qr.ts` sets its address.
- The decoder adds 959 kB (419 kB gzipped) to the app and loads only when the scanner opens.
- The Android app declares the `CAMERA` permission, with the camera marked optional. Wry shows Android's prompt the first time the scanner opens.
