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
use vc_core::settings::Settings;
use vc_ffmpeg::error::FfmpegError;
use vc_ffmpeg::locate::{locate, SearchEnv, Tool, Toolchain};
use vc_ffmpeg::run::SystemRunner;

use crate::error::CommandError;
use crate::settings_store::SettingsStore;

pub mod error;
pub mod logging;
pub mod settings_store;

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

/// Reports which FFmpeg the app uses, or why it cannot use one.
///
/// The check starts the programs, so it runs on a blocking thread and not on the one that
/// serves commands.
#[tauri::command]
async fn ffmpeg_status(
    store: tauri::State<'_, SettingsStore>,
) -> Result<FfmpegStatus, CommandError> {
    let settings = store.get();
    let found = tauri::async_runtime::spawn_blocking(move || find_ffmpeg(&settings))
        .await
        .map_err(|error| {
            CommandError::internal("The FFmpeg check stopped unexpectedly.")
                .with_detail(error.to_string())
        })?;
    Ok(found?.into())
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
            update_settings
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

    use super::*;
    use serde_json::json;
    use vc_ffmpeg::locate::Source;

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
}
