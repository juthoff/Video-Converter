//! Files in the app's cache folder.
//!
//! Other programs of the same user can write there too. One that plants a link would have the
//! app write where the link leads, which on macOS may be a place the other program has no right
//! to. So nothing here follows a link. (Not covered: a folder that is swapped for a link between
//! the check and the write.)

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;

use crate::error::FfmpegError;

/// Whether `path` is a folder itself, not a link to one.
pub(crate) fn is_folder(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|found| found.is_dir())
}

/// Whether `path` is a file itself, not a link to one.
pub(crate) fn is_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|found| found.is_file())
}

/// Creates `folder`, with what it lies in, unless it is there. The last `own` folders of the
/// path are the app's own: a link in the place of one is an error.
pub(crate) fn create_folder(folder: &Path, own: usize) -> io::Result<()> {
    let mut folders: Vec<&Path> = folder.ancestors().take(own).collect();
    folders.reverse();
    if let Some(around) = folders.first().and_then(|first| first.parent()) {
        fs::create_dir_all(around)?;
    }
    for folder in folders {
        match fs::create_dir(folder) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
            _ if is_folder(folder) => {}
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::NotADirectory,
                    format!("{} is not a folder", folder.display()),
                ))
            }
        }
    }
    Ok(())
}

/// Removes the file or link `path`, if it is there.
pub(crate) fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Creates the file `path`. A file or link that is there is replaced, not followed.
pub(crate) fn new_file(path: &Path) -> io::Result<File> {
    remove(path)?;
    OpenOptions::new().write(true).create_new(true).open(path)
}

/// Writes the file `path`, through one that ends in `.part` so that it is always whole. A file
/// or link that has either name is replaced, not followed.
pub(crate) fn store(path: &Path, contents: &[u8]) -> Result<(), FfmpegError> {
    let part = path.with_added_extension("part");
    let written = new_file(&part)
        .and_then(|mut file| file.write_all(contents))
        .and_then(|()| fs::rename(&part, path));
    written.map_err(|source| {
        let _ = fs::remove_file(&part);
        FfmpegError::Io {
            context: format!("Could not store {}", path.display()),
            source,
        }
    })
}

/// The most that is read of a text file in the cache: far more than the app ever writes to one.
const MAX_TEXT_BYTES: u64 = 64 * 1024;

/// The text in the file `path`; nothing for a link, or for what is no text.
pub(crate) fn read_text(path: &Path) -> Option<String> {
    read_text_within(path, MAX_TEXT_BYTES)
}

/// [`read_text`] for a file that may be longer: at most `max` bytes of it.
pub(crate) fn read_text_within(path: &Path, max: u64) -> Option<String> {
    if !is_file(path) {
        return None;
    }
    let mut text = String::new();
    let file = File::open(path).ok()?;
    file.take(max).read_to_string(&mut text).ok()?;
    Some(text)
}
