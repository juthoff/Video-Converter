//! WebKit's own feature switches, measured in a live `WKWebView` (#148, #149, #178).
//!
//! Scenarios and the attributes they check:
//! 1. This WebKit has every key of `SWITCHED_OFF`: `is_enabled(&view, key)` is `Some(_)` for each,
//!    before anything is switched.
//! 2. A key WebKit does not have reads as absent: `is_enabled(&view, "NoSuchFeatureForVcWebkit")`
//!    is `None`.
//! 3. `switch_off_features` finds and switches every key: the list of keys still on that it
//!    returns is empty.
//! 4. Afterwards each key is off in the view's preferences: `is_enabled(&view, key)` is
//!    `Some(false)` for each.
//! 5. Switching again changes nothing: a second `switch_off_features` on the same view returns an
//!    empty list, and `is_enabled(&view, key)` is still `Some(false)` for each key.
//! 6. The switch is per view, not global: in a second view, created afterwards with its own new
//!    configuration, `is_enabled(&other, key)` is what the first view read before switching
//!    (WebKit's default; measured on macOS 26.6.2: `Some(true)` for the WebRTC and preconnect keys
//!    and `WebTransportEnabled`, `Some(false)` for `LinkPrefetchEnabled` and
//!    `SpeculationRulesPrefetchEnabled`).
//! 7. Anchor DNS prefetching, a private preference and not a `_features` key, is off by default:
//!    in a fresh view whose preferences respond to `_dnsPrefetchingEnabled`, that getter returns
//!    `false`. A WebKit without the getter is reported and skipped.
//!
//! `switch_off`, the Tauri glue, needs a live Tauri window and is not tested here; it only hands
//! the window's `WKWebView` to `switch_off_features` and logs what that returns.
//!
//! WebKit must be driven from the main thread, so this file has no test harness (`harness = false`
//! in `Cargo.toml`): `main` runs on the main thread and panics, failing the test, on a broken
//! check. Elsewhere than macOS there is nothing to check.
// objc2 marks WebKit's constructors `unsafe`; the crate allows that in its own tests (ADR 0010).
#![allow(unsafe_code)]

#[cfg(target_os = "macos")]
fn main() {
    use objc2::rc::Retained;
    use objc2::runtime::NSObjectProtocol;
    use objc2::{msg_send, sel, MainThreadMarker, MainThreadOnly};
    use objc2_foundation::NSRect;
    use objc2_web_kit::{WKWebView, WKWebViewConfiguration};
    use vc_webkit::{is_enabled, switch_off_features, SWITCHED_OFF};

    /// A view with its own, new configuration holding WebKit's defaults.
    fn new_view(mtm: MainThreadMarker) -> Retained<WKWebView> {
        // SAFETY: on the main thread (`mtm`); a new configuration with WebKit's defaults is valid.
        let configuration = unsafe { WKWebViewConfiguration::new(mtm) };
        // SAFETY: on the main thread, with a freshly allocated view and the valid configuration
        // above.
        unsafe {
            WKWebView::initWithFrame_configuration(
                WKWebView::alloc(mtm),
                NSRect::ZERO,
                &configuration,
            )
        }
    }

    let mtm = MainThreadMarker::new().expect("the test runs on the main thread (harness = false)");
    let view = new_view(mtm);

    let before: Vec<Option<bool>> = SWITCHED_OFF
        .into_iter()
        .map(|key| is_enabled(&view, key))
        .collect();
    for (key, state) in SWITCHED_OFF.into_iter().zip(&before) {
        println!("1. before switching, {key} is {state:?}");
        assert!(
            state.is_some(),
            "this WebKit has the feature {key}, so `is_enabled` must be Some(_), was {state:?}"
        );
    }

    let unknown = is_enabled(&view, "NoSuchFeatureForVcWebkit");
    println!("2. an unknown key is {unknown:?}");
    assert_eq!(
        unknown, None,
        "WebKit has no feature NoSuchFeatureForVcWebkit, so `is_enabled` must be None"
    );

    let still_on = switch_off_features(&view);
    println!("3. switch_off_features reports keys still on {still_on:?}");
    assert!(
        still_on.is_empty(),
        "this WebKit has every key and switches it, so none may be still on; reported {still_on:?}"
    );

    for key in SWITCHED_OFF {
        let state = is_enabled(&view, key);
        println!("4. after switching, {key} is {state:?}");
        assert_eq!(
            state,
            Some(false),
            "after switch_off_features the feature {key} must be off"
        );
    }

    let still_on_again = switch_off_features(&view);
    println!("5. a second switch_off_features reports keys still on {still_on_again:?}");
    assert!(
        still_on_again.is_empty(),
        "switching an already switched view must leave none on; reported {still_on_again:?}"
    );
    for key in SWITCHED_OFF {
        let state = is_enabled(&view, key);
        println!("5. after switching again, {key} is {state:?}");
        assert_eq!(
            state,
            Some(false),
            "after a second switch_off_features the feature {key} must still be off"
        );
    }

    let other = new_view(mtm);
    for (key, default) in SWITCHED_OFF.into_iter().zip(before) {
        let state = is_enabled(&other, key);
        println!("6. in a second, new view, {key} is {state:?}");
        assert_eq!(
            state, default,
            "switching one view must leave {key} as WebKit's default in a view with its own new \
             configuration"
        );
    }

    let fresh = new_view(mtm);
    // SAFETY: on the main thread; both getters are plain properties of a valid view and its
    // configuration.
    let preferences = unsafe { fresh.configuration().preferences() };
    if preferences.respondsToSelector(sel!(_dnsPrefetchingEnabled)) {
        // SAFETY: the preferences respond to `_dnsPrefetchingEnabled`, a BOOL getter without
        // arguments, called on the main thread.
        let dns_prefetching: bool = unsafe { msg_send![&*preferences, _dnsPrefetchingEnabled] };
        println!("7. anchor DNS prefetching is {dns_prefetching}");
        assert!(
            !dns_prefetching,
            "anchor DNS prefetching (_dnsPrefetchingEnabled) must be off in a fresh view"
        );
    } else {
        println!("7. anchor DNS prefetching: this WebKit has no _dnsPrefetchingEnabled, skipped");
    }

    println!("switches: all checks passed");
}

#[cfg(not(target_os = "macos"))]
fn main() {}
