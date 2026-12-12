//! Makes the small copy of a cover with the real `ffmpeg` on PATH. The covers are written by
//! the tests themselves.
//!
//! Scenarios and the attributes they check:
//! 1. A large JPEG and a large PNG get a JPEG copy that fits into 128 × 128 and keeps the shape,
//!    in a folder that is created, with no `.part` file left and a mark that names the cover
//!    (#128): returned path, JPEG start, `ffprobe`'s width and height, entries of the folder,
//!    text of the mark.
//! 2. A picture that breaks off after its start is a failed job and leaves no copy: error
//!    variant, entries of the folder.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use vc_ffmpeg::cover::small_cover;
use vc_ffmpeg::error::FfmpegError;
use vc_ffmpeg::job::CancelToken;

/// What the tests' covers are, for `small_cover`.
const STAMP: &str = r#"0 0 "/films/cover""#;

/// Runs a program and returns what it printed.
fn printed(program: &str, args: &[&str], path: &Path) -> String {
    let output = Command::new(program)
        .args(args)
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|error| panic!("{program} could not be started: {error}"));
    assert!(
        output.status.success(),
        "{program}:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// Writes a picture of 1200 × 1800, in the format its name says.
fn write_cover(path: &Path) {
    let source = "testsrc2=size=1200x1800";
    #[rustfmt::skip] // one option and its value per line
    let args = ["-v", "error", "-nostdin", "-f", "lavfi", "-i", source, "-frames:v", "1"];
    printed("ffmpeg", &args, path);
}

#[test]
fn a_large_cover_gets_a_small_copy_in_the_same_shape() {
    for name in ["cover.jpg", "cover.png"] {
        let around = tempfile::tempdir().unwrap();
        let cover = around.path().join(name);
        write_cover(&cover);
        let dir = around.path().join("thumbs").join("0123456789abcdef");

        let copy = small_cover(
            Path::new("ffmpeg"),
            &cover,
            STAMP,
            &dir,
            &CancelToken::default(),
        )
        .unwrap_or_else(|error| panic!("{name}: {error}: {:?}", error.detail()))
        .unwrap_or_else(|| panic!("{name}: no copy"));

        assert_eq!(copy, dir.join("cover.jpg"), "{name}");
        assert!(fs::read(&copy).unwrap().starts_with(b"\xFF\xD8"), "{name}");
        #[rustfmt::skip] // one option and its value per line
        let size = ["-v", "error", "-show_entries", "stream=width,height", "-of", "csv=p=0"];
        assert_eq!(printed("ffprobe", &size, &copy), "85,128", "{name}");
        // The copy and the mark that names its cover (#128).
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2, "{name}");
        let mark = fs::read_to_string(dir.join("cover.jpg.source")).unwrap();
        assert_eq!(mark, STAMP, "{name}");
    }
}

#[test]
fn a_broken_picture_is_a_failed_job_and_leaves_no_copy() {
    let around = tempfile::tempdir().unwrap();
    let cover = around.path().join("cover.png");
    fs::write(&cover, b"\x89PNG\r\n\x1A\nand no more than that").unwrap();
    let dir = around.path().join("thumbs").join("0123456789abcdef");

    let copy = small_cover(
        Path::new("ffmpeg"),
        &cover,
        STAMP,
        &dir,
        &CancelToken::default(),
    );

    assert!(
        matches!(copy, Err(FfmpegError::JobFailed { .. })),
        "{copy:?}"
    );
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
}
