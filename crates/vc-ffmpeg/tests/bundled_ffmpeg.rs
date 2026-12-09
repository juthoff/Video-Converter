//! Checks the FFmpeg that release builds bundle, the way the app will find it.
//!
//! The bundled copy is a download, so this only checks something where it was fetched:
//! `node scripts/fetch-ffmpeg.mjs` puts it into `src-tauri/binaries/`. CI does that on every
//! platform. Without the files the test passes and says that it checked nothing.
//!
//! Scenario and the attributes it checks:
//! 1. With the two programs in the app's folder, nothing on PATH and no settings, `locate`
//!    takes the bundled copy and accepts it: `source`, both `path`s lie in the folder, both
//!    versions are the pinned one.

use std::env::consts::EXE_SUFFIX;
use std::fs;
use std::path::Path;

use vc_ffmpeg::locate::{locate, SearchEnv, Source};
use vc_ffmpeg::run::SystemRunner;

/// The FFmpeg version `scripts/ffmpeg-builds.json` pins. Change both together.
const PINNED_VERSION: &str = "9.1";

/// The target triple `scripts/fetch-ffmpeg.mjs` names this machine's files by.
fn triple() -> Option<&'static str> {
    Some(if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "aarch64-apple-darwin"
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        "x86_64-apple-darwin"
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        "x86_64-pc-windows-msvc"
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "x86_64-unknown-linux-gnu"
    } else {
        return None;
    })
}

#[test]
fn the_bundled_ffmpeg_is_found_and_passes_every_check_without_a_path() {
    let fetched = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the crate lies two folders below the repository root")
        .join("src-tauri")
        .join("binaries");
    let Some(triple) = triple() else {
        eprintln!("no FFmpeg is bundled for this platform: nothing checked");
        return;
    };
    let sidecar = |tool: &str| fetched.join(format!("{tool}-{triple}{EXE_SUFFIX}"));
    let (ffmpeg, ffprobe) = (sidecar("ffmpeg"), sidecar("ffprobe"));
    if !ffmpeg.is_file() || !ffprobe.is_file() {
        eprintln!(
            "{} is not there: the bundled FFmpeg is not checked. Fetch it with \
             `node scripts/fetch-ffmpeg.mjs`.",
            ffmpeg.display()
        );
        return;
    }
    // A bundle holds the programs under their plain names, next to the app.
    let app_dir = tempfile::tempdir().unwrap();
    for (tool, sidecar) in [("ffmpeg", &ffmpeg), ("ffprobe", &ffprobe)] {
        fs::copy(sidecar, app_dir.path().join(format!("{tool}{EXE_SUFFIX}"))).unwrap();
    }
    let search = SearchEnv {
        bundled_dir: Some(app_dir.path().to_owned()),
        settings_dir: None,
        path_dirs: Vec::new(),
    };

    let toolchain = locate(&search, &SystemRunner::default())
        .unwrap_or_else(|error| panic!("{error} ({:?})", error.detail()));

    assert_eq!(toolchain.source, Source::Bundled);
    for tool in [&toolchain.ffmpeg, &toolchain.ffprobe] {
        assert_eq!(tool.path.parent(), Some(app_dir.path()), "{tool:?}");
        // The Windows and Linux builds report their git tag, `n9.1-7-g…`; the macOS ones `9.1`.
        let version = tool.version.trim_start_matches('n');
        assert!(version.starts_with(PINNED_VERSION), "{tool:?}");
    }
}
