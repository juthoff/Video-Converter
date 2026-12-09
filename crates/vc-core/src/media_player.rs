//! The Media Player compatibility profile.
//!
//! The rules come from `juthoff/Media-Player` and are documented, with sources, in
//! `docs/media-player-compatibility.md`.

use std::path::Path;

/// File extensions Media Player indexes. Anything else is never scanned.
pub const SUPPORTED_EXTENSIONS: [&str; 2] = ["mp4", "m4v"];

/// Whether Media Player would index a file with this name.
///
/// Only the extension is judged, ignoring case. The container and codecs are a separate check.
pub fn has_supported_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            SUPPORTED_EXTENSIONS
                .iter()
                .any(|supported| supported.eq_ignore_ascii_case(ext))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_mp4_and_m4v_in_any_case() {
        for name in [
            "Film (2020).mp4",
            "Film.M4V",
            "Show/Season 01/01 - Pilot.Mp4",
        ] {
            assert!(has_supported_extension(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn rejects_other_containers_and_missing_extensions() {
        for name in ["Film.mkv", "Film.mov", "Film", "Film.mp4.part", ".mp4"] {
            assert!(!has_supported_extension(Path::new(name)), "{name}");
        }
    }
}
