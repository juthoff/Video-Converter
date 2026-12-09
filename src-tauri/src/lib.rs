//! The Tauri shell of Video Converter.
//!
//! This crate only wires commands and events to the UI. Domain logic lives in `vc-core`,
//! everything FFmpeg-related in `vc-ffmpeg`.

use std::sync::Mutex;

use serde::Serialize;
use tauri::Manager;
use tracing_appender::non_blocking::WorkerGuard;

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
        .invoke_handler(tauri::generate_handler![app_info])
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
    use super::*;

    #[test]
    fn app_info_reports_the_crate_version() {
        let info = app_info();
        assert_eq!(info.name, "Video Converter");
        assert_eq!(info.version, env!("CARGO_PKG_VERSION"));
    }
}
