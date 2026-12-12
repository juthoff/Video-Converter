//! Makes the small copy of a cover picture that the rows of the Library show. A cover is often
//! a picture of several megabytes, shown 64 pixels wide.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::cache;
use crate::error::FfmpegError;
use crate::input::input_arguments;
use crate::job::CancelToken;
use crate::thumbnail::{make_picture, prepare, Frame};

/// The copy fits into a square of this many pixels: twice what a row shows, for screens with
/// twice the pixels.
const SMALL_COVER_SIZE: u32 = 128;

/// The file name of the copy in its cache folder.
const SMALL_COVER_NAME: &str = "cover.jpg";

/// How FFmpeg is to read a picture that starts with `start`, or nothing if it is none of those
/// a cover may be.
fn picture_format(start: &[u8]) -> Option<&'static str> {
    if start.starts_with(b"\xFF\xD8\xFF") {
        Some("jpeg_pipe")
    } else if start.starts_with(b"\x89PNG\r\n\x1A\n") {
        Some("png_pipe")
    } else if start.starts_with(b"RIFF") && start.get(8..12) == Some(b"WEBP") {
        Some("webp_pipe")
    } else {
        None
    }
}

/// The arguments that print `cover`, a picture in `format`, as a small JPEG.
fn small_cover_args(cover: &Path, format: &str) -> Result<Vec<String>, FfmpegError> {
    let [whitelist, protocol, input, cover] = input_arguments(cover)?;
    let args = [
        "-hide_banner",
        "-nostdin",
        "-v",
        "error",
        // Before `-i` this limits the decoder, as it does for the thumbnails.
        "-threads",
        "1",
        // A small file can stand for a picture that fills the memory.
        "-max_pixels",
        "40000000",
        // INVARIANT: FFmpeg is told what the file is and does not guess. Any file may be named
        // `cover.jpg`, and a playlist by that name would have FFmpeg open what it lists.
        "-f",
        format,
        &whitelist,
        &protocol,
        &input,
        &cover,
        "-frames:v",
        "1",
        "-vf",
        &format!(
            "scale={SMALL_COVER_SIZE}:{SMALL_COVER_SIZE}:force_original_aspect_ratio=decrease"
        ),
        "-q:v",
        "5",
        "-threads",
        "1",
        "-f",
        "mjpeg",
        // As for the thumbnails: FFmpeg gets no file to write.
        "pipe:1",
    ];
    Ok(args.map(str::to_owned).into())
}

/// The small copy of the picture `cover`: the one in the cache folder `dir` if it is there,
/// otherwise made now. `Ok(None)` means that the file is no picture, or that the work was
/// cancelled or took too long.
pub fn small_cover(
    ffmpeg: &Path,
    cover: &Path,
    stamp: &str,
    dir: &Path,
    cancel: &CancelToken,
) -> Result<Option<PathBuf>, FfmpegError> {
    let copy = dir.join(SMALL_COVER_NAME);
    // The cache key of `dir` can be made to collide, so the copy notes which cover it is of,
    // as proxies and thumbnails do (#128).
    let mark = copy.with_added_extension("source");
    if cache::is_folder(dir)
        && cache::is_file(&copy)
        && cache::read_text(&mark).as_deref() == Some(stamp)
    {
        return Ok(Some(copy));
    }
    // It was a file when it was found. Opening a pipe that took its place would never end.
    if cover.exists() && !cover.is_file() {
        return Ok(None);
    }
    let mut start = Vec::new();
    File::open(cover)
        .and_then(|file| file.take(12).read_to_end(&mut start))
        .map_err(|source| FfmpegError::Io {
            context: format!("Could not read {}", cover.display()),
            source,
        })?;
    let Some(format) = picture_format(&start) else {
        return Ok(None);
    };
    prepare(dir)?;
    // The old mark goes first: it says nothing about the new copy.
    cache::remove(&mark).map_err(|source| FfmpegError::Io {
        context: format!("Could not write {}", mark.display()),
        source,
    })?;
    let args = small_cover_args(cover, format)?;
    let made = make_picture(ffmpeg, &args, dir, SMALL_COVER_NAME, cancel)?;
    if !matches!(made, Frame::Written) {
        return Ok(None);
    }
    // Last, so that it also says the copy is whole.
    cache::store(&mark, stamp.as_bytes())?;
    Ok(Some(copy))
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (`tests/cover.rs` runs the real FFmpeg):
    //! 1. JPEG, PNG and WebP are known by how they start, and nothing else is: returned format.
    //! 2. The picture is read as what it is, from files only, and printed as a small JPEG: the
    //!    whole argument list.
    //! 3. A cover that is no picture has no copy, and neither FFmpeg nor the cache is touched:
    //!    `Ok(None)` (FFmpeg does not exist), the folder does not exist.
    //! 4. A copy that is there is returned without starting FFmpeg, as long as it notes the
    //!    cover it was made from (#128): returned path.
    //!    4a. A copy that notes another cover, or none, is made again: not returned (FFmpeg
    //!    does not exist, so making it fails).
    //! 5. A cover that is gone is an I/O error: error variant.
    //! 6. A pipe in the place of the cover is no picture, and is not waited for (Unix only):
    //!    `Ok(None)` within 10 seconds.

    use super::*;
    use std::fs;

    #[test]
    fn pictures_are_known_by_how_they_start() {
        for (start, format) in [
            (&b"\xFF\xD8\xFF\xE0\0\x10JFIF\0\x01"[..], Some("jpeg_pipe")),
            (b"\x89PNG\r\n\x1A\n\0\0\0\r", Some("png_pipe")),
            (b"RIFF\x24\0\0\0WEBP", Some("webp_pipe")),
            (b"RIFF\x24\0\0\0WAVE", None),
            (b"RIFF", None),
            (b"#EXTM3U\n#EXT", None),
            (b"GIF89a\x01\0\x01\0\x80\0", None),
            (b"\xFF\xD8", None),
            (b"", None),
        ] {
            assert_eq!(picture_format(start), format, "{start:?}");
        }
    }

    #[test]
    fn the_picture_is_read_as_what_it_is_and_printed_as_a_small_jpeg() {
        let cover = std::env::temp_dir().join("cover.png");

        let args = small_cover_args(&cover, "png_pipe").unwrap();

        let input = format!("file:{}", cover.to_str().unwrap());
        #[rustfmt::skip] // one option and its value per line
        let expected = [
            "-hide_banner",
            "-nostdin",
            "-v", "error",
            "-threads", "1",
            "-max_pixels", "40000000",
            "-f", "png_pipe",
            "-protocol_whitelist", "file",
            "-i", &input,
            "-frames:v", "1",
            "-vf", "scale=128:128:force_original_aspect_ratio=decrease",
            "-q:v", "5",
            "-threads", "1",
            "-f", "mjpeg",
            "pipe:1",
        ];
        assert_eq!(args, expected);
    }

    /// What the tests' cover is, for `small_cover`.
    const STAMP: &str = r#"3 1700000000000 "/films/cover.jpg""#;

    /// `small_cover` of a file with `contents`, without an FFmpeg; `prepare` gets its cache
    /// folder before.
    fn copy_of(
        contents: &[u8],
        prepare: impl Fn(&Path),
    ) -> (
        Result<Option<PathBuf>, FfmpegError>,
        PathBuf,
        tempfile::TempDir,
    ) {
        let around = tempfile::tempdir().unwrap();
        let cover = around.path().join("cover.jpg");
        let dir = around.path().join("thumbs").join("0123456789abcdef");
        fs::write(&cover, contents).unwrap();
        prepare(&dir);
        let no_ffmpeg = around.path().join("no-such-ffmpeg");
        let copy = small_cover(&no_ffmpeg, &cover, STAMP, &dir, &CancelToken::default());
        (copy, dir, around)
    }

    #[test]
    fn a_cover_that_is_no_picture_has_no_copy() {
        for contents in [&b"#EXTM3U\nhttp://example.com/"[..], b""] {
            let (copy, dir, _around) = copy_of(contents, |_| {});

            assert!(matches!(copy, Ok(None)), "{copy:?}");
            assert!(!dir.exists());
        }
    }

    #[test]
    fn a_copy_that_is_there_is_returned_without_ffmpeg() {
        let (copy, dir, _around) = copy_of(b"\xFF\xD8\xFF", |dir| {
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join("cover.jpg"), b"small").unwrap();
            fs::write(dir.join("cover.jpg.source"), STAMP).unwrap();
        });

        assert_eq!(copy.unwrap(), Some(dir.join("cover.jpg")));
    }

    #[test]
    fn a_copy_of_another_cover_is_not_returned() {
        let other = r#"3 1700000000000 "/other/cover.jpg""#;
        for mark in [Some(other), None] {
            let (copy, dir, _around) = copy_of(b"\xFF\xD8\xFF", |dir| {
                fs::create_dir_all(dir).unwrap();
                fs::write(dir.join("cover.jpg"), b"small").unwrap();
                if let Some(mark) = mark {
                    fs::write(dir.join("cover.jpg.source"), mark).unwrap();
                }
            });

            assert!(
                !matches!(copy, Ok(Some(ref path)) if *path == dir.join("cover.jpg")),
                "{mark:?}: {copy:?}"
            );
        }
    }

    #[test]
    fn a_cover_that_is_gone_is_an_io_error() {
        let around = tempfile::tempdir().unwrap();
        let at = around.path();

        let copy = small_cover(
            &at.join("no-such-ffmpeg"),
            &at.join("cover.jpg"),
            STAMP,
            &at.join("thumbs").join("0123456789abcdef"),
            &CancelToken::default(),
        );

        assert!(matches!(copy, Err(FfmpegError::Io { .. })), "{copy:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_in_the_place_of_the_cover_is_no_picture() {
        let around = tempfile::tempdir().unwrap();
        let cover = around.path().join("cover.jpg");
        let made = std::process::Command::new("mkfifo").arg(&cover).status();
        assert!(made.unwrap().success(), "premise: a pipe");
        let dir = around.path().join("thumbs").join("0123456789abcdef");
        let (sender, receiver) = std::sync::mpsc::channel();

        std::thread::spawn(move || {
            let no_ffmpeg = cover.with_file_name("no-such-ffmpeg");
            let _ = sender.send(small_cover(
                &no_ffmpeg,
                &cover,
                STAMP,
                &dir,
                &CancelToken::default(),
            ));
        });

        let copy = receiver.recv_timeout(std::time::Duration::from_secs(10));
        assert!(matches!(copy, Ok(Ok(None))), "{copy:?}");
    }
}
