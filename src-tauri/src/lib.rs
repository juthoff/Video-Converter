//! The Tauri shell of Video Converter.
//!
//! This crate only wires commands and events to the UI. Domain logic lives in `vc-core`,
//! everything FFmpeg-related in `vc-ffmpeg`.

use std::path::Path;
use std::sync::Mutex;

use serde::Serialize;
use tauri::Manager;
use tracing_appender::non_blocking::WorkerGuard;
use vc_ffmpeg::error::FfmpegError;
use vc_ffmpeg::locate::{locate, SearchEnv, Tool, Toolchain};
use vc_ffmpeg::run::SystemRunner;

use crate::error::CommandError;

pub mod error;
pub mod logging;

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

/// Looks for ffmpeg and ffprobe and checks them, starting the programs to do so.
fn find_ffmpeg() -> Result<Toolchain, FfmpegError> {
    let env = SearchEnv {
        // Release builds carry ffmpeg and ffprobe next to the app's executable.
        bundled_dir: std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_owned)),
        // There is no settings store yet (#3), so the settings step of the search never applies.
        settings_dir: None,
        path_dirs: SearchEnv::path_dirs_from(
            std::env::var_os("PATH").as_deref(),
            cfg!(target_os = "macos"),
        ),
    };
    let found = locate(&env, &SystemRunner::default());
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
async fn ffmpeg_status() -> Result<FfmpegStatus, CommandError> {
    let found = tauri::async_runtime::spawn_blocking(find_ffmpeg)
        .await
        .map_err(|error| {
            CommandError::internal("The FFmpeg check stopped unexpectedly.")
                .with_detail(error.to_string())
        })?;
    Ok(found?.into())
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
            start_logging(app);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![app_info, ffmpeg_status])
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

    use super::*;
    use serde_json::json;
    use std::path::PathBuf;
    use vc_ffmpeg::locate::{Source, Tool, Toolchain};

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
}
