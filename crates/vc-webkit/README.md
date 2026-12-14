# vc-webkit

The one crate of the workspace that may use `unsafe` ([ADR 0010](../../docs/decisions/0010-webkit-switches-with-unsafe.md)).
It turns off WebKit's own features the app never uses but a page could misuse to send data out:
WebRTC and `preconnect`-like hints (#148, #149), then `<link rel=prefetch>`, speculation rules and
WebTransport (#178). It does this through WebKit's private
`WKPreferences` API, on macOS only.

What belongs here: only code that needs `unsafe` to reach the webview engine. Every `unsafe` block
carries a `// SAFETY:` comment. Anything else goes into `src-tauri` or another crate.

- `src/lib.rs`: the switched-off keys and `split`, pure and tested on every system.
- `src/macos.rs`: the calls into WebKit, and `switch_off` for a Tauri window.
- `tests/switches.rs`: makes a real `WKWebView` and checks that every key exists and switches off.
  It has no test harness, because WebKit must run on the main thread.
