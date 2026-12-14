# 0010: WebKit's private feature switches, from one crate that may use `unsafe`

Status: accepted (2026-12-13). Amended 2026-12-14 (#178): three more keys are switched off the
same way, `LinkPrefetchEnabled`, `SpeculationRulesPrefetchEnabled` and `WebTransportEnabled`, so
"the four features" below now means the seven keys of `vc_webkit::SWITCHED_OFF`.

## Context

The workspace forbids `unsafe` code (`unsafe_code = "forbid"` in `Cargo.toml`). The webview is
kept from sending data out by the content security policy, the navigation guard and a script that
runs in every frame (`src-tauri/src/guard.rs`, issue #118). Measured on macOS 26.6 in a
WKWebView, two ways stay open that no script can close:

- A frame with a `src` that has not loaded yet, or never loads, shows its first, empty window
  through `frames[n]`. No script runs there, and a TURN connection made from it reaches a foreign
  server (#148).
- `<link rel=preconnect>` opens a connection to its host, whatever the policy says. WebKit does it
  while the link is inserted, so no script sees it first (#149).

Both need code already running in the webview. WebKit has a switch for each:
`PeerConnectionEnabled`, `LinkPreconnect`, and with them `LinkPreconnectEarlyHintsEnabled` and
`LinkDNSPrefetchEnabled`. They are set on a live view through `-[WKPreferences
_setEnabled:forFeature:]`, which is private API. Calling it from Rust needs `unsafe`.

The other choice was to accept the risk on macOS.

## Decision

1. **One crate may use `unsafe`: `crates/vc-webkit`.** Its lints are the workspace's, except that
   `unsafe_code` is `deny`, not `forbid`. It is allowed in `src/macos.rs` and in the crate's own
   tests, which need it to construct a `WKWebView`. Every `unsafe` block says why it holds
   (`clippy::undocumented_unsafe_blocks` is `deny`). Everywhere else the workspace still forbids it.
2. **The crate holds only what needs `unsafe` to reach the webview engine.** Nothing else goes
   there. It depends on Tauri, unlike the other crates, so the cast from Tauri's raw webview
   pointer stays inside it too.
3. **The shell turns the four features off** right after it builds the main window
   (`vc_webkit::switch_off` in `open_window`), on macOS only. WebView2 is held back by browser
   arguments instead (`guard::browser_args`).
4. **Every private selector is looked up before it is sent, and every switch is read back.** A
   WebKit without a feature or the API, or one that ignores the switch, leaves the feature on.
   The app logs an error per key still on, otherwise one line saying all are off, and still
   starts.

## Consequences

- WebRTC and `preconnect` are off in the main webview on macOS, in frames no script reaches too.
  So are WebTransport, `<link rel=prefetch>` and speculation rules (#178). The app uses none of
  them.
- Private API can change with any macOS release. The integration test
  `crates/vc-webkit/tests/switches.rs` makes a real `WKWebView` and fails when a key is missing or
  does not switch off, so `cargo test` on a new macOS shows it. In a running app the log shows it.
- That a switched-off feature really sends nothing is checked by hand
  ([hand-checks.md](../hand-checks.md)).
- A store that rejects private API (the Mac App Store) would need this reconsidered. The app is not
  distributed there.
- More `unsafe` means a new crate or a new record, not a quiet `allow` elsewhere.
