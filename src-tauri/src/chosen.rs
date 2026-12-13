//! The paths the user dropped on the window or picked in a dialog. Commands take no others.
//!
//! The webview sends paths as text, and a webview that was taken over could send any. Without
//! this check it could list and read files all over the disk, and on Windows open a path on a
//! foreign server, which hands that server the user's credentials.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use vc_core::error::ErrorKind;

use crate::error::CommandError;

/// What the user dropped or picked since the app started. The app keeps one as managed state.
///
/// INVARIANT: only the window's own drop event and the dialogs opened from Rust add to it.
/// Nothing the webview sends may, or the check would be worth nothing.
#[derive(Debug, Default)]
pub struct ChosenPaths(Mutex<HashSet<PathBuf>>);

impl ChosenPaths {
    /// Remembers `paths`. From a folder on, everything in it counts as chosen.
    pub fn add(&self, paths: impl IntoIterator<Item = PathBuf>) {
        // The empty path is the start of every other, so nothing but a full path is taken.
        self.lock()
            .extend(paths.into_iter().filter(|path| path.is_absolute()));
    }

    /// Whether a command may use `path`: the user chose it, or a folder it lies in.
    ///
    /// Only the text is compared, no link is followed: one inside a chosen folder belongs to
    /// the user, and the webview cannot make one.
    pub fn check(&self, path: &str) -> Result<(), CommandError> {
        let refused = |why: &str| {
            Err(CommandError::new(
                ErrorKind::InvalidArgument,
                format!("\"{path}\" cannot be used: {why}."),
            ))
        };
        let full = Path::new(path);
        if !full.is_absolute() {
            return refused("a full path is needed");
        }
        let chosen = self.lock();
        if !is_plain(full) || !full.ancestors().any(|part| chosen.contains(part)) {
            return refused("it was not dropped or picked");
        }
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, HashSet<PathBuf>> {
        // A panic while adding leaves at worst a path out.
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Whether a drag that began in the page is under way, so that its drop chooses nothing (#120).
///
/// On Linux, wry takes any `text/uri-list` dropped on the window for paths, wherever the drag
/// began. A page that was taken over could make an element under the pointer draggable with the
/// data `file:///`: the user drags the seek bar, and the whole disk would count as chosen. Tauri's
/// event does not say where a drag came from, so the shell notes the page's own drags as GTK
/// reports them (`drag-begin` and `drag-end` on the webview).
///
/// Clones share the state: one goes with the GTK signal handlers, one is the app's state.
#[derive(Debug, Clone, Default)]
pub struct PageDrag(Arc<Mutex<Option<Drag>>>);

#[derive(Debug, Clone, Copy)]
struct Drag {
    began: Instant,
    ended: Option<Instant>,
}

impl PageDrag {
    /// How long after its end a page drag still counts: GTK may report the end of a drag before
    /// the drop on the same window.
    pub const LINGER: Duration = Duration::from_secs(1);
    /// How long a drag counts at most. A drag whose end was never reported does not keep every
    /// later drop from the file manager out.
    pub const MAX: Duration = Duration::from_secs(60);

    pub fn begin(&self, at: Instant) {
        *self.lock() = Some(Drag {
            began: at,
            ended: None,
        });
    }

    pub fn end(&self, at: Instant) {
        if let Some(drag) = self.lock().as_mut() {
            drag.ended = Some(at);
        }
    }

    /// Whether a drop at `at` may come from a drag that began in the page.
    pub fn is_active(&self, at: Instant) -> bool {
        self.lock().is_some_and(|drag| {
            let since = |then: Instant| at.saturating_duration_since(then);
            since(drag.began) < Self::MAX
                && drag.ended.is_none_or(|ended| since(ended) < Self::LINGER)
        })
    }

    fn lock(&self) -> MutexGuard<'_, Option<Drag>> {
        // A panic while the state was held leaves one of two whole values.
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Whether `path` has a shape a command may use: no device path, and no `..`, which leads out of
/// the folder the path seems to lie in. A path from anywhere but a dialog or a drop, such as one
/// in a project file, must have it before it is added.
pub fn is_plain(path: &Path) -> bool {
    !is_device_path(&path.to_string_lossy())
        && !path.components().any(|part| part == Component::ParentDir)
}

/// Whether Windows takes `path` for a device and not for a file: `\\.\PhysicalDrive0`, or
/// `\\?\` followed by anything but a drive or a share. Windows takes `/` for `\` in the first.
pub fn is_device_path(path: &str) -> bool {
    let path = path.replace('/', "\\").to_ascii_lowercase();
    if path.starts_with(r"\\.\") {
        return true;
    }
    let Some(rest) = path.strip_prefix(r"\\?\") else {
        return false;
    };
    let drive = matches!(rest.as_bytes(), [b'a'..=b'z', b':', ..]);
    !drive && !rest.starts_with(r"unc\")
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check. "Accepted" is `Ok(())` from `check`; "refused" is
    //! the whole `CommandError`: `kind` `InvalidArgument`, `message`, no `detail`. The message says
    //! that the path was not dropped or picked, unless told otherwise. No path here exists, apart
    //! from scenario 11.
    //!
    //! `ChosenPaths`
    //! 1. With nothing chosen every path is refused: files, folders, the root.
    //! 2. A chosen file is accepted; its sibling (also one whose name starts with the file's), its
    //!    folder and the root are refused.
    //! 3. Under a chosen folder the folder itself, the files in it and files nested below it are
    //!    accepted.
    //! 4. A folder whose name only starts with the chosen one's, or is its start, is refused with
    //!    the files in it; so is the folder above.
    //! 5. With the root chosen (a dropped disk) everything below is accepted.
    //! 6. A separator at the end of a chosen or a checked folder makes no difference: accepted.
    //! 7. A path with a `..` component is refused, whether it leads out of the chosen folder or
    //!    back inside.
    //! 8. A name that only contains two dots is no `..` component: accepted.
    //! 9. A relative or empty path is refused, and the message says that a full path is needed.
    //! 10. Choices add up: an earlier one stays accepted. The same path chosen twice changes
    //!     nothing: what was accepted and refused before still is.
    //! 11. A missing file under a chosen folder that exists is accepted.
    //! 12. Relative and empty paths passed to `add` make nothing accepted.
    //! 13. A device path is refused, also when it was chosen and when the root was chosen.
    //! 14. Threads can share it (`Send + Sync`, checked by the compiler), and one added through a
    //!     shared reference in a thread is accepted in another.
    //!
    //! `is_device_path` (the same on every OS)
    //! 15. Windows device and NT namespace paths are device paths, with any mix of slashes and in
    //!     any letter case: return value.
    //! 16. Drive, share and Unix paths are not, also in their `\\?\` form and with names that
    //!     start with a dot; nor is an empty path: return value.
    //!
    //! On Windows only
    //! 17. Under a chosen folder of a share its files are accepted; those of another folder, share
    //!     or server are refused.
    //! 18. Under a chosen folder of a drive its files are accepted; the same folder on another
    //!     drive and as a device path is refused.
    //! 19. A path without a drive, or without the root of one, is refused: a full path is needed.
    //!
    //! `PageDrag` (#120): `is_active` throughout
    //! 20. With no drag noted, a drop is a foreign one.
    //! 21. A drop while a page drag runs, and up to `LINGER` after its end, is the page's; from
    //!     `LINGER` on, it is foreign again.
    //! 22. A drag whose end is never reported counts for `MAX`, not longer.
    //! 23. A new drag after an ended one counts from its own start; clones share the state.
    //!
    //! `is_plain` (`check` refusing the same paths is scenarios 7 and 13)
    //! 24. An ordinary full path, also one with names that only contain two dots, is plain: return
    //!     value.
    //! 25. A path with a `..` component, and a Windows device or NT namespace path, is not: return
    //!     value.

    use super::*;
    use crate::error::CommandError;
    use std::path::{Path, PathBuf, MAIN_SEPARATOR};
    use vc_core::error::ErrorKind;

    /// The full path of `relative` (written with `/`) below the root of this OS's file system.
    fn at(relative: &str) -> PathBuf {
        relative
            .split('/')
            .fold(root(), |path, part| path.join(part))
    }

    fn root() -> PathBuf {
        PathBuf::from(if cfg!(windows) { r"C:\" } else { "/" })
    }

    /// `ChosenPaths` after the user chose `paths`, written as for [`at`].
    fn chosen(paths: &[&str]) -> ChosenPaths {
        let chosen = ChosenPaths::default();
        chosen.add(paths.iter().map(|path| at(path)));
        chosen
    }

    fn text(path: &Path) -> &str {
        path.to_str().expect("test paths are UTF-8")
    }

    fn invalid_argument(message: String) -> CommandError {
        CommandError {
            kind: ErrorKind::InvalidArgument,
            message,
            detail: None,
        }
    }

    #[track_caller]
    fn assert_accepted(chosen: &ChosenPaths, path: &Path) {
        assert_eq!(chosen.check(text(path)), Ok(()), "{path:?}");
    }

    #[track_caller]
    fn assert_refused(chosen: &ChosenPaths, path: &Path) {
        let message = format!(
            "\"{}\" cannot be used: it was not dropped or picked.",
            path.display()
        );
        assert_eq!(chosen.check(text(path)), Err(invalid_argument(message)));
    }

    #[track_caller]
    fn assert_needs_a_full_path(chosen: &ChosenPaths, path: &str) {
        let message = format!("\"{path}\" cannot be used: a full path is needed.");
        assert_eq!(chosen.check(path), Err(invalid_argument(message)));
    }

    #[test]
    fn with_nothing_chosen_every_path_is_refused() {
        let nothing = ChosenPaths::default();

        assert_refused(&nothing, &at("films/a.mp4"));
        assert_refused(&nothing, &at("films"));
        assert_refused(&nothing, &root());
    }

    #[test]
    fn a_chosen_file_is_accepted_and_what_is_around_it_refused() {
        let file = chosen(&["films/a.mp4"]);

        assert_accepted(&file, &at("films/a.mp4"));
        assert_refused(&file, &at("films/b.mp4"));
        assert_refused(&file, &at("films/a.mp4.txt"));
        assert_refused(&file, &at("films"));
        assert_refused(&file, &root());
    }

    #[test]
    fn a_chosen_folder_is_accepted_with_everything_below_it() {
        let folder = chosen(&["films"]);

        assert_accepted(&folder, &at("films"));
        assert_accepted(&folder, &at("films/a.mp4"));
        assert_accepted(&folder, &at("films/season 1/episode 1/Ünïcødé (2020).mkv"));
    }

    #[test]
    fn a_folder_that_only_shares_the_start_of_the_name_is_refused() {
        let folder = chosen(&["videos/films"]);

        assert_refused(&folder, &at("videos/films2"));
        assert_refused(&folder, &at("videos/films2/a.mp4"));
        assert_refused(&folder, &at("videos/film/a.mp4"));
        assert_refused(&folder, &at("videos"));
    }

    #[test]
    fn with_the_root_chosen_everything_below_it_is_accepted() {
        let disk = ChosenPaths::default();
        disk.add([root()]);

        assert_accepted(&disk, &root());
        assert_accepted(&disk, &at("films/a.mp4"));
    }

    #[test]
    fn a_separator_at_the_end_makes_no_difference() {
        let with_separator =
            |path: PathBuf| PathBuf::from(format!("{}{MAIN_SEPARATOR}", text(&path)));
        let plain = chosen(&["films"]);
        let separated = ChosenPaths::default();
        separated.add([with_separator(at("films"))]);

        assert_accepted(&plain, &with_separator(at("films")));
        assert_accepted(&separated, &at("films"));
        assert_accepted(&separated, &at("films/a.mp4"));
    }

    #[test]
    fn a_path_with_a_parent_component_is_refused_wherever_it_leads() {
        let folder = chosen(&["films"]);

        assert_refused(&folder, &at("films/../other/x.mp4"));
        assert_refused(&folder, &at("films/.."));
        // Back inside the chosen folder: still no path the user chose or the import found.
        assert_refused(&folder, &at("films/season 1/../a.mp4"));
        assert_refused(&folder, &at("films/../films/a.mp4"));
    }

    #[test]
    fn a_name_that_only_contains_two_dots_is_accepted() {
        let folder = chosen(&["films"]);

        assert_accepted(&folder, &at("films/..a.mp4"));
        assert_accepted(&folder, &at("films/a..b.mp4"));
        assert_accepted(&folder, &at("films/to be continued../a.mp4"));
    }

    #[test]
    fn a_relative_or_empty_path_is_refused_for_want_of_a_full_path() {
        let folder = chosen(&["films"]);

        for path in [
            "",
            "a.mp4",
            "films/a.mp4",
            "./films/a.mp4",
            "../films/a.mp4",
        ] {
            assert_needs_a_full_path(&folder, path);
        }
    }

    #[test]
    fn choices_add_up_and_a_path_chosen_twice_changes_nothing() {
        let chosen = chosen(&["films"]);
        chosen.add([at("holiday.mov")]);
        chosen.add([at("holiday.mov"), at("films")]);
        chosen.add([]);

        assert_accepted(&chosen, &at("films/a.mp4"));
        assert_accepted(&chosen, &at("holiday.mov"));
        assert_refused(&chosen, &at("other.mov"));
    }

    #[test]
    fn a_missing_file_under_a_chosen_folder_is_accepted() {
        let dir = tempfile::tempdir().unwrap();
        let chosen = ChosenPaths::default();
        chosen.add([dir.path().to_owned()]);

        assert_accepted(&chosen, &dir.path().join("gone.mp4"));
    }

    #[test]
    fn relative_and_empty_paths_passed_to_add_make_nothing_accepted() {
        let chosen = ChosenPaths::default();
        chosen.add(["", ".", "films", "films/a.mp4"].map(PathBuf::from));

        assert_refused(&chosen, &root());
        assert_refused(&chosen, &at("films"));
        assert_refused(&chosen, &at("films/a.mp4"));
        assert_needs_a_full_path(&chosen, "films/a.mp4");
        assert_needs_a_full_path(&chosen, "");
    }

    #[test]
    fn a_device_path_is_refused_even_if_chosen() {
        let chosen = ChosenPaths::default();
        chosen.add([
            root(),
            PathBuf::from("//./pipe"),
            PathBuf::from("//./pipe/x"),
            PathBuf::from(r"\\.\PhysicalDrive0"),
        ]);

        // A full path on every OS, so the refusal is not for want of one. On Unix it also lies
        // below the chosen root.
        assert_refused(&chosen, Path::new("//./pipe/x"));
        // Not a full path on Unix; which message it gets there is not the point.
        assert!(chosen.check(r"\\.\PhysicalDrive0").is_err());
    }

    #[test]
    fn threads_can_share_it() {
        fn shareable<T: Send + Sync>(_: &T) {}
        let chosen = ChosenPaths::default();
        shareable(&chosen);

        std::thread::scope(|scope| {
            scope.spawn(|| chosen.add([at("films")]));
        });

        assert_accepted(&chosen, &at("films/a.mp4"));
    }

    // ----- is_device_path -----

    #[test]
    fn windows_device_and_nt_namespace_paths_are_device_paths() {
        for path in [
            r"\\.\PhysicalDrive0",
            r"\\.\pipe\x",
            r"\\.\C:\films\a.mp4",
            "//./pipe/x",
            r"\/.\x",
            r"/\./x",
            r"\\?\GLOBALROOT\Device\x",
            r"\\?\globalroot\Device\x",
            "//?/GLOBALROOT/Device/x",
            r"\\?\Volume{26a21bda-a627-11d7-9931-806e6f6e6963}\x",
            r"\\?\volume{26a21bda-a627-11d7-9931-806e6f6e6963}\x",
        ] {
            assert!(is_device_path(path), "{path}");
        }
    }

    #[test]
    fn drive_share_and_unix_paths_are_no_device_paths() {
        for path in [
            r"\\server\share\film.mp4",
            "//server/share/film.mp4",
            r"\\.hidden\share\film.mp4",
            r"C:\films\a.mp4",
            "C:/films/a.mp4",
            r"\\?\C:\films\a.mp4",
            r"\\?\UNC\server\share\a.mp4",
            "/films/a.mp4",
            "/.hidden/a.mp4",
            "./a.mp4",
            "",
        ] {
            assert!(!is_device_path(path), "{path:?}");
        }
    }

    // ----- is_plain -----

    #[test]
    fn an_ordinary_full_path_is_plain() {
        for path in [
            at("films/a.mp4"),
            at("films/season 1/Ünïcødé (2020).mkv"),
            at("films/..a.mp4"),
            at("films/a..b.mp4"),
            root(),
        ] {
            assert!(is_plain(&path), "{path:?}");
        }
    }

    #[test]
    fn a_parent_component_or_a_device_path_is_not_plain() {
        for path in [
            at("films/../other/x.mp4"),
            at("films/.."),
            at("films/../films/a.mp4"),
            PathBuf::from(r"\\.\PhysicalDrive0"),
            PathBuf::from("//./pipe/x"),
            PathBuf::from(r"\\?\GLOBALROOT\x"),
            PathBuf::from("//?/GLOBALROOT/Device/x"),
            PathBuf::from(r"\\?\Volume{26a21bda-a627-11d7-9931-806e6f6e6963}\x"),
        ] {
            assert!(!is_plain(&path), "{path:?}");
        }
    }

    // ----- on Windows only -----

    #[cfg(windows)]
    #[test]
    fn a_chosen_folder_of_a_share_is_accepted_and_other_folders_shares_and_servers_refused() {
        let chosen = ChosenPaths::default();
        chosen.add([PathBuf::from(r"\\server\share\films")]);

        assert_accepted(&chosen, Path::new(r"\\server\share\films\a.mp4"));
        assert_refused(&chosen, Path::new(r"\\server\share\other\a.mp4"));
        assert_refused(&chosen, Path::new(r"\\server\other\films\a.mp4"));
        assert_refused(&chosen, Path::new(r"\\other\share\films\a.mp4"));
    }

    #[cfg(windows)]
    #[test]
    fn a_chosen_folder_of_a_drive_is_accepted_on_that_drive_only() {
        let chosen = chosen(&["films"]);

        assert_accepted(&chosen, Path::new(r"C:\films\a.mp4"));
        assert_refused(&chosen, Path::new(r"D:\films\a.mp4"));
        assert_refused(&chosen, Path::new(r"\\.\C:\films\a.mp4"));
    }

    #[cfg(windows)]
    #[test]
    fn a_path_without_a_drive_or_its_root_is_refused_for_want_of_a_full_path() {
        let chosen = chosen(&["films"]);

        assert_needs_a_full_path(&chosen, r"\films\a.mp4");
        assert_needs_a_full_path(&chosen, r"C:films\a.mp4");
    }

    #[test]
    fn with_no_page_drag_a_drop_is_foreign() {
        assert!(!PageDrag::default().is_active(Instant::now()));
    }

    #[test]
    fn a_page_drag_counts_until_linger_after_its_end() {
        let drag = PageDrag::default();
        let start = Instant::now();
        drag.begin(start);
        assert!(drag.is_active(start + Duration::from_secs(5)));

        let end = start + Duration::from_secs(10);
        drag.end(end);

        assert!(drag.is_active(end));
        assert!(drag.is_active(end + PageDrag::LINGER - Duration::from_millis(1)));
        assert!(!drag.is_active(end + PageDrag::LINGER));
    }

    #[test]
    fn a_drag_whose_end_is_never_reported_counts_for_max_only() {
        let drag = PageDrag::default();
        let start = Instant::now();
        drag.begin(start);

        assert!(drag.is_active(start + PageDrag::MAX - Duration::from_millis(1)));
        assert!(!drag.is_active(start + PageDrag::MAX));
    }

    #[test]
    fn a_new_drag_counts_from_its_own_start_and_clones_share_it() {
        let drag = PageDrag::default();
        let handler = drag.clone();
        let start = Instant::now();
        handler.begin(start);
        handler.end(start);
        let later = start + Duration::from_secs(120);

        handler.begin(later);

        assert!(drag.is_active(later + Duration::from_secs(1)));
    }
}
