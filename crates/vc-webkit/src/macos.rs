//! The calls into WebKit's private feature API. The only module of the crate with `unsafe`.
//!
//! WebKit lists its features as `_WKFeature` objects (`+[WKPreferences _features]`), each with a
//! `key`. A `WKPreferences` turns one on or off with `-_setEnabled:forFeature:` and tells its
//! state with `-_isEnabledForFeature:`. The preferences of a live view take a change at once, in
//! the pages it already shows too (measured on macOS 26.6, #148). None of this is public, so
//! every selector is looked up before it is sent: a WebKit without it leaves the feature alone.
#![allow(unsafe_code)]

use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, Sel};
use objc2::{class, msg_send, sel};
use objc2_foundation::{NSArray, NSString};
use objc2_web_kit::{WKPreferences, WKWebView};

use crate::{split, SWITCHED_OFF};

/// Turns off each of [`SWITCHED_OFF`] in the preferences of `view`, which take effect in its pages
/// at once. Returns the keys that are not off afterwards: those this WebKit does not have, and
/// any it ignored, as each one is read back.
pub fn switch_off_features(view: &WKWebView) -> Vec<&'static str> {
    let Some(preferences) = preferences_with(view, sel!(_setEnabled:forFeature:)) else {
        return SWITCHED_OFF.to_vec();
    };
    let features = features();
    let keys: Vec<&str> = features.iter().map(|(key, _)| key.as_str()).collect();
    let split = split(&keys);
    for key in &split.found {
        // Never `None`: `split.found` holds only keys taken from `features`.
        let Some((_, feature)) = features.iter().find(|(name, _)| name == key) else {
            continue;
        };
        // SAFETY: `preferences` responds to this selector (checked above), which takes a BOOL and
        // a `_WKFeature` from `+[WKPreferences _features]` and returns nothing.
        let () = unsafe { msg_send![&*preferences, _setEnabled: false, forFeature: &**feature] };
    }
    let mut still_on = split.missing;
    // A later WebKit may keep the selector but ignore it: each key counts only once it reads off.
    // One that cannot be read back (`None`) counts as still on.
    still_on.extend(
        split
            .found
            .into_iter()
            .filter(|key| is_enabled(view, key) != Some(false)),
    );
    still_on
}

/// Whether the feature `key` is on in the preferences of `view`; `None` when this WebKit does not
/// have it.
pub fn is_enabled(view: &WKWebView, key: &str) -> Option<bool> {
    let preferences = preferences_with(view, sel!(_isEnabledForFeature:))?;
    let (_, feature) = features().into_iter().find(|(name, _)| name == key)?;
    // SAFETY: `preferences` responds to this selector (checked above), which takes a `_WKFeature`
    // from `+[WKPreferences _features]` and returns a BOOL.
    let enabled: bool = unsafe { msg_send![&*preferences, _isEnabledForFeature: &*feature] };
    Some(enabled)
}

/// Turns the features off in the webview of `window` ([`switch_off_features`]). Logs an error for
/// each one that is still on, or one line saying all are off, so a log without either shows that
/// the switch never ran.
pub fn switch_off<R: tauri::Runtime>(window: &tauri::WebviewWindow<R>) -> tauri::Result<()> {
    window.with_webview(|webview| {
        // SAFETY: on macOS `inner` is the window's `WKWebView`, which lives while this closure,
        // which Tauri runs on the main thread, holds `webview`.
        let view = unsafe { &*webview.inner().cast::<WKWebView>() };
        let still_on = switch_off_features(view);
        for key in &still_on {
            tracing::error!(key, "A WebKit feature the app turns off is still on");
        }
        if still_on.is_empty() {
            tracing::info!("WebKit's WebRTC and connection-hint features are off");
        }
    })
}

/// The preferences of `view`, if they respond to `selector`.
fn preferences_with(view: &WKWebView, selector: Sel) -> Option<Retained<WKPreferences>> {
    // SAFETY: both getters are plain properties of a valid view and its configuration.
    let preferences = unsafe { view.configuration().preferences() };
    preferences
        .respondsToSelector(selector)
        .then_some(preferences)
}

/// Every feature this WebKit lists, with its key; empty when it lists none.
fn features() -> Vec<(String, Retained<NSObject>)> {
    let class = class!(WKPreferences);
    if !class.metaclass().responds_to(sel!(_features)) {
        return Vec::new();
    }
    // SAFETY: the class responds to `_features` (checked above), which returns an array of
    // `_WKFeature`, or nil.
    let Some(features): Option<Retained<NSArray<NSObject>>> =
        (unsafe { msg_send![class, _features] })
    else {
        return Vec::new();
    };
    features
        .iter()
        .filter_map(|feature| {
            if !feature.respondsToSelector(sel!(key)) {
                return None;
            }
            // SAFETY: the feature responds to `key` (checked above), which returns an NSString,
            // or nil.
            let key: Option<Retained<NSString>> = unsafe { msg_send![&*feature, key] };
            Some((key?.to_string(), feature))
        })
        .collect()
}
