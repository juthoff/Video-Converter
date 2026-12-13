//! Where the main webview may go: to the app's own pages and nowhere else.
//!
//! The content security policy (`src-tauri/tauri.conf.json`) says what a page may load, but not
//! where the window may go. A webview that was taken over could put what it read into the address
//! of a foreign page and send it out by going there.
//!
//! Neither covers every way out (issue #118): WebRTC reaches a foreign server without asking the
//! policy, and a `dns-prefetch` hint or, on Windows, a download puts data into a host name that is
//! looked up. [`browser_args`] and [`NO_EXITS_SCRIPT`] close those.

use tauri::Url;

/// Whether the main webview may go to `url`. `dev_url` is the development server, if the app
/// was started from one; `windows` says which of the app's two addresses holds.
pub fn is_app_url(url: &Url, dev_url: Option<&Url>, windows: bool) -> bool {
    let is_dev = dev_url.is_some_and(|dev| {
        (url.scheme(), url.host(), url.port_or_known_default())
            == (dev.scheme(), dev.host(), dev.port_or_known_default())
    });
    // The addresses Tauri serves the app under: a scheme of its own, which WebView2 does not
    // support.
    let is_app = match (url.scheme(), url.host_str(), url.port()) {
        ("http" | "https", Some("tauri.localhost"), None) => windows,
        ("tauri", Some("localhost"), None) => !windows,
        _ => false,
    };
    is_dev || is_app
}

/// What WebView2 (Windows) passes to its browser process. Setting them replaces the ones wry sets
/// by itself, so those are repeated first: no mini menu, no PDF menu, no SmartScreen.
///
/// Then: WebRTC sends nothing past a proxy, so no UDP to a foreign TURN server; and host names
/// resolve to nothing, apart from the app's own (`*.localhost`: Tauri serves the page, IPC and
/// assets under `tauri.`, `ipc.` and `asset.localhost`) and the development server's (`dev_host`),
/// so a download or a lookup carries nothing out.
pub fn browser_args(dev_host: Option<&str>) -> String {
    let mut exclude = vec!["*.localhost"];
    exclude.extend(dev_host);
    let excludes: String = exclude
        .iter()
        .map(|host| format!(", EXCLUDE {host}"))
        .collect();
    format!(
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
         --force-webrtc-ip-handling-policy=disable_non_proxied_udp \
         --host-resolver-rules=\"MAP * ~NOTFOUND{excludes}\""
    )
}

/// Runs in every frame before the page's own scripts, on every system.
///
/// It takes WebRTC away (`RTCPeerConnection` and its old names), which the app does not use, and
/// turns off DNS prefetching for the document, as `<meta http-equiv="x-dns-prefetch-control">`
/// does: a hint added later then looks nothing up. Once off, a page cannot turn it on again.
///
/// A new frame without `src` starts with an empty document in which no initialization script
/// runs (#148), so `close` also runs for the window of every frame of the same origin: when the
/// frame's element fires `load`, which an empty frame does at once, while it is being inserted;
/// and whenever its `contentWindow` or `contentDocument` is read. Each window it closes closes
/// its own frames the same way. A foreign frame cannot be reached, but the policy lets none load.
pub const NO_EXITS_SCRIPT: &str = r#"(() => {
  const closed = new WeakSet();
  const close = (win) => {
    if (!win || closed.has(win)) return;
    try {
      // Throws for a frame of another origin, which is left alone.
      const document = win.document;
      closed.add(win);
      for (const name of ["RTCPeerConnection", "webkitRTCPeerConnection", "RTCDataChannel"]) {
        try {
          Object.defineProperty(win, name, { value: undefined, writable: false, configurable: false });
        } catch {}
      }
      for (const element of ["HTMLIFrameElement", "HTMLFrameElement"]) {
        const prototype = win[element]?.prototype;
        for (const name of ["contentWindow", "contentDocument"]) {
          const own = prototype && Object.getOwnPropertyDescriptor(prototype, name);
          if (!own?.get) continue;
          const get = own.get;
          Object.defineProperty(prototype, name, {
            ...own,
            get() {
              const value = get.call(this);
              close(name === "contentWindow" ? value : value?.defaultView);
              return value;
            },
          });
        }
      }
      // `load` of an element does not reach the window, only the document.
      document.addEventListener("load", (event) => {
        const frame = event.target;
        if (frame?.localName === "iframe" || frame?.localName === "frame") void frame.contentWindow;
      }, true);
      const off = () => {
        const meta = document.createElement("meta");
        meta.httpEquiv = "x-dns-prefetch-control";
        meta.content = "off";
        (document.head ?? document.documentElement).prepend(meta);
      };
      if (document.documentElement) off();
      else document.addEventListener("readystatechange", off, { once: true });
    } catch {}
  };
  close(window);
})();
"#;

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (the return value of `is_app_url` throughout):
    //! 1. On macOS and Linux the app's pages are at `tauri://localhost`, with any path, query and
    //!    fragment; the address they have on Windows is refused.
    //! 2. On Windows they are at `http://tauri.localhost` and `https://tauri.localhost`; the
    //!    address they have elsewhere is refused.
    //! 3. In development the dev server's pages are the app's too, with any path, query and
    //!    fragment, on every OS.
    //! 4. An address that differs from the dev server's in scheme, host or port, or only looks like
    //!    it, is refused.
    //! 5. Without a dev server, as in a release, its address is refused.
    //! 6. Other sites, local files, inline documents, scripts, the asset and IPC protocols, blobs
    //!    of the app's own pages and look-alikes of the app's addresses are refused on every OS,
    //!    with and without a dev server.
    //!
    //! Ways out besides navigation (issue #118):
    //! 7. `browser_args` keeps wry's own arguments, limits WebRTC to proxies and resolves only
    //!    `*.localhost`: the arguments, split at spaces outside quotes.
    //! 8. With a development server its host resolves too: the resolver rule.
    //! 9. `NO_EXITS_SCRIPT` takes every WebRTC name away and turns DNS prefetching off, also in
    //!    the frames a page makes (#148): the names it holds. What it does in a webview is
    //!    measured in a webview; see the `src-tauri` section of `docs/architecture.md`.

    use super::*;
    use tauri::Url;

    const EVERY_OS: [bool; 2] = [false, true];

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap_or_else(|error| panic!("{text}: {error}"))
    }

    /// `build.devUrl` in tauri.conf.json.
    fn dev_url() -> Url {
        url("http://localhost:1420/")
    }

    #[test]
    fn on_macos_and_linux_the_app_is_at_tauri_localhost() {
        for page in [
            "tauri://localhost",
            "tauri://localhost/",
            "tauri://localhost/index.html?x#y",
            "tauri://localhost/#/editor",
        ] {
            assert!(is_app_url(&url(page), None, false), "{page}");
        }
        for windows_page in ["http://tauri.localhost/", "https://tauri.localhost/"] {
            assert!(
                !is_app_url(&url(windows_page), None, false),
                "{windows_page}"
            );
        }
    }

    #[test]
    fn on_windows_the_app_is_at_http_tauri_localhost() {
        for page in [
            "http://tauri.localhost/",
            "http://tauri.localhost/index.html?x#y",
            "http://tauri.localhost/#/editor",
            "https://tauri.localhost/",
            "https://tauri.localhost/index.html",
        ] {
            assert!(is_app_url(&url(page), None, true), "{page}");
        }
        for other_page in ["tauri://localhost", "tauri://localhost/"] {
            assert!(!is_app_url(&url(other_page), None, true), "{other_page}");
        }
    }

    #[test]
    fn in_development_the_dev_server_is_the_app_too() {
        for windows in EVERY_OS {
            for page in [
                "http://localhost:1420",
                "http://localhost:1420/",
                "http://localhost:1420/src/main.tsx?t=1#/queue",
            ] {
                assert!(
                    is_app_url(&url(page), Some(&dev_url()), windows),
                    "{page}, windows {windows}"
                );
            }
        }
    }

    #[test]
    fn an_address_that_differs_from_the_dev_servers_is_refused() {
        for windows in EVERY_OS {
            for other in [
                "http://localhost:1421/",
                "http://localhost/",
                "https://localhost:1420/",
                "ws://localhost:1420/",
                "http://127.0.0.1:1420/",
                "http://localhost.evil.com:1420/",
                "http://evil.com:1420/",
                "http://user@evil.com/",
                // The part before the `@` is a user name and a password.
                "http://localhost:1420@evil.com/",
                "http://evil.com/?http://localhost:1420/",
            ] {
                assert!(
                    !is_app_url(&url(other), Some(&dev_url()), windows),
                    "{other}, windows {windows}"
                );
            }
        }
    }

    #[test]
    fn without_a_dev_server_its_address_is_refused() {
        for windows in EVERY_OS {
            assert!(!is_app_url(&dev_url(), None, windows), "windows {windows}");
        }
    }

    #[test]
    fn everything_else_is_refused_on_every_os_with_and_without_a_dev_server() {
        for other in [
            "https://example.com/",
            "http://tauri.localhost.evil.com/",
            "http://tauri.localhost@evil.com/",
            "http://tauri.localhost:8080/",
            "https://tauri.localhost:8443/",
            "tauri://evil/",
            "tauri://localhost.evil.com/",
            "file:///etc/passwd",
            "data:text/html,x",
            "javascript:alert(1)",
            "about:blank",
            "asset://localhost/x",
            "http://asset.localhost/x",
            "ipc://localhost/x",
            "http://ipc.localhost/x",
            // A blob's origin is the page that made it, but it is no page of the app.
            "blob:tauri://localhost/550e8400-e29b-41d4-a716-446655440000",
            "blob:http://tauri.localhost/550e8400-e29b-41d4-a716-446655440000",
            "blob:http://localhost:1420/550e8400-e29b-41d4-a716-446655440000",
        ] {
            for windows in EVERY_OS {
                for dev in [None, Some(&dev_url())] {
                    assert!(
                        !is_app_url(&url(other), dev, windows),
                        "{other}, windows {windows}, dev {dev:?}"
                    );
                }
            }
        }
    }

    /// The arguments of a command line, split at spaces outside double quotes.
    fn split(line: &str) -> Vec<String> {
        let mut parts = vec![String::new()];
        let mut quoted = false;
        for c in line.chars() {
            match c {
                '"' => quoted = !quoted,
                ' ' if !quoted => parts.push(String::new()),
                _ => parts.last_mut().unwrap().push(c),
            }
        }
        parts.retain(|part| !part.is_empty());
        parts
    }

    #[test]
    fn browser_args_keep_wrys_own_limit_webrtc_and_resolve_only_the_app() {
        assert_eq!(
            split(&browser_args(None)),
            [
                "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection",
                "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
                "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE *.localhost",
            ]
        );
    }

    #[test]
    fn browser_args_resolve_the_development_server_too() {
        let args = split(&browser_args(Some("localhost")));

        assert_eq!(
            args.last().map(String::as_str),
            Some("--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE *.localhost, EXCLUDE localhost")
        );
    }

    #[test]
    fn the_script_takes_webrtc_away_and_turns_dns_prefetching_off() {
        for name in [
            "\"RTCPeerConnection\"",
            "\"webkitRTCPeerConnection\"",
            "\"RTCDataChannel\"",
            "x-dns-prefetch-control",
            "\"off\"",
            // The frames a page makes (#148).
            "\"HTMLIFrameElement\"",
            "\"HTMLFrameElement\"",
            "\"contentWindow\"",
            "\"contentDocument\"",
            "addEventListener(\"load\"",
        ] {
            assert!(NO_EXITS_SCRIPT.contains(name), "{name} is missing");
        }
    }
}
