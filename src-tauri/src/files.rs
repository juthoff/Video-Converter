//! Small helpers for files the app writes itself: written whole or not at all, and the identity
//! of a source (size and modification time).

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Writes `text` to `target`: first to `<target>.part`, which replaces `target` only when it is
/// completely on the disk. A crash leaves the old file or the new one, never half of one.
pub fn write_whole(target: &Path, text: &str) -> io::Result<()> {
    let part = part_of(target);
    // A save that was interrupted may have left one behind.
    let _ = fs::remove_file(&part);
    let written = write_new(&part, text).and_then(|()| fs::rename(&part, target));
    if written.is_err() {
        // Nothing is left to remove after a successful rename.
        let _ = fs::remove_file(&part);
    }
    written
}

/// `<target>.part`, next to it.
pub fn part_of(target: &Path) -> PathBuf {
    let mut name = target.as_os_str().to_owned();
    name.push(".part");
    PathBuf::from(name)
}

/// Writes `text` to a file that must not exist yet, and waits until it is on the disk.
fn write_new(file: &Path, text: &str) -> io::Result<()> {
    // `create_new` refuses a link that appeared at this name, where a plain write would
    // overwrite whatever the link points to.
    let mut new = File::options().write(true).create_new(true).open(file)?;
    new.write_all(text.as_bytes())?;
    // Without this, a power cut after the rename can leave an empty file.
    new.sync_all()
}

/// The size of the file at `path` and its modification time in milliseconds since the Unix
/// epoch; 0 on a system without modification times.
pub fn stamp(path: &Path) -> io::Result<(u64, u64)> {
    let file = fs::metadata(path)?;
    let modified_ms = file
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        });
    Ok((file.len(), modified_ms))
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check:
    //! 1. `write_whole` writes the text to a new file and leaves no `.part`: file text, the
    //!    folder's entries.
    //! 2. `write_whole` replaces an existing file: file text, the folder's entries.
    //! 3. A stale `.part` from an interrupted save is removed first, and the save succeeds: return
    //!    value, file text, the folder's entries.
    //! 4. (Unix) A link planted at the `.part` name is not written through: the link's target keeps
    //!    its text, the target file gets the new text.
    //! 5. `part_of` appends `.part` to the whole name, extension included: the returned path.
    //! 6. `stamp` gives a fresh file's length and a non-zero modification time: both values.
    //! 7. `stamp` of a missing path fails: `Err` with `ErrorKind::NotFound`.

    use std::fs;
    use std::io;
    use std::path::{Path, PathBuf};

    use super::*;

    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn write_whole_writes_the_text_and_leaves_no_part() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("a.vcproj");

        write_whole(&target, "{ \"Ünïcødé\": 1 }").unwrap();

        assert_eq!(fs::read_to_string(&target).unwrap(), "{ \"Ünïcødé\": 1 }");
        assert_eq!(entries(dir.path()), ["a.vcproj"]);
    }

    #[test]
    fn write_whole_replaces_an_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("a.vcproj");
        fs::write(&target, "an older and much longer version of the file").unwrap();

        write_whole(&target, "new").unwrap();

        assert_eq!(fs::read_to_string(&target).unwrap(), "new");
        assert_eq!(entries(dir.path()), ["a.vcproj"]);
    }

    #[test]
    fn a_stale_part_is_removed_before_writing() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("a.vcproj");
        fs::write(part_of(&target), "half of an interrupted save").unwrap();

        write_whole(&target, "whole").unwrap();

        assert_eq!(fs::read_to_string(&target).unwrap(), "whole");
        assert_eq!(entries(dir.path()), ["a.vcproj"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_planted_at_the_part_name_is_not_written_through() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("a.vcproj");
        let elsewhere = dir.path().join("elsewhere.txt");
        fs::write(&elsewhere, "not to be touched").unwrap();
        std::os::unix::fs::symlink(&elsewhere, part_of(&target)).unwrap();

        // The link is a stale `.part` like any other: removed, not followed.
        write_whole(&target, "new").unwrap();

        assert_eq!(fs::read_to_string(&target).unwrap(), "new");
        assert_eq!(fs::read_to_string(&elsewhere).unwrap(), "not to be touched");
        assert!(
            fs::symlink_metadata(&elsewhere).unwrap().is_file(),
            "the target was replaced"
        );
    }

    #[test]
    fn part_of_appends_part_to_the_whole_name() {
        assert_eq!(
            part_of(Path::new("/projects/a.vcproj")),
            PathBuf::from("/projects/a.vcproj.part")
        );
        assert_eq!(
            part_of(Path::new("/projects/no extension")),
            PathBuf::from("/projects/no extension.part")
        );
    }

    #[test]
    fn stamp_gives_the_length_and_a_modification_time() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("holiday.mkv");
        fs::write(&file, b"not really a video").unwrap();

        let (size, modified_ms) = stamp(&file).unwrap();

        assert_eq!(size, 18);
        assert!(modified_ms > 0);
    }

    #[test]
    fn stamp_of_a_missing_path_fails() {
        let dir = tempfile::tempdir().unwrap();

        let error = stamp(&dir.path().join("gone.mkv")).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }
}
