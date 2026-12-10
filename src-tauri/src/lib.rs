//! The Tauri shell of Video Converter.
//!
//! This crate only wires commands and events to the UI. Domain logic lives in `vc-core`,
//! everything FFmpeg-related in `vc-ffmpeg`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;
use tauri::Manager;
use tracing_appender::non_blocking::WorkerGuard;
use vc_core::media::MediaInfo;
use vc_core::settings::Settings;
use vc_ffmpeg::error::FfmpegError;
use vc_ffmpeg::locate::{locate, SearchEnv, Tool, Toolchain};
use vc_ffmpeg::probe::{probe, PROBE_TIMEOUT};
use vc_ffmpeg::run::{Runner, SystemRunner};

use crate::error::CommandError;
use crate::import::Expanded;
use crate::settings_store::SettingsStore;
use crate::toolchain::ToolchainCache;

pub mod error;
pub mod import;
pub mod logging;
pub mod settings_store;
pub mod toolchain;

/// What the UI shows about the running app.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub name: &'static str,
    pub version: &'static str,
}

/// Returns the app's name and version.
#[tauri::command]
fn app_info() -> AppInfo {
    AppInfo {
        name: "Video Converter",
        version: env!("CARGO_PKG_VERSION"),
    }
}

/// One of the two FFmpeg programs, as the UI shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub path: String,
    pub version: String,
}

/// The FFmpeg the app uses. Mirrored as `FfmpegStatus` in `ui/src/backend.ts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FfmpegStatus {
    /// `bundled`, `settings` or `path`.
    pub source: &'static str,
    pub ffmpeg: ToolInfo,
    pub ffprobe: ToolInfo,
}

impl From<Tool> for ToolInfo {
    fn from(tool: Tool) -> Self {
        Self {
            path: tool.path.display().to_string(),
            version: tool.version,
        }
    }
}

impl From<Toolchain> for FfmpegStatus {
    fn from(toolchain: Toolchain) -> Self {
        Self {
            source: toolchain.source.as_str(),
            ffmpeg: toolchain.ffmpeg.into(),
            ffprobe: toolchain.ffprobe.into(),
        }
    }
}

/// Where to look for FFmpeg: next to the app (`bundled_dir`), in the folder from the settings,
/// and on `path`.
fn ffmpeg_search(
    bundled_dir: Option<PathBuf>,
    settings: &Settings,
    path: Option<&OsStr>,
    macos: bool,
) -> SearchEnv {
    SearchEnv {
        bundled_dir,
        settings_dir: settings.ffmpeg_dir.as_ref().map(PathBuf::from),
        path_dirs: SearchEnv::path_dirs_from(path, macos),
    }
}

/// Looks for ffmpeg and ffprobe and checks them, starting the programs to do so.
fn find_ffmpeg(settings: &Settings) -> Result<Toolchain, FfmpegError> {
    // Release builds carry ffmpeg and ffprobe next to the app's executable.
    let bundled_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_owned));
    let search = ffmpeg_search(
        bundled_dir,
        settings,
        std::env::var_os("PATH").as_deref(),
        cfg!(target_os = "macos"),
    );
    let found = locate(&search, &SystemRunner::default());
    match &found {
        Ok(toolchain) => tracing::info!(
            source = toolchain.source.as_str(),
            ffmpeg = %toolchain.ffmpeg.path.display(),
            ffmpeg_version = toolchain.ffmpeg.version,
            ffprobe = %toolchain.ffprobe.path.display(),
            ffprobe_version = toolchain.ffprobe.version,
            "FFmpeg found"
        ),
        Err(error) => tracing::warn!(
            kind = error.kind().as_str(),
            detail = error.detail(),
            "FFmpeg is not usable: {error}"
        ),
    }
    found
}

/// Runs `work` on a blocking thread and not on the one that serves commands. `what` names the
/// work for the message shown if it panics.
async fn blocking<T: Send + 'static>(
    what: &'static str,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, CommandError> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|error| {
            CommandError::internal(format!("{what} stopped unexpectedly."))
                .with_detail(error.to_string())
        })
}

/// Reports which FFmpeg the app uses, or why it cannot use one.
///
/// This is the fresh check: it always searches again, and what it finds is what the app then
/// uses. The check starts the programs, so it runs on a blocking thread.
#[tauri::command]
async fn ffmpeg_status(app: tauri::AppHandle) -> Result<FfmpegStatus, CommandError> {
    let found = blocking("The FFmpeg check", move || {
        let cache = app.state::<ToolchainCache>();
        // INVARIANT: forget, then search through the cache, so that the settings are read
        // under its lock as in `probe_file`. A check that ran past a settings change would
        // otherwise put the FFmpeg of the old folder back. A file probed between the two
        // steps may do the search instead; it read the same settings.
        cache.clear();
        cache.get_or_locate(|| find_ffmpeg(&app.state::<SettingsStore>().get()))
    })
    .await?;
    Ok(found?.into())
}

/// Turns the files and folders the user dropped or picked into the list of files to read.
/// A large folder takes a while to search, so this runs on a blocking thread.
#[tauri::command]
async fn expand_paths(paths: Vec<String>) -> Result<Expanded, CommandError> {
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    blocking("The search for files", move || import::expand_paths(&paths)).await?
}

/// Probes `path` with the cached toolchain, locating FFmpeg first if needed.
fn probe_with(
    cache: &ToolchainCache,
    locate: impl FnOnce() -> Result<Toolchain, FfmpegError>,
    runner: &dyn Runner,
    path: &Path,
) -> Result<MediaInfo, CommandError> {
    let toolchain = cache.get_or_locate(locate)?;
    Ok(probe(&toolchain.ffprobe.path, runner, path)?)
}

/// Reads what the file at `path` holds: its container, streams, tags and chapters.
///
/// One call runs ffprobe once, on a blocking thread. The UI limits how many it has in flight.
#[tauri::command]
async fn probe_file(app: tauri::AppHandle, path: String) -> Result<MediaInfo, CommandError> {
    blocking("Reading the file", move || {
        let runner = SystemRunner {
            timeout: PROBE_TIMEOUT,
        };
        probe_with(
            &app.state::<ToolchainCache>(),
            // INVARIANT: the settings are read while the cache is locked, and
            // `update_settings` forgets the toolchain only after it stored new ones. Read
            // earlier, a probe could put the FFmpeg of the old folder back into the cache.
            || find_ffmpeg(&app.state::<SettingsStore>().get()),
            &runner,
            Path::new(&path),
        )
        .inspect_err(|error| {
            // Not the path: it usually holds the account name, and logs get attached to bug
            // reports. The detail is ffprobe's complaint, which names the file too.
            tracing::warn!(kind = error.kind.as_str(), "A file could not be read");
        })
    })
    .await?
}

/// Returns the user's settings.
///
/// `(async)` here and on `update_settings`: a plain command runs on the main thread, where
/// waiting for a save to finish would freeze the window.
#[tauri::command(async)]
fn get_settings(store: tauri::State<'_, SettingsStore>) -> Settings {
    store.get()
}

/// Checks and saves new settings, and returns them as they were stored.
#[tauri::command(async)]
fn update_settings(
    store: tauri::State<'_, SettingsStore>,
    cache: tauri::State<'_, ToolchainCache>,
    settings: Settings,
) -> Result<Settings, CommandError> {
    let stored = store.update(settings).inspect_err(|error| {
        tracing::warn!(
            kind = error.kind.as_str(),
            detail = error.detail,
            "{}",
            error.message
        );
    })?;
    // The FFmpeg folder may be what changed; the next use searches again either way.
    // INVARIANT: only after the new settings are stored, never before; see `probe_file`.
    cache.clear();
    // Folder paths usually hold the account name, and logs get attached to bug reports.
    tracing::info!(
        ffmpeg_dir_set = stored.ffmpeg_dir.is_some(),
        output_dir_set = stored.output_dir.is_some(),
        preferred_video_encoder = stored.preferred_video_encoder,
        cache_limit_mb = stored.cache_limit_mb,
        "Settings changed"
    );
    Ok(stored)
}

/// Loads the settings from the OS config directory. The app starts whatever state they are in.
fn load_settings(app: &tauri::App) {
    // INVARIANT: the folder is named after `identifier` in tauri.conf.json. Changing that leaves
    // every user's settings behind in the old folder.
    let dir = app
        .path()
        .app_config_dir()
        .inspect_err(|error| {
            tracing::warn!("No config folder ({error}); settings last until the app closes");
        })
        .ok();
    let (store, warnings) = SettingsStore::open(dir);
    for warning in warnings {
        tracing::warn!("{warning}");
    }
    app.manage(store);
}

/// Keeps the log's background writer alive. Dropping the guard flushes the last lines.
///
/// Tauri ends the process without dropping managed state, so `run` takes the guard out and
/// drops it when the app exits.
struct LogGuard(Mutex<Option<WorkerGuard>>);

/// Starts writing the app log to the OS log directory.
///
/// A log that cannot be opened must not stop the app, so a failure is only printed.
fn start_logging(app: &tauri::App) {
    let started = app
        .path()
        .app_log_dir()
        .map_err(std::io::Error::other)
        .and_then(|dir| logging::init(&dir).map(|guard| (dir, guard)));
    match started {
        Ok((dir, guard)) => {
            app.manage(LogGuard(Mutex::new(Some(guard))));
            tracing::info!(
                version = env!("CARGO_PKG_VERSION"),
                log_dir = %dir.display(),
                "Video Converter started"
            );
        }
        Err(error) => eprintln!("Video Converter runs without a log file: {error}"),
    }
}

/// Starts the app and blocks until its last window closes.
///
/// # Panics
///
/// Panics when the Tauri runtime cannot start, for example without a display.
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(ToolchainCache::default())
        .setup(|app| {
            // Logging first, so that what the settings have to report is recorded.
            start_logging(app);
            load_settings(app);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            app_info,
            ffmpeg_status,
            get_settings,
            update_settings,
            expand_paths,
            probe_file
        ])
        .build(tauri::generate_context!())
        .expect("failed to start Video Converter")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                tracing::info!("Video Converter exits");
                if let Some(log) = app.try_state::<LogGuard>() {
                    // A poisoned lock still holds the guard; flushing matters more than the panic.
                    drop(log.0.lock().unwrap_or_else(|e| e.into_inner()).take());
                }
            }
        });
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check:
    //! 1. `app_info` reports the crate version: `name`, `version`.
    //! 2. A located toolchain reaches the UI as source name, paths and version tokens: JSON value
    //!    of `FfmpegStatus::from(Toolchain)`.
    //! 3. The FFmpeg folder from the settings becomes the settings step of the search, the
    //!    bundled folder and `PATH` pass through: every field of `ffmpeg_search(..)`.
    //! 4. Without an FFmpeg folder in the settings the settings step is skipped: `settings_dir`,
    //!    `bundled_dir`, `path_dirs`.
    //!
    //! `probe_with` (no real FFmpeg; `FakeRunner` answers with a committed ffprobe sample)
    //! 5. A file is read with the ffprobe of the located toolchain: programs run, the returned
    //!    `MediaInfo`, number of `locate` runs.
    //! 6. A second file is read without locating FFmpeg again: number of `locate` runs, programs
    //!    run.
    //! 7. A failed search for FFmpeg comes back as its error kind and message, and nothing is
    //!    run: `kind`, `message`, programs run.
    //! 8. A file ffprobe cannot read comes back as `media_unreadable` with ffprobe's complaint as
    //!    detail: `kind`, `detail`.

    use super::*;
    use crate::toolchain::ToolchainCache;
    use serde_json::json;
    use std::fs;
    use std::io;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tempfile::TempDir;
    use vc_core::error::ErrorKind;
    use vc_ffmpeg::locate::Source;
    use vc_ffmpeg::probe::parse_probe;
    use vc_ffmpeg::run::{Output, Runner};

    const MP4_H264_AAC: &str = include_str!("../../tests/fixtures/ffprobe/mp4-h264-aac.json");

    #[test]
    fn app_info_reports_the_crate_version() {
        let info = app_info();
        assert_eq!(info.name, "Video Converter");
        assert_eq!(info.version, env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn a_toolchain_reaches_the_ui_as_source_paths_and_versions() {
        let toolchain = Toolchain {
            source: Source::Path,
            ffmpeg: Tool {
                path: PathBuf::from("/usr/bin/ffmpeg"),
                version: "9.1".to_string(),
            },
            ffprobe: Tool {
                path: PathBuf::from("/usr/bin/ffprobe"),
                version: "9.1".to_string(),
            },
        };

        let status = FfmpegStatus::from(toolchain);

        assert_eq!(
            serde_json::to_value(&status).unwrap(),
            json!({
                "source": "path",
                "ffmpeg": { "path": "/usr/bin/ffmpeg", "version": "9.1" },
                "ffprobe": { "path": "/usr/bin/ffprobe", "version": "9.1" },
            })
        );
    }

    #[test]
    fn the_ffmpeg_folder_from_the_settings_becomes_the_settings_step_of_the_search() {
        let base = std::env::temp_dir();
        let ffmpeg_dir = base.join("ffmpeg-bin");
        let bundled = base.join("app");
        let path = std::env::join_paths([base.join("bin-a"), base.join("bin-b")]).unwrap();
        let settings = Settings {
            ffmpeg_dir: Some(ffmpeg_dir.to_string_lossy().into_owned()),
            ..Settings::default()
        };
        for macos in [false, true] {
            let search = ffmpeg_search(
                Some(bundled.clone()),
                &settings,
                Some(path.as_os_str()),
                macos,
            );

            assert_eq!(
                search,
                SearchEnv {
                    bundled_dir: Some(bundled.clone()),
                    settings_dir: Some(ffmpeg_dir.clone()),
                    path_dirs: SearchEnv::path_dirs_from(Some(path.as_os_str()), macos),
                },
                "macos {macos}"
            );
        }
    }

    #[test]
    fn without_an_ffmpeg_folder_in_the_settings_the_settings_step_is_skipped() {
        let search = ffmpeg_search(None, &Settings::default(), None, true);

        assert_eq!(
            search,
            SearchEnv {
                bundled_dir: None,
                settings_dir: None,
                path_dirs: SearchEnv::path_dirs_from(None, true),
            }
        );
    }

    /// Answers every run the same way and records which programs were run.
    struct FakeRunner {
        /// `Ok(stdout)` exits 0 printing it; `Err(stderr)` exits 1 printing that.
        reply: Result<&'static str, &'static str>,
        programs: Mutex<Vec<PathBuf>>,
    }

    impl FakeRunner {
        fn new(reply: Result<&'static str, &'static str>) -> Self {
            Self {
                reply,
                programs: Mutex::new(Vec::new()),
            }
        }

        fn programs_run(&self) -> Vec<PathBuf> {
            self.programs.lock().unwrap().clone()
        }
    }

    impl Runner for FakeRunner {
        fn run(&self, program: &Path, _args: &[&str]) -> io::Result<Output> {
            self.programs.lock().unwrap().push(program.to_owned());
            Ok(match self.reply {
                Ok(stdout) => Output {
                    success: true,
                    stdout: stdout.to_owned(),
                    stderr: String::new(),
                },
                Err(stderr) => Output {
                    success: false,
                    stdout: String::new(),
                    stderr: stderr.to_owned(),
                },
            })
        }
    }

    /// The toolchain `locate` finds: an ffprobe that is not the one on `PATH`, so that running
    /// it proves the located one was used.
    fn located() -> Toolchain {
        let dir = std::env::temp_dir().join("located-ffmpeg");
        Toolchain {
            source: Source::Settings,
            ffmpeg: Tool {
                path: dir.join("ffmpeg"),
                version: "9.1".to_string(),
            },
            ffprobe: Tool {
                path: dir.join("ffprobe"),
                version: "9.1".to_string(),
            },
        }
    }

    /// A folder holding a file `name` that is not really a video; ffprobe is faked.
    fn source_file(name: &str) -> (TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        fs::write(&path, b"not really a video").unwrap();
        (dir, path)
    }

    fn counting(runs: &AtomicUsize) -> impl FnOnce() -> Result<Toolchain, FfmpegError> + '_ {
        move || {
            runs.fetch_add(1, Ordering::SeqCst);
            Ok(located())
        }
    }

    #[test]
    fn a_file_is_read_with_the_ffprobe_of_the_located_toolchain() {
        let (_dir, path) = source_file("film.mp4");
        let cache = ToolchainCache::default();
        let runner = FakeRunner::new(Ok(MP4_H264_AAC));
        let runs = AtomicUsize::new(0);

        let info = probe_with(&cache, counting(&runs), &runner, &path)
            .unwrap_or_else(|error| panic!("{error:?}"));

        assert_eq!(runner.programs_run(), [located().ffprobe.path]);
        assert_eq!(info, parse_probe(&path, MP4_H264_AAC).unwrap());
        assert_eq!(runs.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_second_file_is_read_without_locating_ffmpeg_again() {
        let (_dir, first) = source_file("first.mp4");
        let (_other, second) = source_file("second.mp4");
        let cache = ToolchainCache::default();
        let runner = FakeRunner::new(Ok(MP4_H264_AAC));
        let runs = AtomicUsize::new(0);
        probe_with(&cache, counting(&runs), &runner, &first).unwrap();

        probe_with(&cache, counting(&runs), &runner, &second).unwrap();

        assert_eq!(runs.load(Ordering::SeqCst), 1, "located again");
        assert_eq!(
            runner.programs_run(),
            [located().ffprobe.path, located().ffprobe.path]
        );
    }

    #[test]
    fn a_failed_search_for_ffmpeg_comes_back_as_its_kind_and_nothing_is_run() {
        let (_dir, path) = source_file("film.mp4");
        let cache = ToolchainCache::default();
        let runner = FakeRunner::new(Ok(MP4_H264_AAC));
        let searched = FfmpegError::NotFound {
            settings_dir: None,
            searched: vec![PathBuf::from("/usr/bin")],
        };
        let message = searched.to_string();

        let error = probe_with(&cache, || Err(searched), &runner, &path).expect_err("no FFmpeg");

        assert_eq!(error.kind, ErrorKind::FfmpegNotFound);
        assert_eq!(error.message, message);
        assert_eq!(runner.programs_run(), Vec::<PathBuf>::new(), "programs run");
    }

    #[test]
    fn a_file_ffprobe_cannot_read_is_media_unreadable_with_its_complaint_as_detail() {
        let (_dir, path) = source_file("film.mp4");
        let cache = ToolchainCache::default();
        let runner = FakeRunner::new(Err("moov atom not found\n"));

        let error = probe_with(&cache, || Ok(located()), &runner, &path).expect_err("unreadable");

        assert_eq!(error.kind, ErrorKind::MediaUnreadable);
        assert_eq!(error.detail.as_deref(), Some("moov atom not found"));
    }
}
