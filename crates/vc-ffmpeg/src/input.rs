//! How FFmpeg and ffprobe are given a file. File names and what is in the files come from outside
//! the app, so neither may make them do anything but read that one file.

use std::path::Path;

use crate::error::FfmpegError;

/// `path` as FFmpeg is given it, to read or to write.
///
/// It must be absolute and valid UTF-8, or this is [`FfmpegError::InvalidPath`].
// INVARIANT: a file is always named as `file:<absolute path>`. FFmpeg reads a bare argument as an
// option when it starts with `-` and as a protocol when it has a scheme (`concat:`, `http://`).
pub(crate) fn file_argument(path: &Path) -> Result<String, FfmpegError> {
    path.to_str()
        .filter(|_| path.is_absolute())
        .map(|text| format!("file:{text}"))
        .ok_or_else(|| FfmpegError::InvalidPath {
            path: path.to_owned(),
        })
}

/// The arguments that make FFmpeg or ffprobe read `path`. What else applies to the input goes
/// before them.
// INVARIANT: every file from outside is read with these. A playlist named like a video lists other
// addresses to open; the whitelist keeps FFmpeg from any that is not a file, whatever its own
// defaults are. It does not keep FFmpeg from other files.
pub(crate) fn input_arguments(path: &Path) -> Result<[String; 4], FfmpegError> {
    Ok([
        "-protocol_whitelist".to_owned(),
        "file".to_owned(),
        "-i".to_owned(),
        file_argument(path)?,
    ])
}
