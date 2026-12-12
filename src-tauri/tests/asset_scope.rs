//! What the webview may load through the asset protocol, as `tauri.conf.json` says and Tauri
//! understands it. Nothing is read or written: the scope is asked about paths.
//!
//! Scenarios and the attributes they check:
//! 1. The pictures of the thumbnail cache and the proxies are let in: `is_allowed` of the path.
//! 2. What else lies there is not (`complete`, `.part` and `.source` files, pictures and proxies
//!    further down or up), and neither is the rest of the cache: `is_allowed` of the path.

use std::path::PathBuf;

use tauri::test::{mock_builder, mock_context, noop_assets, MockRuntime};
use tauri::{App, Manager};

/// The app with the settings of `tauri.conf.json`, without a window and without its own code.
fn app() -> App<MockRuntime> {
    let mut context = mock_context(noop_assets());
    let config = include_str!("../tauri.conf.json");
    *context.config_mut() = serde_json::from_str(config).unwrap();
    mock_builder().build(context).unwrap()
}

/// `path` in the app's cache folder.
fn cached(app: &App<MockRuntime>, path: &str) -> PathBuf {
    app.path().app_cache_dir().unwrap().join(path)
}

#[test]
fn the_pictures_and_the_proxies_are_let_in() {
    let app = app();
    for path in [
        "thumbs/0123456789abcdef/poster.jpg",
        "thumbs/0123456789abcdef/strip-00.jpg",
        "proxies/0123456789abcdef.mp4",
    ] {
        let path = cached(&app, path);
        assert!(app.asset_protocol_scope().is_allowed(&path), "{path:?}");
    }
}

#[test]
fn nothing_else_is_let_in() {
    let app = app();
    for path in [
        "thumbs/0123456789abcdef/complete",
        "thumbs/0123456789abcdef/cover.jpg.source",
        "thumbs/0123456789abcdef/poster.jpg.part",
        "thumbs/0123456789abcdef/below/poster.jpg",
        "thumbs/poster.jpg",
        "proxies/0123456789abcdef.mp4.part",
        "proxies/0123456789abcdef.mp4.source",
        "proxies/below/0123456789abcdef.mp4",
        "settings.json",
    ] {
        let path = cached(&app, path);
        assert!(!app.asset_protocol_scope().is_allowed(&path), "{path:?}");
    }
}
