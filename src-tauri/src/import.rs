//! Turns what the user dropped or picked (files and folders) into the list of files to read.
//!
//! A folder is searched for files with a video extension (`vc_core::media::VIDEO_EXTENSIONS`);
//! a file the user named is kept whatever it is, so that probing it can say why it is no video.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use vc_core::error::ErrorKind;
use vc_core::media::has_video_extension;

use crate::error::CommandError;

/// How many folder levels below a given folder are searched. Film collections are a few levels
/// deep; a limit keeps a dropped home folder or disk from being walked to its last corner.
pub const MAX_DEPTH: usize = 16;

/// The most files one call returns. Each becomes a row in the library and one run of ffprobe.
pub const MAX_FILES: usize = 10_000;

/// The most directory entries one call looks at, so that a folder with millions of other files
/// ends the search in seconds, not minutes.
pub const MAX_ENTRIES: usize = 200_000;

/// The limits of one search. [`expand_paths`] uses the constants; tests use small ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_depth: usize,
    pub max_files: usize,
    pub max_entries: usize,
}

/// The files to read. Mirrored as `ExpandedPaths` in `ui/src/backend.ts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Expanded {
    pub files: Vec<String>,
    /// A limit was reached and files were left out.
    pub truncated: bool,
}

/// The state of one search: what was found, and how much of the limits is used.
struct Search {
    limits: Limits,
    files: Vec<String>,
    /// The paths in `files`, to keep each only once.
    seen: HashSet<String>,
    entries: usize,
    truncated: bool,
}

impl Search {
    /// Adds `file` unless it is there already. `false` when the file limit is reached.
    fn keep(&mut self, file: String) -> bool {
        if self.seen.contains(&file) {
            return true;
        }
        if self.files.len() >= self.limits.max_files {
            self.truncated = true;
            return false;
        }
        self.seen.insert(file.clone());
        self.files.push(file);
        true
    }

    /// Collects the video files in `folder` and below, sorted by path without regard to case.
    fn folder(&mut self, folder: &Path) {
        let mut found: Vec<String> = Vec::new();
        // Folders still to read, with their level below `folder`.
        let mut pending: Vec<(PathBuf, usize)> = vec![(folder.to_owned(), 0)];
        'search: while let Some((dir, depth)) = pending.pop() {
            // A folder that cannot be read (no permission, gone meanwhile) holds nothing for
            // the user; the rest of the search goes on.
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                self.entries += 1;
                if self.entries > self.limits.max_entries {
                    self.truncated = true;
                    break 'search;
                }
                // Hidden by name. This also passes over the `._film.mp4` companions macOS writes
                // on foreign disks: they have a video extension and are no video.
                if entry.file_name().to_string_lossy().starts_with('.') {
                    continue;
                }
                let path = entry.path();
                // The entry's own type: a link is a link here, whatever it points to.
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    if depth < self.limits.max_depth {
                        pending.push((path, depth + 1));
                    }
                    continue;
                }
                // INVARIANT: a link to a folder is never entered. It could lead back up the
                // tree, and the search would never end. A link to a file is that file.
                let is_file = kind.is_file() || (kind.is_symlink() && path.is_file());
                if !is_file || !has_video_extension(&path) {
                    continue;
                }
                // The UI gets paths as text. A name that is no text cannot be sent, shown or
                // handed to FFmpeg, so it is left out.
                let Some(text) = path.to_str() else {
                    continue;
                };
                // Listed already, for example given by itself next to its folder. It must not
                // use up the limit a second time.
                if self.seen.contains(text) {
                    continue;
                }
                // Which files made it by now is the order the system lists them in, not the
                // sorted one.
                if self.files.len() + found.len() >= self.limits.max_files {
                    self.truncated = true;
                    break 'search;
                }
                found.push(text.to_owned());
            }
        }
        // The path itself as second key: names that differ only in case keep a fixed order.
        found.sort_by_cached_key(|path| (path.to_lowercase(), path.clone()));
        for file in found {
            self.keep(file);
        }
    }
}

/// [`expand_paths`] with limits of the caller's choosing.
pub fn expand_with(paths: &[PathBuf], limits: &Limits) -> Result<Expanded, CommandError> {
    if let Some(relative) = paths.iter().find(|path| !path.is_absolute()) {
        return Err(CommandError::new(
            ErrorKind::InvalidArgument,
            format!(
                "\"{}\" cannot be added: a full path is needed.",
                relative.display()
            ),
        ));
    }

    let mut search = Search {
        limits: *limits,
        files: Vec::new(),
        seen: HashSet::new(),
        entries: 0,
        truncated: false,
    };
    for path in paths {
        if search.truncated {
            break;
        }
        // `is_dir` follows links: a link to a folder that the user named is searched. Only the
        // links found inside a folder are passed over.
        if path.is_dir() {
            search.folder(path);
        } else if let Some(text) = path.to_str() {
            // A file, or nothing at all: reading it later says what is wrong with it.
            search.keep(text.to_owned());
        }
    }
    Ok(Expanded {
        files: search.files,
        truncated: search.truncated,
    })
}

/// Turns the files and folders the user gave into the files to read, in the order given.
///
/// A file is kept as it is. A folder is replaced by the video files in it and below it, sorted
/// by path; hidden entries and links to folders are passed over. Every path must be absolute.
pub fn expand_paths(paths: &[PathBuf]) -> Result<Expanded, CommandError> {
    expand_with(
        paths,
        &Limits {
            max_depth: MAX_DEPTH,
            max_files: MAX_FILES,
            max_entries: MAX_ENTRIES,
        },
    )
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (real files in temporary folders):
    //! 1. The limits are 16 folder levels, 10 000 files and 200 000 entries: `MAX_DEPTH`,
    //!    `MAX_FILES`, `MAX_ENTRIES`.
    //! 2. `Expanded` reaches the UI as `files` and `truncated`: JSON value.
    //! 3. Nothing given is nothing found: `files`, `truncated`.
    //! 4. A relative or empty path is an invalid argument naming it, also next to valid paths:
    //!    `kind`, `message`.
    //! 5. A given file is kept whatever its extension, and a given path that does not exist is
    //!    kept too: `files`, `truncated`.
    //! 6. A given folder is searched recursively for video files only, sorted by full path
    //!    ignoring case: `files`, `truncated`.
    //! 7. Hidden files and hidden folders (name starting with `.`) inside a folder are skipped:
    //!    `files`.
    //! 8. Given paths keep the order they were given in; each folder's files are sorted on their
    //!    own: `files`.
    //! 9. A path found twice is kept once, at its first place: `files`.
    //! 10. Folders deeper than `max_depth` below a given folder are not entered: `files`.
    //! 11. `expand_paths` searches 16 levels deep and no deeper: `files`.
    //! 12. A symbolic link to a folder is not followed; one to a video file is kept (Unix only):
    //!     `files`.
    //! 13. An unreadable sub-folder is skipped silently (Unix only): `files`, `truncated`.
    //! 14. A name found in a folder that is not UTF-8 is skipped (Unix only, where the file
    //!     system allows such names): `files`.
    //! 15. Reaching `max_files` stops with what was found so far and says so: length of `files`,
    //!     its members, `truncated`.
    //! 16. `max_files` also counts given files: `files`, `truncated`.
    //! 17. Reaching `max_entries` stops with what was found so far and says so: `files`
    //!     (a subset of the videos), `truncated`.
    //! 18. A folder and a file inside it given together list the file once, at its first place,
    //!     and are not truncated under the limits, in either order: `files`, `truncated`.
    //! 19. Exactly `max_files` files, in a folder or given, are not truncated; one more is:
    //!     `files`, `truncated`.
    //! 20. A file given before its folder does not count twice against `max_files`: with
    //!     `max_files` equal to the number of distinct files, all are kept and nothing is
    //!     truncated: `files`, `truncated`.
    //! 21. A given folder whose own name starts with `.` is searched (the user named it), still
    //!     skipping hidden entries inside it: `files`.
    //! 22. A given hidden file is kept: `files`, `truncated`.

    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};
    use tempfile::TempDir;
    use vc_core::error::ErrorKind;

    /// A new empty folder. Named without a leading dot (tempfile's default is `.tmp…`), so that
    /// skipping hidden entries inside folders cannot be confused with the given folder itself.
    fn folder() -> TempDir {
        tempfile::Builder::new()
            .prefix("vc-import-")
            .tempdir()
            .unwrap()
    }

    /// Creates the file `relative` (and its parent folders) under `root`, and returns its path.
    /// Creates the file `relative` (written with `/`) below `root` and returns its path.
    fn touch(root: &Path, relative: &str) -> PathBuf {
        // Part by part: joined as one text, the path would keep its `/` on Windows and differ
        // from the `\` the search returns.
        let path = relative
            .split('/')
            .fold(root.to_owned(), |path, part| path.join(part));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"x").unwrap();
        path
    }

    fn text(path: &Path) -> String {
        path.to_str().expect("test paths are UTF-8").to_owned()
    }

    fn texts(paths: &[PathBuf]) -> Vec<String> {
        paths.iter().map(|path| text(path)).collect()
    }

    fn expanded(paths: &[PathBuf]) -> Expanded {
        expand_paths(paths).unwrap_or_else(|error| panic!("{error:?}"))
    }

    fn limits(max_depth: usize, max_files: usize, max_entries: usize) -> Limits {
        Limits {
            max_depth,
            max_files,
            max_entries,
        }
    }

    #[test]
    fn the_limits_are_16_levels_10_000_files_and_200_000_entries() {
        // The UI says "Only the first 10,000 files were added." when `truncated` is set.
        assert_eq!(MAX_DEPTH, 16);
        assert_eq!(MAX_FILES, 10_000);
        assert_eq!(MAX_ENTRIES, 200_000);
    }

    #[test]
    fn expanded_reaches_the_ui_as_files_and_truncated() {
        let value = Expanded {
            files: vec!["/videos/a.mp4".to_owned(), "/videos/b.mkv".to_owned()],
            truncated: true,
        };

        assert_eq!(
            serde_json::to_value(&value).unwrap(),
            serde_json::json!({ "files": ["/videos/a.mp4", "/videos/b.mkv"], "truncated": true })
        );
    }

    #[test]
    fn nothing_given_is_nothing_found() {
        assert_eq!(
            expanded(&[]),
            Expanded {
                files: Vec::new(),
                truncated: false
            }
        );
    }

    #[test]
    fn a_relative_or_empty_path_is_an_invalid_argument_naming_it() {
        let root = folder();
        let video = touch(root.path(), "a.mp4");
        for relative in ["Movies/film.mp4", "film.mp4", ""] {
            let given = [video.clone(), PathBuf::from(relative)];

            let error = expand_paths(&given).expect_err("a relative path");

            assert_eq!(error.kind, ErrorKind::InvalidArgument, "{relative:?}");
            assert!(
                error.message.contains(relative),
                "{relative:?} not named in {:?}",
                error.message
            );
        }
    }

    #[test]
    fn a_given_file_is_kept_whatever_its_extension_and_a_missing_path_too() {
        let root = folder();
        let notes = touch(root.path(), "notes.txt");
        let no_extension = touch(root.path(), "Makefile");
        let missing = root.path().join("gone.mp4");
        let given = [notes, no_extension, missing];

        let result = expanded(&given);

        assert_eq!(
            result,
            Expanded {
                files: texts(&given),
                truncated: false
            }
        );
    }

    #[test]
    fn a_given_folder_is_searched_recursively_for_video_files_sorted_by_path_ignoring_case() {
        let root = folder();
        let r = root.path();
        let b = touch(r, "b.mp4");
        let a = touch(r, "A.MOV");
        let c_mkv = touch(r, "C.mkv");
        let nested = touch(r, "c/a.webm");
        let deep = touch(r, "Season 1/Episode 01/Ünïcødé.m2ts");
        touch(r, "notes.txt");
        touch(r, "cover.jpg");
        touch(r, "c/subtitles.srt");
        touch(r, "Makefile");

        let result = expanded(&[r.to_owned()]);

        // Lower-cased: "a.mov" < "b.mp4" < "c.mkv" < "c/a.webm" ('.' sorts before '/') <
        // "season 1/…".
        assert_eq!(
            result,
            Expanded {
                files: texts(&[a, b, c_mkv, nested, deep]),
                truncated: false
            }
        );
    }

    #[test]
    fn hidden_files_and_hidden_folders_inside_a_folder_are_skipped() {
        let root = folder();
        let r = root.path();
        let visible = touch(r, "film.mp4");
        touch(r, ".hidden.mp4");
        touch(r, "._film.mp4");
        touch(r, ".cache/clip.mp4");
        touch(r, "shows/.Trash/old.mkv");
        let visible_nested = touch(r, "shows/pilot.mkv");

        let result = expanded(&[r.to_owned()]);

        assert_eq!(result.files, texts(&[visible, visible_nested]));
    }

    #[test]
    fn given_paths_keep_their_order_and_each_folders_files_are_sorted_on_their_own() {
        let first = folder();
        let second = folder();
        let z = touch(second.path(), "z.mp4");
        let y = touch(second.path(), "y.mp4");
        let lone = touch(first.path(), "lone file.avi");
        let b = touch(first.path(), "inner/b.mkv");
        let a = touch(first.path(), "inner/a.mkv");
        let inner = first.path().join("inner");
        // The second folder first, then a single file, then the first folder's sub-folder.
        let given = [second.path().to_owned(), lone.clone(), inner];

        let result = expanded(&given);

        assert_eq!(result.files, texts(&[y, z, lone, a, b]));
    }

    #[test]
    fn a_path_found_twice_is_kept_once_at_its_first_place() {
        let root = folder();
        let a = touch(root.path(), "a.mp4");
        let b = touch(root.path(), "b.mp4");
        let given = [b.clone(), root.path().to_owned(), a.clone(), b.clone()];

        let result = expanded(&given);

        assert_eq!(result.files, texts(&[b, a]));
    }

    #[test]
    fn folders_deeper_than_max_depth_are_not_entered() {
        let root = folder();
        let r = root.path();
        let level0 = touch(r, "0.mp4");
        let level1 = touch(r, "d1/1.mp4");
        let level2 = touch(r, "d1/d2/2.mp4");
        touch(r, "d1/d2/d3/3.mp4");
        touch(r, "d1/d2/d3/d4/4.mp4");

        let result = expand_with(&[r.to_owned()], &limits(2, 100, 1000)).unwrap();

        assert_eq!(
            result,
            Expanded {
                files: texts(&[level0, level1, level2]),
                truncated: false
            }
        );
    }

    #[test]
    fn expand_paths_searches_16_levels_deep_and_no_deeper() {
        let root = folder();
        let sixteen: Vec<String> = (1..=16).map(|level| format!("d{level:02}")).collect();
        let deepest_searched = touch(root.path(), &format!("{}/in.mp4", sixteen.join("/")));
        touch(root.path(), &format!("{}/d17/out.mp4", sixteen.join("/")));

        let result = expanded(&[root.path().to_owned()]);

        assert_eq!(result.files, texts(&[deepest_searched]));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_folder_is_not_followed_and_a_link_to_a_video_is_kept() {
        use std::os::unix::fs::symlink;
        let elsewhere = folder();
        let outside_video = touch(elsewhere.path(), "outside.mp4");
        let root = folder();
        let own = touch(root.path(), "own.mp4");
        symlink(elsewhere.path(), root.path().join("linked folder")).unwrap();
        let linked_video = root.path().join("linked.mp4");
        symlink(outside_video, &linked_video).unwrap();

        let result = expanded(&[root.path().to_owned()]);

        assert_eq!(result.files, texts(&[linked_video, own]));
    }

    /// Gives a folder its permissions back, so that the temporary folder can be removed even
    /// when the test fails.
    #[cfg(unix)]
    struct Unlock(PathBuf);

    #[cfg(unix)]
    impl Drop for Unlock {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_sub_folder_is_skipped_silently() {
        use std::os::unix::fs::PermissionsExt;
        let root = folder();
        let readable = touch(root.path(), "a.mp4");
        let after = touch(root.path(), "z.mp4");
        touch(root.path(), "locked/secret.mp4");
        let locked = root.path().join("locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let _unlock = Unlock(locked.clone());
        if fs::read_dir(&locked).is_ok() {
            // Running as root: permissions do not lock anything, so there is nothing to test.
            return;
        }

        let result = expanded(&[root.path().to_owned()]);

        assert_eq!(
            result,
            Expanded {
                files: texts(&[readable, after]),
                truncated: false
            }
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_name_that_is_not_utf8_is_skipped() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let root = folder();
        let good = touch(root.path(), "good.mp4");
        // Linux allows such a name; macOS refuses to create it, and then only `good` is there.
        let _ = fs::write(root.path().join(OsStr::from_bytes(b"\xFFbad.mp4")), b"x");

        let result = expanded(&[root.path().to_owned()]);

        assert_eq!(result.files, texts(&[good]));
    }

    #[test]
    fn reaching_max_files_stops_with_what_was_found_and_says_so() {
        let root = folder();
        let videos: Vec<String> = (1..=5)
            .map(|n| text(&touch(root.path(), &format!("{n}.mp4"))))
            .collect();

        let result = expand_with(&[root.path().to_owned()], &limits(16, 3, 1000)).unwrap();

        assert_eq!(result.files.len(), 3, "{:?}", result.files);
        for file in &result.files {
            assert!(videos.contains(file), "{file:?} was not in the folder");
        }
        assert!(result.truncated);
    }

    #[test]
    fn max_files_also_counts_given_files() {
        let root = folder();
        let given: Vec<PathBuf> = (1..=4)
            .map(|n| touch(root.path(), &format!("{n}.mp4")))
            .collect();

        let result = expand_with(&given, &limits(16, 3, 1000)).unwrap();

        assert_eq!(
            result,
            Expanded {
                files: texts(&given[..3]),
                truncated: true
            }
        );
    }

    #[test]
    fn reaching_max_entries_stops_with_what_was_found_and_says_so() {
        let root = folder();
        let videos: Vec<String> = ["a.mp4", "b.mp4"]
            .iter()
            .map(|name| text(&touch(root.path(), name)))
            .collect();
        for n in 1..=8 {
            touch(root.path(), &format!("note {n}.txt"));
        }

        let result = expand_with(&[root.path().to_owned()], &limits(16, 100, 3)).unwrap();

        assert!(result.truncated, "{result:?}");
        for file in &result.files {
            assert!(
                videos.contains(file),
                "{file:?} is not a video of the folder"
            );
        }
    }

    #[test]
    fn a_folder_and_a_file_inside_it_list_the_file_once_at_its_first_place() {
        let root = folder();
        let a = touch(root.path(), "a.mp4");
        let b = touch(root.path(), "b.mp4");
        let c = touch(root.path(), "c.mp4");
        let r = root.path().to_owned();

        let folder_first = expanded(&[r.clone(), b.clone()]);
        let file_first = expanded(&[b.clone(), r]);

        assert_eq!(
            folder_first,
            Expanded {
                files: texts(&[a.clone(), b.clone(), c.clone()]),
                truncated: false
            }
        );
        assert_eq!(
            file_first,
            Expanded {
                files: texts(&[b, a, c]),
                truncated: false
            }
        );
    }

    #[test]
    fn exactly_max_files_in_a_folder_is_not_truncated_and_one_more_is() {
        let root = folder();
        let three: Vec<PathBuf> = (1..=3)
            .map(|n| touch(root.path(), &format!("{n}.mp4")))
            .collect();

        let exactly = expand_with(&[root.path().to_owned()], &limits(16, 3, 1000)).unwrap();
        touch(root.path(), "4.mp4");
        let one_more = expand_with(&[root.path().to_owned()], &limits(16, 3, 1000)).unwrap();

        assert_eq!(
            exactly,
            Expanded {
                files: texts(&three),
                truncated: false
            }
        );
        assert_eq!(one_more.files.len(), 3, "{:?}", one_more.files);
        assert!(one_more.truncated);
    }

    #[test]
    fn exactly_max_files_given_is_not_truncated_and_one_more_is() {
        let root = folder();
        let four: Vec<PathBuf> = (1..=4)
            .map(|n| touch(root.path(), &format!("{n}.mp4")))
            .collect();

        let exactly = expand_with(&four[..3], &limits(16, 3, 1000)).unwrap();
        let one_more = expand_with(&four, &limits(16, 3, 1000)).unwrap();

        assert_eq!(
            exactly,
            Expanded {
                files: texts(&four[..3]),
                truncated: false
            }
        );
        assert_eq!(
            one_more,
            Expanded {
                files: texts(&four[..3]),
                truncated: true
            }
        );
    }

    #[test]
    fn a_file_given_before_its_folder_does_not_count_twice_against_max_files() {
        let root = folder();
        let a = touch(root.path(), "a.mp4");
        let b = touch(root.path(), "b.mp4");

        // Two distinct files and room for two.
        let result =
            expand_with(&[a.clone(), root.path().to_owned()], &limits(16, 2, 1000)).unwrap();

        assert_eq!(
            result,
            Expanded {
                files: texts(&[a, b]),
                truncated: false
            }
        );
    }

    #[test]
    fn a_given_folder_whose_name_starts_with_a_dot_is_searched() {
        let root = folder();
        let hidden_folder = root.path().join(".shows");
        let pilot = touch(&hidden_folder, "pilot.mkv");
        let nested = touch(&hidden_folder, "season 1/episode 1.mp4");
        touch(&hidden_folder, ".partial.mp4");

        let result = expanded(&[hidden_folder]);

        assert_eq!(result.files, texts(&[pilot, nested]));
    }

    #[test]
    fn a_given_hidden_file_is_kept() {
        let root = folder();
        let hidden = touch(root.path(), ".film.mp4");

        let result = expanded(std::slice::from_ref(&hidden));

        assert_eq!(
            result,
            Expanded {
                files: texts(&[hidden]),
                truncated: false
            }
        );
    }
}
