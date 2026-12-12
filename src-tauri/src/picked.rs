//! The names the user gave exports in the Save dialog. `add_export` takes no other target.
//!
//! The webview sends the target as text, and a webview that was taken over could send any: it
//! could make the app write, or replace, a file anywhere. The Save dialog is opened from Rust,
//! asks before it replaces a file, and is the only way a name gets here.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use vc_core::error::ErrorKind;

use crate::error::CommandError;

/// The extensions Media Player looks at (`verdict.go`, "extension").
const EXTENSIONS: [&str; 2] = ["mp4", "m4v"];

/// The name picked in the Save dialog for each source, not used yet. The app keeps one as
/// managed state. A new pick for a source replaces the one before, so it holds at most one name
/// per file the user chose.
///
/// INVARIANT: only `pick_output`, with what the dialog returned, keeps a name here. Nothing
/// the webview sends may.
#[derive(Debug, Default)]
pub struct PickedTargets(Mutex<HashMap<PathBuf, PathBuf>>);

impl PickedTargets {
    /// Keeps `path`, which the user named in the Save dialog for the export of `source`.
    ///
    /// Refuses a name Media Player would not look at, and the source itself, which an export
    /// never replaces (ADR 0006; the export checks again by file identity).
    pub fn keep(&self, path: PathBuf, source: &Path) -> Result<PathBuf, CommandError> {
        let plays = path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                EXTENSIONS
                    .iter()
                    .any(|known| extension.eq_ignore_ascii_case(known))
            });
        if !plays {
            return Err(CommandError::new(
                ErrorKind::InvalidArgument,
                "Media Player plays files that end in .mp4 or .m4v only. Choose such a name.",
            ));
        }
        if path == source {
            return Err(CommandError::new(
                ErrorKind::InvalidArgument,
                "The export cannot replace the file it is made from. Choose another name.",
            ));
        }
        self.lock().insert(source.to_owned(), path.clone());
        Ok(path)
    }

    /// Takes the name picked for `source`, if it is `target`: it is used once, as the dialog
    /// asked once. Gives the kept path, which is what the export writes to.
    pub fn take(&self, source: &Path, target: &str) -> Result<PathBuf, CommandError> {
        let mut picked = self.lock();
        if picked
            .get(source)
            .is_some_and(|kept| kept == Path::new(target))
        {
            if let Some(kept) = picked.remove(source) {
                return Ok(kept);
            }
        }
        Err(CommandError::new(
            ErrorKind::InvalidArgument,
            format!(
                "\"{target}\" cannot be used: it was not chosen in the Save dialog for this file."
            ),
        ))
    }

    /// Puts back a name that was taken for `source` but not used, unless a newer one was picked.
    pub fn give_back(&self, source: &Path, target: PathBuf) {
        self.lock().entry(source.to_owned()).or_insert(target);
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<PathBuf, PathBuf>> {
        // A panic while keeping leaves at worst a name out.
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (no path here exists):
    //! 1. A picked `.mp4` or `.m4v` name, in any letter case, is kept and then taken for its
    //!    source: returned paths.
    //! 2. A name that was not picked, or was picked for another source, is refused, and the
    //!    message says it was not chosen in the Save dialog for this file: `kind`, `message`.
    //! 3. A name without the extension Media Player looks at is refused and not kept: `kind`,
    //!    `message`, `take()`.
    //! 4. The source itself is refused and not kept: `kind`, `message`, `take()`.
    //! 5. A name is taken once; given back it can be taken again: `take()`.
    //! 6. A new pick for a source replaces the one before, and a name given back does not
    //!    replace a newer pick: `take()`.

    use super::*;

    fn at(name: &str) -> PathBuf {
        std::env::temp_dir().join(name)
    }

    fn text(path: &Path) -> &str {
        path.to_str().unwrap()
    }

    #[test]
    fn a_picked_mp4_or_m4v_name_is_kept_and_taken_for_its_source() {
        let picked = PickedTargets::default();
        for name in ["Film.mp4", "Film.M4V"] {
            let path = at(name);

            assert_eq!(picked.keep(path.clone(), &at("film.mkv")).unwrap(), path);
            assert_eq!(picked.take(&at("film.mkv"), text(&path)).unwrap(), path);
        }
    }

    #[test]
    fn a_name_not_picked_for_this_source_is_refused() {
        let picked = PickedTargets::default();
        let path = at("Film.mp4");
        picked.keep(path.clone(), &at("a.mkv")).unwrap();

        for (source, target) in [(at("b.mkv"), path.clone()), (at("a.mkv"), at("Other.mp4"))] {
            let error = picked.take(&source, text(&target)).unwrap_err();

            assert_eq!(error.kind, ErrorKind::InvalidArgument);
            assert!(
                error
                    .message
                    .ends_with("it was not chosen in the Save dialog for this file."),
                "{}",
                error.message
            );
        }
    }

    #[test]
    fn a_name_media_player_would_not_look_at_is_refused() {
        let picked = PickedTargets::default();
        for name in ["Film.mkv", "Film", "Film.mp4.part"] {
            let path = at(name);

            let error = picked.keep(path.clone(), &at("film.mkv")).unwrap_err();

            assert_eq!(error.kind, ErrorKind::InvalidArgument);
            assert!(error.message.contains(".mp4 or .m4v"), "{}", error.message);
            assert!(picked.take(&at("film.mkv"), text(&path)).is_err());
        }
    }

    #[test]
    fn the_source_itself_is_refused() {
        let picked = PickedTargets::default();
        let source = at("Film.mp4");

        let error = picked.keep(source.clone(), &source).unwrap_err();

        assert_eq!(error.kind, ErrorKind::InvalidArgument);
        assert!(error
            .message
            .contains("cannot replace the file it is made from"));
        assert!(picked.take(&source, text(&source)).is_err());
    }

    #[test]
    fn a_name_is_taken_once_and_can_be_given_back() {
        let picked = PickedTargets::default();
        let source = at("film.mkv");
        let path = at("Film.mp4");
        picked.keep(path.clone(), &source).unwrap();

        let taken = picked.take(&source, text(&path)).unwrap();
        assert!(picked.take(&source, text(&path)).is_err());
        picked.give_back(&source, taken);

        assert_eq!(picked.take(&source, text(&path)).unwrap(), path);
    }

    #[test]
    fn a_new_pick_replaces_the_one_before() {
        let picked = PickedTargets::default();
        let source = at("film.mkv");
        picked.keep(at("One.mp4"), &source).unwrap();
        picked.keep(at("Two.mp4"), &source).unwrap();

        assert!(picked.take(&source, text(&at("One.mp4"))).is_err());
        let two = picked.take(&source, text(&at("Two.mp4"))).unwrap();
        picked.keep(at("Three.mp4"), &source).unwrap();
        picked.give_back(&source, two);

        assert_eq!(
            picked.take(&source, text(&at("Three.mp4"))).unwrap(),
            at("Three.mp4")
        );
    }
}
