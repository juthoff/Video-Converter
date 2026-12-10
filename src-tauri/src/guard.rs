//! Where the main webview may go: to the app's own pages and nowhere else.
//!
//! The content security policy (`src-tauri/tauri.conf.json`) says what a page may load, but not
//! where the window may go. A webview that was taken over could put what it read into the address
//! of a foreign page and send it out by going there.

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
    let (schemes, host): (&[&str], _) = if windows {
        (&["http", "https"], "tauri.localhost")
    } else {
        (&["tauri"], "localhost")
    };
    let is_app =
        schemes.contains(&url.scheme()) && url.host_str() == Some(host) && url.port().is_none();
    is_dev || is_app
}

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
}
