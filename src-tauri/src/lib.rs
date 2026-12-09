//! The Tauri shell of Video Converter.
//!
//! This crate only wires commands and events to the UI. Domain logic lives in `vc-core`,
//! everything FFmpeg-related in `vc-ffmpeg`.

use serde::Serialize;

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

/// Starts the app and blocks until its last window closes.
///
/// # Panics
///
/// Panics when the Tauri runtime cannot start, for example without a display.
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![app_info])
        .run(tauri::generate_context!())
        .expect("failed to start Video Converter");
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
