//! WebKit's own feature switches, turned off for the main webview on macOS (ADR 0010).
//!
//! The script in `src-tauri/src/guard.rs` takes WebRTC away from every page and frame it reaches.
//! Two ways out stay open on macOS, and only WebKit's own switches close them:
//! - a frame whose `src` has not loaded yet shows its first, empty window, in which no script
//!   runs, and WebRTC works there (#148);
//! - `<link rel=preconnect>` connects to its host, whatever the content security policy says
//!   (#149).
//!
//! The switches are private API of WebKit and need `unsafe` code. This crate is the one place in
//! the workspace that may have it.

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "macos")]
pub use macos::{is_enabled, switch_off, switch_off_features};

/// The keys of the WebKit features that are turned off, as `+[WKPreferences _features]` names
/// them: WebRTC (#148), then `preconnect` and the hints like it (#149).
pub const SWITCHED_OFF: [&str; 4] = [
    "PeerConnectionEnabled",
    "LinkPreconnect",
    "LinkPreconnectEarlyHintsEnabled",
    "LinkDNSPrefetchEnabled",
];

/// Which of [`SWITCHED_OFF`] a WebKit has, and which it lacks.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Split {
    /// The keys `available` holds, in the order of [`SWITCHED_OFF`].
    pub found: Vec<&'static str>,
    /// The keys it does not hold, in the same order.
    pub missing: Vec<&'static str>,
}

/// Splits [`SWITCHED_OFF`] by whether `available`, the feature keys of a WebKit, holds them.
pub fn split(available: &[&str]) -> Split {
    let (found, missing) = SWITCHED_OFF
        .into_iter()
        .partition(|key| available.contains(key));
    Split { found, missing }
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (`found` and `missing` of the `Split` that `split`
    //! returns, and the contents of `SWITCHED_OFF`):
    //! 1. A WebKit without any feature keys lacks them all: `found` is empty, `missing` is
    //!    `SWITCHED_OFF` in its order.
    //! 2. A WebKit with every key, listed shuffled, twice and among other keys, has them all:
    //!    `found` is `SWITCHED_OFF` in its order, `missing` is empty.
    //! 3. A WebKit with some of the keys: `found` holds those and `missing` the rest, each in the
    //!    order of `SWITCHED_OFF`, whatever the order of `available`.
    //! 4. The features switched off are WebRTC (#148) and `preconnect` with the hints like it
    //!    (#149): `SWITCHED_OFF`, exactly and in this order.

    use super::*;

    #[test]
    fn a_webkit_without_feature_keys_lacks_every_switched_off_key() {
        let split = split(&[]);

        assert_eq!(split.found, Vec::<&str>::new());
        assert_eq!(split.missing, SWITCHED_OFF.to_vec());
    }

    #[test]
    fn a_webkit_with_every_key_has_them_all_in_switched_off_order() {
        let available = [
            "WebGPUEnabled",
            "LinkDNSPrefetchEnabled",
            "LinkPreconnect",
            "PeerConnectionEnabled",
            "LinkPreconnect",
            "MediaSourceEnabled",
            "LinkPreconnectEarlyHintsEnabled",
        ];

        let split = split(&available);

        assert_eq!(split.found, SWITCHED_OFF.to_vec());
        assert_eq!(split.missing, Vec::<&str>::new());
    }

    #[test]
    fn a_webkit_with_some_keys_splits_them_in_switched_off_order() {
        let available = [
            "LinkDNSPrefetchEnabled",
            "WebGPUEnabled",
            "PeerConnectionEnabled",
        ];

        let split = split(&available);

        assert_eq!(
            split.found,
            ["PeerConnectionEnabled", "LinkDNSPrefetchEnabled"]
        );
        assert_eq!(
            split.missing,
            ["LinkPreconnect", "LinkPreconnectEarlyHintsEnabled"]
        );
    }

    #[test]
    fn the_switched_off_features_are_webrtc_and_the_connection_hints() {
        assert_eq!(
            SWITCHED_OFF,
            [
                "PeerConnectionEnabled",
                "LinkPreconnect",
                "LinkPreconnectEarlyHintsEnabled",
                "LinkDNSPrefetchEnabled",
            ]
        );
    }
}
