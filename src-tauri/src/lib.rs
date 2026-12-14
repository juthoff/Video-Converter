//! The Tauri shell of Video Converter.
//!
//! This crate only wires commands and events to the UI. Domain logic lives in `vc-core`,
//! everything FFmpeg-related in `vc-ffmpeg`.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::webview::NewWindowResponse;
use tauri::{DragDropEvent, Emitter, Manager, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_dialog::{DialogExt, FilePath, MessageDialogButtons, MessageDialogKind};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;
use tracing_appender::non_blocking::WorkerGuard;
use vc_core::error::ErrorKind;
use vc_core::export::{Capabilities, Choices, Encoder, ExportPlan};
use vc_core::media::{MediaInfo, VIDEO_EXTENSIONS};
use vc_core::queue::{default_target, ended_summary, Job, JobId, JobState};
use vc_core::settings::Settings;
use vc_ffmpeg::error::FfmpegError;
use vc_ffmpeg::export::Target;
use vc_ffmpeg::job::CancelToken;
use vc_ffmpeg::job_log::JobLog;
use vc_ffmpeg::locate::{locate, SearchEnv, Tool, Toolchain};
use vc_ffmpeg::probe::{probe, PROBE_TIMEOUT};
use vc_ffmpeg::proxy::Ffmpeg;
use vc_ffmpeg::run::{Questions, Runner, SystemRunner};
use vc_ffmpeg::thumbnail::Thumbnails;

use crate::chosen::{ChosenPaths, PageDrag};
use crate::encoders::Encoders;
use crate::error::CommandError;
use crate::exports::{Background, Exports, Piece, Work};
use crate::guard::is_app_url;
use crate::import::{Expanded, Searches, Stop};
use crate::media_scheme::Served;
use crate::picked::PickedTargets;
use crate::preview::{PreviewKind, PreviewSource, ProxyFailed, ProxyProgress, ProxyReady};
use crate::projects::{Opened, ProjectState, Projects};
use crate::proxy_queue::ProxyQueue;
use crate::settings_store::SettingsStore;
use crate::thumbnails::{ThumbnailsFailed, ThumbnailsReady};
use crate::toolchain::ToolchainCache;
use vc_core::project::{Edit, Project, SourceRef};
use vc_core::project_file::{self, SourceState};

pub mod chosen;
pub mod cover;
pub mod encoders;
pub mod error;
pub mod exports;
pub mod files;
pub mod guard;
pub mod import;
pub mod keyframes;
pub mod logging;
pub mod media_scheme;
pub mod picked;
pub mod preview;
pub mod projects;
pub mod proxy_queue;
pub mod settings_store;
pub mod thumbnails;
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

/// Runs FFmpeg for a short question, which ends with the app.
fn question_runner(app: &tauri::AppHandle) -> SystemRunner {
    SystemRunner {
        questions: app.state::<Questions>().inner().clone(),
        ..SystemRunner::default()
    }
}

/// [`question_runner`] with the time that reading a file may take.
fn probe_runner(app: &tauri::AppHandle) -> SystemRunner {
    SystemRunner {
        timeout: PROBE_TIMEOUT,
        ..question_runner(app)
    }
}

/// Looks for ffmpeg and ffprobe where the current settings say, and checks them, starting the
/// programs to do so. For the [`ToolchainCache`], which calls it while it is locked.
// INVARIANT: the settings are read in here and not handed in, so that they are read under the
// lock of the cache. `update_settings` forgets the toolchain only after it stored new settings;
// read before the lock, the FFmpeg of the old folder could get back into the cache.
fn find_current_ffmpeg(app: &tauri::AppHandle) -> Result<Toolchain, FfmpegError> {
    let settings = app.state::<SettingsStore>().get();
    // Release builds carry ffmpeg and ffprobe next to the app's executable.
    let bundled_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_owned));
    let search = ffmpeg_search(
        bundled_dir,
        &settings,
        std::env::var_os("PATH").as_deref(),
        cfg!(target_os = "macos"),
    );
    let found = locate(&search, &question_runner(app));
    log_search(&found);
    found
}

/// Logs what a search for FFmpeg gave: without the folders, for the reason given at
/// [`warn_kind`]. `source` tells which kind of folder it was.
fn log_search(found: &Result<Toolchain, FfmpegError>) {
    match found {
        Ok(toolchain) => tracing::info!(
            source = toolchain.source.as_str(),
            ffmpeg_version = toolchain.ffmpeg.version,
            ffprobe_version = toolchain.ffprobe.version,
            "FFmpeg found"
        ),
        Err(error) => tracing::warn!(kind = error.kind().as_str(), "FFmpeg is not usable"),
    }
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
        check_with(&app.state::<ToolchainCache>(), || find_current_ffmpeg(&app))
    })
    .await?;
    Ok(found?.into())
}

/// Searches for FFmpeg afresh with `locate` and remembers what it finds in `cache`.
fn check_with(
    cache: &ToolchainCache,
    locate: impl FnOnce() -> Result<Toolchain, FfmpegError>,
) -> Result<Toolchain, FfmpegError> {
    // INVARIANT: forget, then search through the cache, so that the settings are read
    // under its lock as in `probe_file`. A check that ran past a settings change would
    // otherwise put the FFmpeg of the old folder back. A file probed between the two
    // steps may do the search instead; it read the same settings.
    cache.clear();
    cache.get_or_locate(locate)
}

/// Lets the user choose files with the system dialog. Nothing is chosen when they cancel.
#[tauri::command]
async fn pick_files(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
) -> Result<Vec<String>, CommandError> {
    blocking("The file dialog", move || {
        let picked = app
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("Add files")
            .add_filter("Video", &VIDEO_EXTENSIONS)
            .add_filter("All files", &["*"])
            .blocking_pick_files();
        remember_picked(&app, picked)
    })
    .await
}

/// Lets the user choose folders with the system dialog. Nothing is chosen when they cancel.
#[tauri::command]
async fn pick_folders(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
) -> Result<Vec<String>, CommandError> {
    blocking("The folder dialog", move || {
        let picked = app
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("Add folder")
            .blocking_pick_folders();
        remember_picked(&app, picked)
    })
    .await
}

/// Lets the commands use what the user picked, and returns it as the text the UI gets.
fn remember_picked(app: &tauri::AppHandle, picked: Option<Vec<FilePath>>) -> Vec<String> {
    let paths: Vec<PathBuf> = picked
        .unwrap_or_default()
        .into_iter()
        .filter_map(|path| path.into_path().ok())
        .collect();
    app.state::<ChosenPaths>().add(paths.iter().cloned());
    // A name that is no text cannot be sent to the UI, nor handed to FFmpeg.
    let texts = paths.iter().filter_map(|path| path.to_str());
    texts.map(str::to_owned).collect()
}

/// Turns the files and folders the user dropped or picked into the list of files to read.
/// A large folder takes a while to search, so this runs on a blocking thread. `search` is the
/// UI's id for it, with which [`stop_search`] stops it. It ends within
/// [`import::TIME_LIMIT`] and a little.
#[tauri::command]
async fn expand_paths(
    chosen: tauri::State<'_, ChosenPaths>,
    searches: tauri::State<'_, Searches>,
    paths: Vec<String>,
    search: u64,
) -> Result<Expanded, CommandError> {
    paths.iter().try_for_each(|path| chosen.check(path))?;
    let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
    import::require_absolute(&paths)?;
    // Too many walks hang already (a share that went away): one more would hang as well.
    let Some(slot) = searches.walk_slot() else {
        return Ok(import::nothing_found(
            &import::LIMITS,
            import::LeftOut::TimedOut,
        ));
    };
    let (cancel, _running) = searches.start(search);
    let stop = Stop {
        cancel: cancel.clone(),
        deadline: Some(Instant::now() + import::TIME_LIMIT),
    };
    blocking("The search for files", move || {
        let walk = move || {
            // Held for as long as the walk's thread lives, which may be past the answer.
            let _slot = slot;
            import::search(&paths, &import::LIMITS, &stop)
        };
        import::wait_for(
            walk,
            &cancel,
            import::TIME_LIMIT,
            import::GRACE,
            &import::LIMITS,
        )
    })
    .await
}

/// Stops the search the UI gave the id `search`. It returns what it found by then.
#[tauri::command]
fn stop_search(searches: tauri::State<'_, Searches>, search: u64) {
    searches.stop(search);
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
    app.state::<ChosenPaths>().check(&path)?;
    blocking("Reading the file", move || {
        probe_with(
            &app.state::<ToolchainCache>(),
            || find_current_ffmpeg(&app),
            &probe_runner(&app),
            Path::new(&path),
        )
        .inspect_err(warn_kind("A file could not be read"))
    })
    .await?
}

/// Logs a failure as `what` with the kind of the error, and nothing else of it.
///
/// Not the path: it usually holds the account name, and logs get attached to bug reports. The
/// message and the detail name the file too, so they stay out as well.
fn warn_kind(what: &'static str) -> impl Fn(&CommandError) {
    move |error| tracing::warn!(kind = error.kind.as_str(), "{what}")
}

/// The piece of [`Background::Thumbnails`] work that makes the thumbnails of `path`. It answers
/// through events, since the work outlives the command that asked for it.
fn thumbnails_piece(app: tauri::AppHandle, path: String, duration: Option<f64>) -> Piece {
    Box::new(move |cancel| {
        let made = make_thumbnails(&app, Path::new(&path), duration, cancel);
        let sent = match made {
            // Cancelled: the UI no longer has the file and wants no answer.
            Ok(None) => Ok(()),
            Ok(Some(found)) => app.emit(
                thumbnails::READY_EVENT,
                ThumbnailsReady {
                    path,
                    poster: found.poster.to_string_lossy().into_owned(),
                    strip: found
                        .strip
                        .iter()
                        .map(|frame| frame.to_string_lossy().into_owned())
                        .collect(),
                },
            ),
            Err(error) => {
                warn_kind("Thumbnails could not be made")(&error);
                app.emit(thumbnails::FAILED_EVENT, ThumbnailsFailed { path, error })
            }
        };
        if let Err(error) = sent {
            tracing::warn!("The UI could not be told about thumbnails: {error}");
        }
    })
}

/// The piece of [`Background::Keyframes`] work that lists the keyframes of `path`. It answers
/// through events, like [`thumbnails_piece`].
fn keyframes_piece(app: tauri::AppHandle, path: String) -> Piece {
    Box::new(move |cancel| {
        let made = list_keyframes(&app, Path::new(&path), cancel);
        let sent = match made {
            // Cancelled: the editor no longer has the file and wants no answer.
            Ok(None) => Ok(()),
            Ok(Some(times)) => app.emit(
                keyframes::READY_EVENT,
                keyframes::KeyframesReady { path, times },
            ),
            Err(error) => {
                warn_kind("The keyframes could not be listed")(&error);
                app.emit(
                    keyframes::FAILED_EVENT,
                    keyframes::KeyframesFailed { path, error },
                )
            }
        };
        if let Err(error) = sent {
            tracing::warn!("The UI could not be told about keyframes: {error}");
        }
    })
}

/// The keyframes of the main video of `source`, probed anew so they rest on what is on disk now.
fn list_keyframes(
    app: &tauri::AppHandle,
    source: &Path,
    cancel: &CancelToken,
) -> Result<Option<Vec<f64>>, CommandError> {
    let toolchain = toolchain(app)?;
    let media = probe(&toolchain.ffprobe.path, &probe_runner(app), source)?;
    keyframes::make(
        &toolchain.ffprobe.path,
        source,
        &media,
        &cache_dir(app)?,
        cancel,
    )
}

/// The piece of [`Background::Thumbnails`] work that makes the small copy of `cover`. The path
/// of the copy goes to `reply`, or nothing when there is none.
fn small_cover_piece(
    app: tauri::AppHandle,
    cover: PathBuf,
    reply: tauri::async_runtime::Sender<Option<PathBuf>>,
) -> Piece {
    Box::new(move |cancel| {
        let made = make_small_cover(&app, &cover, cancel)
            .inspect_err(warn_kind("A small cover could not be made"));
        // Room for the one answer, so it fails only when nobody waits for it any more.
        let _ = reply.try_send(made.unwrap_or_default());
    })
}

/// Makes or finds the thumbnails of `source` in the app's cache directory.
fn make_thumbnails(
    app: &tauri::AppHandle,
    source: &Path,
    duration: Option<f64>,
    cancel: &CancelToken,
) -> Result<Option<Thumbnails>, CommandError> {
    let toolchain = toolchain(app)?;
    thumbnails::make(
        &cache_dir(app)?,
        &toolchain.ffmpeg.path,
        source,
        duration,
        cancel,
    )
}

/// Makes or finds the small copy of `cover` in the app's cache directory, beside the
/// thumbnails: in a folder of its own, named as those are.
fn make_small_cover(
    app: &tauri::AppHandle,
    cover: &Path,
    cancel: &CancelToken,
) -> Result<Option<PathBuf>, CommandError> {
    let toolchain = toolchain(app)?;
    let dir = thumbnails::thumbs_dir(&cache_dir(app)?, cover)?;
    Ok(vc_ffmpeg::cover::small_cover(
        &toolchain.ffmpeg.path,
        cover,
        &thumbnails::stamp_of(cover)?,
        &dir,
        cancel,
    )?)
}

/// The app's cache directory, where thumbnails and proxies live.
fn cache_dir(app: &tauri::AppHandle) -> Result<PathBuf, CommandError> {
    app.path().app_cache_dir().map_err(|error| {
        CommandError::new(ErrorKind::Io, "The app has no cache folder for previews.")
            .with_detail(error.to_string())
    })
}

/// The FFmpeg the app uses, located now if it was not before.
fn toolchain(app: &tauri::AppHandle) -> Result<Toolchain, CommandError> {
    Ok(app
        .state::<ToolchainCache>()
        .get_or_locate(|| find_current_ffmpeg(app))?)
}

/// The piece of [`Background::Proxies`] work that makes the proxy of `path`, which holds
/// `media`. Its lane is apart from the thumbnails', so that a proxy, which takes minutes for a
/// film, does not keep the Library's pictures waiting. Like those it answers through events.
fn proxy_piece(app: tauri::AppHandle, path: String, media: MediaInfo) -> Piece {
    Box::new(move |cancel| {
        let told = |sent: tauri::Result<()>| {
            if let Err(error) = sent {
                tracing::warn!("The UI could not be told about a preview: {error}");
            }
        };
        let mut on_progress = |fraction: f64| {
            told(app.emit(
                preview::PROGRESS_EVENT,
                ProxyProgress {
                    path: path.clone(),
                    fraction,
                },
            ));
        };
        match build_proxy(&app, Path::new(&path), &media, cancel, &mut on_progress) {
            // Cancelled: the UI no longer shows the file and wants no answer.
            Ok(None) => {}
            Ok(Some(file)) => told(app.emit(
                preview::READY_EVENT,
                ProxyReady {
                    path,
                    file: file.to_string_lossy().into_owned(),
                },
            )),
            Err(error) => {
                warn_kind("A preview could not be made")(&error);
                told(app.emit(preview::FAILED_EVENT, ProxyFailed { path, error }));
            }
        }
    })
}

/// Makes the proxy of `source` in the app's cache directory.
fn build_proxy(
    app: &tauri::AppHandle,
    source: &Path,
    media: &MediaInfo,
    cancel: &CancelToken,
    on_progress: &mut dyn FnMut(f64),
) -> Result<Option<PathBuf>, CommandError> {
    let out = preview::proxy_file(&cache_dir(app)?, source)?;
    let stamp = thumbnails::stamp_of(source)?;
    let toolchain = toolchain(app)?;
    Ok(vc_ffmpeg::proxy::build(
        (&toolchain).into(),
        source,
        media,
        &out,
        &stamp,
        cancel,
        on_progress,
    )?)
}

/// Says what the player shall play for the file at `path`: the file itself, its proxy from
/// the cache, or nothing yet while a proxy is made in the background. In the last case
/// `proxy://progress` events follow, and then `proxy://ready` or `proxy://failed`.
///
/// The file is read again here and not taken from the UI, so that the decision and the proxy
/// rest on what is on disk now.
#[tauri::command]
async fn open_preview(app: tauri::AppHandle, path: String) -> Result<PreviewSource, CommandError> {
    app.state::<ChosenPaths>().check(&path)?;
    blocking("Opening the preview", move || {
        let source = Path::new(&path);
        let media = probe(&toolchain(&app)?.ffprobe.path, &probe_runner(&app), source)?;
        let mut found = preview::source_for(&cache_dir(&app)?, source, &media)?;
        match (found.kind, &found.path) {
            // The webview may load files of the cache only (`media_scheme`). A file that is
            // played as it is is let in here, this one file, until the app ends.
            (PreviewKind::Direct, _) => app.state::<Served>().let_in(source.to_owned()),
            (PreviewKind::Proxy, None) => {
                let piece = proxy_piece(app.clone(), path.clone(), media);
                let ticket = app.state::<ProxyQueue>().request(&path, piece);
                found.ticket = Some(ticket);
            }
            (PreviewKind::Proxy, Some(_)) => {}
        }
        Ok(found)
    })
    .await?
    .inspect_err(warn_kind("A preview could not be opened"))
}

/// Looks for a cover picture beside the file at `path` (`cover.jpg` and the like) and returns
/// its path, or nothing when the folder has none. The picture is let into the `media` scheme,
/// that one file, so that the webview can show it.
#[tauri::command]
async fn find_cover(app: tauri::AppHandle, path: String) -> Result<Option<String>, CommandError> {
    app.state::<ChosenPaths>().check(&path)?;
    blocking("The search for a cover", move || {
        let Some(found) = cover::find_cover(Path::new(&path)) else {
            return Ok(None);
        };
        let text = found.to_string_lossy().into_owned();
        app.state::<Served>().let_in(found);
        Ok(Some(text))
    })
    .await?
}

/// Makes a small copy of the cover picture beside the file at `path`, for the Library's rows,
/// and returns its path: nothing when there is no cover, or it is no picture FFmpeg can read.
///
/// The answer comes when the lane of the thumbnails gets to it, which may take a while.
#[tauri::command]
async fn small_cover(app: tauri::AppHandle, path: String) -> Result<Option<String>, CommandError> {
    /// Tells the pieces of the lane apart: each has an answer of its own to give.
    static ASKED: AtomicU64 = AtomicU64::new(0);
    app.state::<ChosenPaths>().check(&path)?;
    let cover = blocking("The search for a cover", move || {
        cover::find_cover(Path::new(&path))
    });
    let Some(cover) = cover.await? else {
        return Ok(None);
    };
    let (reply, mut answer) = tauri::async_runtime::channel(1);
    // No path, so it is no file's thumbnails.
    let key = format!("cover {}", ASKED.fetch_add(1, Ordering::Relaxed));
    let piece = small_cover_piece(app.clone(), cover, reply);
    app.state::<Exports>()
        .submit(Background::Thumbnails, &key, piece);
    // Nothing comes when the lane refuses the piece, or drops it as the app exits.
    let copy = answer.recv().await.flatten();
    Ok(copy.map(|copy| copy.to_string_lossy().into_owned()))
}

/// Says that the opening of `path` that got `ticket` no longer wants the proxy. Unless the file
/// was opened again since, work on it stops and nothing is left in the cache.
#[tauri::command]
fn cancel_preview(proxies: tauri::State<'_, ProxyQueue>, path: String, ticket: u64) {
    proxies.cancel(&path, ticket);
}

/// Asks for the poster and the thumbnail strip of the file at `path`. `duration` is its
/// length in seconds, as the probe reported it.
///
/// Returns at once. The pictures are made in the background, one file at a time and at low
/// priority, and the answer comes as a `thumbnails://ready` or `thumbnails://failed` event.
/// Asking again for a file that is waiting or in work changes nothing. No event follows a
/// request that finds the queue full; its file keeps the placeholder.
// A plain command, unlike `get_settings`: queueing takes a short lock and never waits for the
// work, so the main thread is not held up. The same goes for `cancel_thumbnails`.
#[tauri::command]
fn request_thumbnails(
    app: tauri::AppHandle,
    chosen: tauri::State<'_, ChosenPaths>,
    exports: tauri::State<'_, Exports>,
    path: String,
    duration: Option<f64>,
) -> Result<(), CommandError> {
    chosen.check(&path)?;
    let piece = thumbnails_piece(app, path.clone(), duration);
    exports.submit(Background::Thumbnails, &path, piece);
    Ok(())
}

/// Says that the thumbnails of the file at `path` are no longer wanted. Work on them stops;
/// no event follows.
#[tauri::command]
fn cancel_thumbnails(exports: tauri::State<'_, Exports>, path: String) {
    exports.cancel_key(Background::Thumbnails, &path);
}

/// Asks for the keyframes of the file at `path`, the times a cut can start without encoding.
/// `keyframes://ready` or `keyframes://failed` follows, unless [`cancel_keyframes`] comes first.
// A plain command like `request_thumbnails`: queueing never waits for the work.
#[tauri::command]
fn request_keyframes(
    app: tauri::AppHandle,
    chosen: tauri::State<'_, ChosenPaths>,
    exports: tauri::State<'_, Exports>,
    path: String,
) -> Result<(), CommandError> {
    chosen.check(&path)?;
    let piece = keyframes_piece(app, path.clone());
    exports.submit(Background::Keyframes, &path, piece);
    Ok(())
}

/// Says that the keyframes of the file at `path` are no longer wanted. No event follows.
#[tauri::command]
fn cancel_keyframes(exports: tauri::State<'_, Exports>, path: String) {
    exports.cancel_key(Background::Keyframes, &path);
}

/// Returns the user's settings.
///
/// `(async)` here and on `update_settings`: a plain command runs on the main thread, where
/// waiting for a save to finish would freeze the window.
#[tauri::command(async)]
fn get_settings(store: tauri::State<'_, SettingsStore>) -> Settings {
    store.get()
}

/// Refuses `new` settings that name another folder for exports than `stored`: only
/// [`pick_output_folder`] sets one, or a taken-over webview could make the app write anywhere
/// (#59). Clearing it, which puts exports beside their files, is fine.
fn check_output_dir(stored: &Settings, new: &Settings) -> Result<(), CommandError> {
    if new.output_dir.is_none() || new.output_dir == stored.output_dir {
        return Ok(());
    }
    Err(CommandError::new(
        ErrorKind::InvalidArgument,
        "The folder for exports is chosen in its dialog, not sent with the settings.",
    ))
}

/// Checks and saves new settings, and returns them as they were stored. The folder for exports
/// is only kept or cleared here; see [`check_output_dir`].
#[tauri::command(async)]
fn update_settings(
    store: tauri::State<'_, SettingsStore>,
    cache: tauri::State<'_, ToolchainCache>,
    settings: Settings,
) -> Result<Settings, CommandError> {
    // INVARIANT: checked inside `change`, against the settings under its lock; checked before it,
    // a folder picked in between would be overwritten by the one sent (#143).
    let stored = store
        .change(|current| check_output_dir(current, &settings).map(|()| settings))
        .inspect_err(warn_kind("The settings could not be changed"))?;
    // The FFmpeg folder may be what changed; the next use searches again either way.
    // INVARIANT: only after the new settings are stored; see `find_current_ffmpeg`.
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
        .and_then(|dir| logging::init(&dir));
    match started {
        Ok(guard) => {
            app.manage(LogGuard(Mutex::new(Some(guard))));
            tracing::info!(
                version = env!("CARGO_PKG_VERSION"),
                "Video Converter started"
            );
        }
        Err(error) => eprintln!("Video Converter runs without a log file: {error}"),
    }
}

/// Tells the user through a system notification that no export waits or runs any more.
// On a thread of its own: it is called with the queue's lock held (see `exports::Notify`), and
// showing a notification talks to the system.
fn tell_emptied(app: &tauri::AppHandle, summary: String) {
    let app = app.clone();
    let shown = std::thread::Builder::new()
        .name("notification".to_owned())
        .spawn(move || {
            let shown = app
                .notification()
                .builder()
                .title("Exports finished")
                .body(summary)
                .show();
            if let Err(error) = shown {
                tracing::warn!("The notification could not be shown: {error}");
            }
        });
    if let Err(error) = shown {
        tracing::warn!("The notification could not be started: {error}");
    }
}

/// Starts the export queue, with the [`ProxyQueue`] on its lane of proxies. Its jobs run with the
/// FFmpeg the app uses at the time, and tell the UI through `export://changed` and
/// `export://progress`. Thumbnails and proxies run in its background lanes.
fn start_exports(app: &tauri::App) {
    let runner = app.handle().clone();
    let run: Box<exports::Run> = Box::new(move |job, work, cancel, on_line| {
        let toolchain = toolchain(&runner)?;
        let target = Target {
            path: PathBuf::from(&job.target),
            replace: job.replace,
        };
        // The check's ffprobe is one of the app's questions, so it ends when the app does.
        let questions = runner.state::<Questions>();
        let ffmpeg = Ffmpeg {
            questions: Some(questions.inner()),
            ..Ffmpeg::from(&toolchain)
        };
        let source = Path::new(&job.source);
        let done = (|| {
            // A project that keeps everything is exported like the file: no keyframes needed,
            // so a file without video exports too.
            let cut_from = work
                .project
                .as_ref()
                .filter(|project| !vc_core::cut::keeps_whole(project));
            let cut = match cut_from {
                Some(project) => {
                    let cache = cache_dir(&runner)?;
                    let ffprobe = &toolchain.ffprobe.path;
                    let Some(keyframes) =
                        keyframes::make(ffprobe, source, &work.media, &cache, cancel)?
                    else {
                        return Ok(None);
                    };
                    vc_core::cut::project_cut(project, &keyframes)?
                }
                None => None,
            };
            let exported = vc_ffmpeg::export::export(
                ffmpeg,
                source,
                &work.media,
                &work.plan,
                cut.as_ref(),
                &target,
                cancel,
                on_line,
            )?;
            Ok(exported.map(|exported| (exported, cut)))
        })();
        match &done {
            Ok(Some((exported, _))) if exported.instead_of.is_some() => {
                tracing::warn!("A hardware encoder failed; software did the export");
            }
            Ok(_) => {}
            Err(error) => {
                warn_kind("An export failed")(error);
                keep_job_log(&runner, job.id, error);
            }
        }
        done.map(|done| {
            done.map(|(exported, cut)| exports::Finished {
                note: [exported.note(), cut.and_then(|cut| cut.note())]
                    .into_iter()
                    .flatten()
                    .reduce(|first, second| format!("{first} {second}")),
                warnings: exported.warnings,
                path: exported.path,
            })
        })
    });
    let teller = app.handle().clone();
    // The jobs that waited or ran since the queue was last empty: the batch the notification
    // is about (see `tell_emptied`). Only touched here, with the queue's lock held.
    let batch = Mutex::new(HashSet::<JobId>::new());
    let notify: Box<exports::Notify> = Box::new(move |event| {
        let sent = match event {
            exports::Event::Changed(jobs) => {
                let mut batch = batch
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let unfinished: Vec<JobId> = jobs
                    .iter()
                    .filter(|job| matches!(job.state, JobState::Waiting | JobState::Running))
                    .map(|job| job.id)
                    .collect();
                batch.extend(&unfinished);
                if unfinished.is_empty() && !batch.is_empty() {
                    let ended: Vec<Job> = jobs
                        .iter()
                        .filter(|job| batch.contains(&job.id))
                        .cloned()
                        .collect();
                    batch.clear();
                    if let Some(summary) = ended_summary(&ended) {
                        tell_emptied(&teller, summary);
                    }
                }
                teller.emit(exports::CHANGED_EVENT, jobs)
            }
            exports::Event::Progress(progress) => teller.emit(exports::PROGRESS_EVENT, progress),
        };
        if let Err(error) = sent {
            tracing::warn!("The UI could not be told about an export: {error}");
        }
    });
    let exports = Exports::new(run, notify);
    app.manage(ProxyQueue::new(exports.clone()));
    app.manage(exports);
}

/// Tests which video encoders work, in the background, so that the first export need not wait.
fn start_encoder_test(app: &tauri::App) {
    let test: Box<encoders::Test> = Box::new(|ffmpeg, cancel| {
        let candidates = vc_ffmpeg::encoders::candidates(std::env::consts::OS);
        vc_ffmpeg::encoders::working(ffmpeg, candidates, cancel)
    });
    app.manage(Encoders::new(test));
    let handle = app.handle().clone();
    let started = std::thread::Builder::new()
        .name("encoder test".to_owned())
        .spawn(move || {
            // Without FFmpeg there is nothing to test; the UI says so elsewhere.
            if let Ok(toolchain) = toolchain(&handle) {
                handle.state::<Encoders>().working(&toolchain.ffmpeg.path);
            }
        });
    if started.is_err() {
        // The first export tests them then.
        tracing::warn!("The encoders could not be tested in the background");
    }
}

/// What a film can be encoded with here, with the encoder the settings name as the preferred one.
fn capabilities(app: &tauri::AppHandle, ffmpeg: &Path) -> Capabilities {
    Capabilities {
        preferred: app
            .state::<SettingsStore>()
            .get()
            .preferred_video_encoder
            .as_deref()
            .and_then(Encoder::from_name),
        ..Capabilities::of(&app.state::<Encoders>().working(ffmpeg))
    }
}

/// The video encoders that work here: the software ones, and the hardware ones that passed their
/// test.
#[tauri::command]
async fn available_encoders(app: tauri::AppHandle) -> Result<Vec<Encoder>, CommandError> {
    blocking("Listing the encoders", move || {
        let ffmpeg = toolchain(&app)?.ffmpeg.path;
        Ok(app.state::<Encoders>().working(&ffmpeg))
    })
    .await?
}

/// Keeps what FFmpeg said about the failed export `id` in a file of its own in the log folder.
fn keep_job_log(app: &tauri::AppHandle, id: JobId, error: &CommandError) {
    let Some(detail) = &error.detail else {
        return;
    };
    let detail = logging::without_home(detail, app.path().home_dir().ok().as_deref());
    let kept = app.path().app_log_dir().ok().and_then(|dir| {
        let mut log = JobLog::create(&dir, &format!("export-{id}")).ok()?;
        log.write_all(detail.as_bytes()).ok()
    });
    if kept.is_none() {
        tracing::warn!("What FFmpeg said about a failed export could not be kept");
    }
}

/// Where the export of `source` goes unless the user picks a name: beside it, or into the
/// folder from the settings, as `<name>.mp4`.
fn suggested_target(app: &tauri::AppHandle, source: &Path) -> PathBuf {
    let folder = app
        .state::<SettingsStore>()
        .get()
        .output_dir
        .map(PathBuf::from);
    default_target(source, folder.as_deref())
}

/// Reads the file at `source` and plans its export as `choices` say. Blocks.
fn read_and_plan(
    app: &tauri::AppHandle,
    source: &Path,
    choices: &Choices,
) -> Result<(MediaInfo, ExportPlan), CommandError> {
    let toolchain = toolchain(app)?;
    let media = probe(&toolchain.ffprobe.path, &probe_runner(app), source)?;
    let capabilities = capabilities(app, &toolchain.ffmpeg.path);
    let plan = vc_core::export::plan(source, &media, choices, capabilities)?;
    Ok((media, plan))
}

/// What the export of a file would do, for the Export view. Mirrored in `ui/src/backend.ts`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ExportPreview {
    plan: ExportPlan,
    /// Where it goes unless the user picks a name. A number is added when the name is taken.
    target: String,
}

/// Plans the export of the file at `path` as `choices` say, without adding it to the queue.
#[tauri::command]
async fn plan_export(
    app: tauri::AppHandle,
    path: String,
    choices: Choices,
) -> Result<ExportPreview, CommandError> {
    app.state::<ChosenPaths>().check(&path)?;
    blocking("Planning the export", move || {
        let source = Path::new(&path);
        let (_, plan) = read_and_plan(&app, source, &choices)?;
        Ok(ExportPreview {
            plan,
            target: suggested_target(&app, source).display().to_string(),
        })
    })
    .await?
}

/// Lets the user name the export of the file at `path` in the system's Save dialog, which asks
/// before it replaces a file. Nothing is named when they cancel.
#[tauri::command]
async fn pick_output(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    path: String,
) -> Result<Option<String>, CommandError> {
    app.state::<ChosenPaths>().check(&path)?;
    blocking("The Save dialog", move || {
        let source = Path::new(&path);
        let suggested = suggested_target(&app, source);
        let mut dialog = app
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("Save the export")
            .add_filter("MP4 video", &["mp4", "m4v"]);
        if let Some(folder) = suggested.parent() {
            dialog = dialog.set_directory(folder);
        }
        if let Some(name) = suggested.file_name() {
            dialog = dialog.set_file_name(name.to_string_lossy());
        }
        let Some(picked) = dialog
            .blocking_save_file()
            .and_then(|picked| picked.into_path().ok())
        else {
            return Ok(None);
        };
        // A name that is no text cannot be sent to the UI; the user picks another.
        let Some(name) = picked.to_str().map(str::to_owned) else {
            return Err(CommandError::new(
                ErrorKind::InvalidArgument,
                "This name cannot be used. Choose another one.",
            ));
        };
        app.state::<PickedTargets>().keep(picked, source)?;
        Ok(Some(name))
    })
    .await?
}

/// Adds the export of the file at `path` to the queue, as `choices` say, and returns its job.
///
/// The file is read and planned again here: the queue does not take a plan from the UI. The
/// export goes to `target`, which must come from [`pick_output`] and replaces a file there (the
/// dialog asked), or else beside the file, or into the folder from the settings, as
/// `<name>.mp4`.
#[tauri::command]
async fn add_export(
    app: tauri::AppHandle,
    path: String,
    choices: Choices,
    target: Option<String>,
) -> Result<Job, CommandError> {
    app.state::<ChosenPaths>().check(&path)?;
    let source = PathBuf::from(&path);
    // Taken now, under the lock: two adds cannot both use the one answer of the dialog.
    let picked = target
        .map(|target| app.state::<PickedTargets>().take(&source, &target))
        .transpose()?;
    blocking("Adding the export", move || {
        let added = (|| {
            let (media, plan) = read_and_plan(&app, &source, &choices)?;
            let (target, replace) = match &picked {
                Some(picked) => (picked.clone(), true),
                None => (suggested_target(&app, &source), false),
            };
            let work = Work {
                media,
                plan,
                project: None,
            };
            app.state::<Exports>()
                .enqueue(&source, &target, replace, work)
        })();
        // The user can still add the export with the name they picked.
        if let (Err(_), Some(picked)) = (&added, picked) {
            app.state::<PickedTargets>().give_back(&source, picked);
        }
        added
    })
    .await?
    .inspect_err(warn_kind("An export could not be added"))
}

/// Adds the export of the open project to the queue and returns its job: the parts it keeps,
/// with its choices, beside its source or into the folder from the settings, as `<name>.mp4`.
///
/// Nothing comes from the UI: the project is the one the backend holds, and its source is read
/// and planned again here. Where the cuts land is worked out when the job runs.
#[tauri::command]
async fn add_project_export(app: tauri::AppHandle) -> Result<Job, CommandError> {
    let Some(state) = app.state::<Projects>().current() else {
        return Err(CommandError::new(
            ErrorKind::InvalidArgument,
            "There is no project to export.",
        ));
    };
    // A copy: edits made after this do not change the export that is queued.
    let project = state.project;
    let source = project.source.path.clone();
    // A project's source is chosen once it is found where the project says (`open_project`).
    app.state::<ChosenPaths>()
        .check(&source.to_string_lossy())?;
    blocking("Adding the export", move || {
        let (media, plan) = read_and_plan(&app, &source, &project.choices)?;
        let target = suggested_target(&app, &source);
        let work = Work {
            media,
            plan,
            project: Some(project),
        };
        app.state::<Exports>()
            .enqueue(&source, &target, false, work)
    })
    .await?
    .inspect_err(warn_kind("A project export could not be added"))
}

/// Lets the user choose the folder that exports go to in the system's folder dialog, and stores
/// it in the settings, which it returns. `None` when they cancel. The webview cannot name that
/// folder itself (see [`check_output_dir`]).
#[tauri::command]
async fn pick_output_folder(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
) -> Result<Option<Settings>, CommandError> {
    blocking("The folder dialog", move || {
        let picked = app
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("Save exports in")
            .blocking_pick_folder()
            .and_then(|picked| picked.into_path().ok());
        let Some(folder) = picked else {
            return Ok(None);
        };
        let Some(folder) = folder.to_str() else {
            return Err(CommandError::new(
                ErrorKind::InvalidArgument,
                "The name of this folder cannot be stored. Choose another folder.",
            ));
        };
        let stored = app
            .state::<SettingsStore>()
            .change(|current| {
                Ok(Settings {
                    output_dir: Some(folder.to_owned()),
                    ..current.clone()
                })
            })
            .inspect_err(warn_kind("The folder for exports could not be stored"))?;
        Ok(Some(stored))
    })
    .await?
}

/// Shows the file of export `id`, which is done, in the system's file manager. The webview names
/// the job, never a path.
#[tauri::command]
async fn show_export(app: tauri::AppHandle, id: JobId) -> Result<(), CommandError> {
    let path = app
        .state::<Exports>()
        .list()
        .into_iter()
        .find(|job| job.id == id)
        .and_then(|job| match job.state {
            JobState::Done { path, .. } => Some(path),
            _ => None,
        })
        .ok_or_else(|| {
            CommandError::new(
                ErrorKind::InvalidArgument,
                "Only a finished export can be shown in its folder.",
            )
        })?;
    blocking("Showing the export", move || {
        app.opener()
            .reveal_item_in_dir(&path)
            .map_err(|error| CommandError {
                kind: ErrorKind::Io,
                message: "The folder of the export could not be shown.".to_owned(),
                detail: Some(error.to_string()),
            })
    })
    .await?
    .inspect_err(warn_kind("An export could not be shown"))
}

/// The export jobs, in their order.
#[tauri::command]
fn list_exports(exports: tauri::State<'_, Exports>) -> Vec<Job> {
    exports.list()
}

/// Stops export `id`; one that runs leaves nothing behind.
#[tauri::command]
fn cancel_export(exports: tauri::State<'_, Exports>, id: JobId) {
    exports.cancel(id);
}

/// Lets export `id`, which failed or was cancelled, wait again at the end of the queue.
#[tauri::command]
fn retry_export(exports: tauri::State<'_, Exports>, id: JobId) {
    exports.retry(id);
}

/// Moves export `id` to place `to` of the queue.
#[tauri::command]
fn move_export(exports: tauri::State<'_, Exports>, id: JobId, to: usize) {
    exports.move_to(id, to);
}

/// Takes export `id` off the list, unless it runs.
#[tauri::command]
fn remove_export(exports: tauri::State<'_, Exports>, id: JobId) {
    exports.remove(id);
}

/// Starts the project list in the OS config directory, beside the settings.
fn load_projects(app: &tauri::App) {
    app.manage(Projects::new(app.path().app_config_dir().ok()));
}

/// Asks whether the unsaved changes of the open project may be thrown away, and says whether
/// they may. Without unsaved changes it asks nothing. Blocks: call it on a blocking thread.
fn may_discard(app: &tauri::AppHandle, window: &tauri::WebviewWindow) -> bool {
    !app.state::<Projects>().is_dirty()
        || app
            .dialog()
            .message("The open project has changes that are not saved. They are lost if you go on.")
            .title("Discard the changes?")
            .parent(window)
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom(
                "Discard changes".to_owned(),
                "Cancel".to_owned(),
            ))
            .blocking_show()
}

/// Opens a project for the file at `path`, which keeps all of it. `None` when the user kept
/// the unsaved changes of the open project instead.
#[tauri::command]
async fn project_new(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    path: String,
) -> Result<Option<ProjectState>, CommandError> {
    app.state::<ChosenPaths>().check(&path)?;
    blocking("Starting the project", move || {
        let source = Path::new(&path);
        let media = probe_with(
            &app.state::<ToolchainCache>(),
            || find_current_ffmpeg(&app),
            &probe_runner(&app),
            source,
        )?;
        let Some(duration) = media.duration else {
            return Err(CommandError::new(
                ErrorKind::CannotConvert,
                "The length of this file is not known, so it cannot be edited.",
            ));
        };
        let (size, modified_ms) = files::stamp(source)?;
        let reference = SourceRef {
            path: source.to_owned(),
            size,
            modified_ms,
        };
        let project = Project::new(reference, duration, media.chapters)?;
        // Asked only once the new project exists: a file that cannot be edited fails above
        // without the user having agreed to lose the open project's changes.
        if !may_discard(&app, &window) {
            return Ok(None);
        }
        Ok(Some(app.state::<Projects>().start(project)))
    })
    .await?
}

/// The open project, `None` when there is none.
#[tauri::command]
fn project_current(projects: tauri::State<'_, Projects>) -> Option<ProjectState> {
    projects.current()
}

/// Applies an edit to the open project. Instant: only the edit list changes.
#[tauri::command]
fn project_edit(
    projects: tauri::State<'_, Projects>,
    edit: Edit,
) -> Result<ProjectState, CommandError> {
    projects.edit(&edit)
}

#[tauri::command]
fn project_undo(projects: tauri::State<'_, Projects>) -> Result<ProjectState, CommandError> {
    projects.undo()
}

#[tauri::command]
fn project_redo(projects: tauri::State<'_, Projects>) -> Result<ProjectState, CommandError> {
    projects.redo()
}

/// Saves the open project to its file, or asks for one when it has none. `None` when the user
/// cancelled.
#[tauri::command]
async fn project_save(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
) -> Result<Option<ProjectState>, CommandError> {
    let has_file = app
        .state::<Projects>()
        .current()
        .is_some_and(|state| state.file.is_some());
    if has_file {
        // Writing the file waits for the disk, so it is not done on the thread of the command.
        return blocking("Saving the project", move || {
            app.state::<Projects>().save().map(Some)
        })
        .await?;
    }
    project_save_as(app, window).await
}

/// Saves the open project to a file the user names in the Save dialog. `None` when they
/// cancelled.
#[tauri::command]
async fn project_save_as(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
) -> Result<Option<ProjectState>, CommandError> {
    let Some(state) = app.state::<Projects>().current() else {
        return Err(CommandError::new(
            ErrorKind::InvalidArgument,
            "No project is open.",
        ));
    };
    blocking("The Save dialog", move || {
        let source = &state.project.source.path;
        let suggested = state
            .file
            .map(PathBuf::from)
            .unwrap_or_else(|| source.with_extension(project_file::EXTENSION));
        let mut dialog = app
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("Save the project")
            .add_filter("Video Converter project", &[project_file::EXTENSION]);
        if let Some(folder) = suggested.parent() {
            dialog = dialog.set_directory(folder);
        }
        if let Some(name) = suggested.file_name() {
            dialog = dialog.set_file_name(name.to_string_lossy());
        }
        let Some(file) = dialog
            .blocking_save_file()
            .and_then(|picked| picked.into_path().ok())
        else {
            return Ok(None);
        };
        app.state::<Projects>().save_as(&file).map(Some)
    })
    .await?
}

/// Opens a project file the user picks. `None` when they cancelled, or kept the unsaved
/// changes of the open project.
#[tauri::command]
async fn project_open(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
) -> Result<Option<Opened>, CommandError> {
    blocking("The Open dialog", move || {
        if !may_discard(&app, &window) {
            return Ok(None);
        }
        let Some(file) = app
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("Open a project")
            .add_filter("Video Converter project", &[project_file::EXTENSION])
            .blocking_pick_file()
            .and_then(|picked| picked.into_path().ok())
        else {
            return Ok(None);
        };
        open_project(&app, &file).map(Some)
    })
    .await?
}

/// Opens the recent project at `index` of [`project_recent`]. `None` when the user kept the
/// unsaved changes of the open project.
#[tauri::command]
async fn project_open_recent(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
    index: usize,
) -> Result<Option<Opened>, CommandError> {
    // INVARIANT: the webview names an entry, never a path: the list is written by the app alone.
    let Some(file) = app.state::<Projects>().recent_at(index) else {
        return Err(CommandError::new(
            ErrorKind::InvalidArgument,
            "There is no such recent project.",
        ));
    };
    blocking("Opening the project", move || {
        if !may_discard(&app, &window) {
            return Ok(None);
        }
        open_project(&app, &file).map(Some)
    })
    .await?
}

/// Opens the project in `file`. Its source may be used by the commands only when it is the file
/// the project was made from; otherwise the user locates it first ([`project_locate_source`]).
fn open_project(app: &tauri::AppHandle, file: &Path) -> Result<Opened, CommandError> {
    let opened = app.state::<Projects>().open(file)?;
    let source = &opened.state.project.source.path;
    // The file names the source, so it gets the same refusals as a path from the webview.
    if opened.source == SourceState::Same && chosen::is_plain(source) {
        // The user picked the project, and so the file it was made from.
        app.state::<ChosenPaths>().add([source.clone()]);
    }
    Ok(opened)
}

/// The recent project files, the most recent first.
#[tauri::command]
fn project_recent(projects: tauri::State<'_, Projects>) -> Vec<String> {
    projects.recent()
}

/// Lets the user pick the source of the open project when it moved or changed. `None` when
/// they cancelled.
#[tauri::command]
async fn project_locate_source(
    app: tauri::AppHandle,
    window: tauri::WebviewWindow,
) -> Result<Option<ProjectState>, CommandError> {
    blocking("The file dialog", move || {
        let Some(source) = app
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("Locate the video of the project")
            .add_filter("Video", &VIDEO_EXTENSIONS)
            .add_filter("All files", &["*"])
            .blocking_pick_file()
            .and_then(|picked| picked.into_path().ok())
        else {
            return Ok(None);
        };
        let state = app.state::<Projects>().relocate(&source)?;
        app.state::<ChosenPaths>().add([source]);
        Ok(Some(state))
    })
    .await?
}

/// Set once the user said that the app may quit while exports run or a project is unsaved.
static MAY_QUIT: AtomicBool = AtomicBool::new(false);
/// Set while the question is open, so that it is asked once.
static ASKING: AtomicBool = AtomicBool::new(false);

/// Whether exports wait or run.
fn exports_busy(app: &tauri::AppHandle) -> bool {
    app.try_state::<Exports>()
        .is_some_and(|exports| exports.is_busy())
}

/// Whether the open project has changes that are not saved.
fn project_unsaved(app: &tauri::AppHandle) -> bool {
    app.try_state::<Projects>()
        .is_some_and(|projects| projects.is_dirty())
}

/// Whether the app has to ask before it quits: exports wait or run, or the project is unsaved.
fn must_ask(app: &tauri::AppHandle) -> bool {
    !MAY_QUIT.load(Ordering::SeqCst) && (exports_busy(app) || project_unsaved(app))
}

/// Asks whether to quit while exports run or the project is unsaved, and quits when the user
/// says so. Returns at once.
fn ask_to_quit(app: &tauri::AppHandle) {
    if ASKING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    let (message, stay) = match (exports_busy(&app), project_unsaved(&app)) {
        (true, true) => (
            "Exports are still running, and the project has changes that are not saved. If you \
             quit now, the exports stop, their unfinished files are removed, and the changes \
             are lost.",
            "Cancel",
        ),
        (false, true) => (
            "The project has changes that are not saved. If you quit now, they are lost.",
            "Cancel",
        ),
        _ => (
            "Exports are still running. If you quit now, they stop and their unfinished files \
             are removed.",
            "Keep exporting",
        ),
    };
    app.dialog()
        .message(message)
        .title("Quit Video Converter?")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Quit".to_owned(),
            stay.to_owned(),
        ))
        .show(move |quit| {
            ASKING.store(false, Ordering::SeqCst);
            if quit {
                // INVARIANT: set before the exit, so that the exit does not ask again.
                MAY_QUIT.store(true, Ordering::SeqCst);
                app.exit(0);
            }
        });
}

/// Quits, or asks first while exports run. For the menu that only macOS has.
#[cfg(target_os = "macos")]
fn quit(app: &tauri::AppHandle) {
    if must_ask(app) {
        ask_to_quit(app);
    } else {
        app.exit(0);
    }
}

/// The id of the app's own Quit item.
#[cfg(target_os = "macos")]
const QUIT_ITEM: &str = "quit";
#[cfg(target_os = "macos")]
const OPEN_PROJECT_ITEM: &str = "open_project";
#[cfg(target_os = "macos")]
const SAVE_PROJECT_ITEM: &str = "save_project";
#[cfg(target_os = "macos")]
const SAVE_PROJECT_AS_ITEM: &str = "save_project_as";

/// The event that tells the UI a project item of the menu was chosen. Its payload is the
/// action: `open`, `save` or `save_as`.
#[cfg(target_os = "macos")]
const PROJECT_MENU_EVENT: &str = "menu://project";

/// The action of a project item of the menu, by its id.
#[cfg(target_os = "macos")]
fn project_menu_action(id: &str) -> Option<&'static str> {
    match id {
        OPEN_PROJECT_ITEM => Some("open"),
        SAVE_PROJECT_ITEM => Some("save"),
        SAVE_PROJECT_AS_ITEM => Some("save_as"),
        _ => None,
    }
}

/// The menu bar of macOS: what Tauri gives by default, but with a Quit of the app's own.
// EXTERNAL: Tauri's Quit ends the app without `RunEvent::ExitRequested`, so it could not ask.
// The Dock's Quit and logging out do the same; they still stop every export (`RunEvent::Exit`).
#[cfg(target_os = "macos")]
fn set_menu(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::{MenuBuilder, MenuItemBuilder, SubmenuBuilder};
    let quit_item = MenuItemBuilder::with_id(QUIT_ITEM, "Quit Video Converter")
        .accelerator("CmdOrCtrl+Q")
        .build(app)?;
    let app_menu = SubmenuBuilder::new(app, "Video Converter")
        .about(None)
        .separator()
        .services()
        .separator()
        .hide()
        .hide_others()
        .show_all()
        .separator()
        .item(&quit_item)
        .build()?;
    let open_item = MenuItemBuilder::with_id(OPEN_PROJECT_ITEM, "Open Project…")
        .accelerator("CmdOrCtrl+O")
        .build(app)?;
    let save_item = MenuItemBuilder::with_id(SAVE_PROJECT_ITEM, "Save Project")
        .accelerator("CmdOrCtrl+S")
        .build(app)?;
    let save_as_item = MenuItemBuilder::with_id(SAVE_PROJECT_AS_ITEM, "Save Project As…")
        .accelerator("CmdOrCtrl+Shift+S")
        .build(app)?;
    let file = SubmenuBuilder::new(app, "File")
        .item(&open_item)
        .separator()
        .item(&save_item)
        .item(&save_as_item)
        .build()?;
    let edit = SubmenuBuilder::new(app, "Edit")
        .undo()
        .redo()
        .separator()
        .cut()
        .copy()
        .paste()
        .select_all()
        .build()?;
    let view = SubmenuBuilder::new(app, "View").fullscreen().build()?;
    let window = SubmenuBuilder::new(app, "Window")
        .minimize()
        .maximize()
        .separator()
        .close_window()
        .build()?;
    let menu = MenuBuilder::new(app)
        .items(&[&app_menu, &file, &edit, &view, &window])
        .build()?;
    app.set_menu(menu)?;
    app.on_menu_event(|app, event| {
        let id = event.id().as_ref();
        if id == QUIT_ITEM {
            quit(app);
        } else if let Some(action) = project_menu_action(id) {
            // The UI runs the same commands as its own buttons, so it learns of the result.
            if let Err(error) = app.emit(PROJECT_MENU_EVENT, action) {
                tracing::warn!(%error, "A project menu item could not reach the UI");
            }
        }
    });
    Ok(())
}

/// Ends the exports with their thumbnails and proxies, and the questions to FFmpeg, so that no
/// FFmpeg outlives the app and no unfinished file stays behind. A piece that does not stop is
/// not waited for: the app must exit.
fn stop_background_work(app: &tauri::AppHandle) {
    /// For all together.
    const LIMIT: Duration = Duration::from_secs(2);
    // Not there when the app exits because it could not start.
    let exports = app.try_state::<Exports>();
    let until = Instant::now() + LIMIT;
    let encoders = app.try_state::<Encoders>();
    if let Some(encoders) = &encoders {
        encoders.stop();
    }
    let questions = app.state::<Questions>();
    // INVARIANT: told before the first wait, so that all stop at the same time.
    questions.close();
    let left = || until.saturating_duration_since(Instant::now());
    // The first wait: it stops exports, thumbnails and proxies at once.
    let ended = exports.is_none_or(|exports| exports.shutdown(left()))
        & questions.wait(left())
        & encoders.is_none_or(|encoders| encoders.wait(left()));
    if !ended {
        tracing::warn!("Background work did not stop before the app exited");
    }
}

/// Opens the main window as `tauri.conf.json` describes it.
///
/// It is opened here and not by Tauri (`"create": false`), because only here can it be kept from
/// leaving the app's own pages and from opening further windows; see [`guard`].
fn open_window(app: &tauri::App) -> tauri::Result<()> {
    let config = app.config();
    // A release carries the address from tauri.conf.json too, but there it is not the app's.
    let dev_url = config.build.dev_url.clone().filter(|_| tauri::is_dev());
    let window = config
        .app
        .windows
        .first()
        .expect("tauri.conf.json describes a window");
    // Ways out that no navigation takes: WebRTC and host-name lookups (`guard.rs`).
    let dev_host = dev_url
        .as_ref()
        .and_then(|url| url.host_str())
        .map(str::to_owned);
    let mut builder = WebviewWindowBuilder::from_config(app, window)?
        .initialization_script_for_all_frames(guard::NO_EXITS_SCRIPT);
    if cfg!(windows) {
        builder = builder.additional_browser_args(&guard::browser_args(dev_host.as_deref()));
    }
    let mut builder = builder
        .on_navigation(move |url| {
            let stays = is_app_url(url, dev_url.as_ref(), cfg!(windows));
            if !stays {
                // Not the address: what it carries may be what was to be sent out.
                tracing::warn!("The window was kept from leaving the app");
            }
            stays
        })
        .on_new_window(|_, _| NewWindowResponse::Deny);
    // WebView2 and WebKitGTK save a download without asking, and it is no navigation: a page
    // could put an `ffmpeg.exe` of its own on the disk. On macOS wry refuses a download before
    // its request is sent, but only as long as there is no handler.
    if !cfg!(target_os = "macos") {
        builder = builder.on_download(|_, _| false);
    }
    let window = builder.build()?;
    #[cfg(target_os = "linux")]
    note_page_drags(&window, app.state::<PageDrag>().inner().clone())?;
    // What the script cannot close on macOS: a frame that has not loaded yet still has WebRTC,
    // and `preconnect` hints still connect. WebKit's own switches turn both off.
    #[cfg(target_os = "macos")]
    vc_webkit::switch_off(&window)?;
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let _ = window;
    Ok(())
}

/// Notes the drags that begin in the page, as GTK reports them on the webview: only on Linux
/// does a drop of one of them reach the window's drop event as paths (`PageDrag`).
#[cfg(target_os = "linux")]
fn note_page_drags(window: &tauri::WebviewWindow, drags: PageDrag) -> tauri::Result<()> {
    use gtk::prelude::WidgetExt;
    window.with_webview(move |webview| {
        let view = webview.inner();
        let begun = drags.clone();
        view.connect_drag_begin(move |_, _| begun.begin(Instant::now()));
        view.connect_drag_end(move |_, _| drags.end(Instant::now()));
    })
}

/// Starts the app and blocks until its last window closes.
///
/// # Panics
///
/// Panics when the Tauri runtime cannot start, for example without a display.
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .manage(ToolchainCache::default())
        .manage(Questions::default())
        .manage(ChosenPaths::default())
        .manage(PageDrag::default())
        .manage(Served::default())
        // Thumbnails, covers and previews, compared as text before anything is opened.
        .register_asynchronous_uri_scheme_protocol(
            media_scheme::SCHEME,
            |context, request, responder| {
                let app = context.app_handle().clone();
                // Reading a file may take a while on a share: not on the thread of the window.
                tauri::async_runtime::spawn_blocking(move || {
                    let range = request
                        .headers()
                        .get(tauri::http::header::RANGE)
                        .and_then(|value| value.to_str().ok());
                    let response = match cache_dir(&app) {
                        Ok(cache) => media_scheme::answer(
                            request.uri().path(),
                            range,
                            &cache,
                            &app.state::<Served>(),
                            media_scheme::open_file,
                        ),
                        Err(_) => tauri::http::Response::builder()
                            .status(tauri::http::StatusCode::NOT_FOUND)
                            .body(Vec::new())
                            .unwrap_or_default(),
                    };
                    responder.respond(response);
                });
            },
        )
        .manage(Searches::default())
        .manage(PickedTargets::default())
        // The window's own event, which the webview cannot send. Tauri tells the UI of the drop
        // just before it calls this, but the UI's request for the files comes through the same
        // event loop, so only after this is done.
        .on_window_event(|window, event| match event {
            WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) => {
                // A drag that began in the page chooses nothing (`PageDrag`).
                if window.state::<PageDrag>().is_active(Instant::now()) {
                    tracing::warn!("A drop of a drag that began in the page was ignored");
                } else {
                    window.state::<ChosenPaths>().add(paths.iter().cloned());
                }
            }
            // Closing the one window ends the app.
            WindowEvent::CloseRequested { api, .. } if must_ask(window.app_handle()) => {
                api.prevent_close();
                ask_to_quit(window.app_handle());
            }
            _ => {}
        })
        .setup(|app| {
            // Logging first, so that what the settings have to report is recorded.
            start_logging(app);
            load_settings(app);
            load_projects(app);
            start_exports(app);
            start_encoder_test(app);
            #[cfg(target_os = "macos")]
            set_menu(app)?;
            // INVARIANT: the window comes last. Its page calls commands, and those need the state
            // that the steps above manage.
            open_window(app)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            app_info,
            ffmpeg_status,
            get_settings,
            update_settings,
            pick_files,
            pick_folders,
            expand_paths,
            stop_search,
            probe_file,
            request_thumbnails,
            cancel_thumbnails,
            request_keyframes,
            cancel_keyframes,
            add_project_export,
            open_preview,
            cancel_preview,
            find_cover,
            small_cover,
            plan_export,
            pick_output,
            pick_output_folder,
            add_export,
            available_encoders,
            list_exports,
            cancel_export,
            retry_export,
            move_export,
            remove_export,
            show_export,
            project_new,
            project_current,
            project_edit,
            project_undo,
            project_redo,
            project_save,
            project_save_as,
            project_open,
            project_open_recent,
            project_recent,
            project_locate_source
        ])
        .build(tauri::generate_context!())
        .expect("failed to start Video Converter")
        .run(|app, event| {
            // `code` is set when the app itself exits (`quit`); without it, the last window went.
            if let tauri::RunEvent::ExitRequested {
                code: None, api, ..
            } = &event
            {
                if must_ask(app) {
                    api.prevent_exit();
                    ask_to_quit(app);
                }
            }
            if let tauri::RunEvent::Exit = event {
                tracing::info!("Video Converter exits");
                // INVARIANT: before the log is closed, since what is stopped may still log.
                stop_background_work(app);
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
    //!
    //! `warn_kind` (what `probe_file` and `open_preview` log when they fail; issue #102),
    //! through the app's JSON log subscriber writing into memory
    //! 9. A failure is logged as one WARN line with the error's kind by its wire name and the
    //!    given message, for the kinds and messages of both commands: number of lines, `level`,
    //!    `fields.kind`, `fields.message`.
    //! 10. The log line carries no path: an error whose message and detail name
    //!     `/Users/alice/Films/secret.mkv` logs a line that contains neither `alice` nor
    //!     `secret.mkv`, nor the error's message or detail.
    //!
    //! `log_search` (what a search for FFmpeg logs; issue #113)
    //! 15. A toolchain that was found is logged as one INFO line with its source and both
    //!     versions, and no path: `level`, `fields`.
    //! 16. A failed search, of each kind, is logged as one WARN line with the kind and no path:
    //!     `level`, `fields.kind`.
    //!
    //! `check_with` and `probe_with` over the `ToolchainCache` (a failed search is remembered for
    //! `toolchain::FAILURE_MEMORY`; issue #79)
    //! 11. A fresh check searches again, and what it finds is used afterwards: the checked and
    //!     the used `Toolchain`, number of `locate` runs.
    //! 12. A fresh check that fails forgets the toolchain found before: the next use gets the
    //!     check's failure, not the old toolchain, without searching again: error kind, number of
    //!     `locate` runs.
    //! 13. Three files read right after a failed search do not search again: number of `locate`
    //!     runs, `kind` of each of the three errors, programs run.
    //! 14. A fresh check right after a failed search searches again, and what it finds is used
    //!     afterwards: the checked and the used `Toolchain`, number of `locate` runs.
    //!
    //! `check_output_dir` (the webview cannot name the folder for exports; issue #59)
    //! 17. Settings that keep or clear the folder for exports pass; settings that name another
    //!     folder, also where none was set, are refused: result, `kind`, `message`.
    //! 18. Checked inside `SettingsStore::change`, as `update_settings` does, against the
    //!     settings current under the lock: settings read before the folder was picked anew
    //!     (a stale `output_dir`) are refused and change nothing (issue #143): `kind`,
    //!     `message`, `get()`, file text.

    use super::*;
    use crate::toolchain::ToolchainCache;
    use serde_json::{json, Value};
    use std::fs;
    use std::io;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tempfile::TempDir;
    use vc_core::error::ErrorKind;
    use vc_ffmpeg::locate::Source;
    use vc_ffmpeg::probe::parse_probe;
    use vc_ffmpeg::run::{Output, Runner};

    const MP4_H264_AAC: &str = include_str!("../../tests/fixtures/ffprobe/mp4-h264-aac.json");

    #[test]
    fn settings_keep_or_clear_the_folder_for_exports_but_never_name_another() {
        let with = |folder: Option<&str>| Settings {
            output_dir: folder.map(str::to_owned),
            ..Settings::default()
        };
        let films = with(Some("/Users/me/Films"));
        let none = with(None);

        assert!(check_output_dir(&films, &films).is_ok());
        assert!(check_output_dir(&films, &none).is_ok());
        assert!(check_output_dir(&none, &none).is_ok());
        for (stored, new) in [(&films, with(Some("/etc"))), (&none, with(Some("/etc")))] {
            let error = check_output_dir(stored, &new).unwrap_err();
            assert_eq!(error.kind, ErrorKind::InvalidArgument);
            assert_eq!(
                error.message,
                "The folder for exports is chosen in its dialog, not sent with the settings."
            );
        }
    }

    #[test]
    fn settings_with_a_stale_folder_for_exports_are_refused_and_change_nothing() {
        let config = TempDir::new().unwrap();
        let (store, _) = SettingsStore::open(Some(config.path().to_owned()));
        // Full paths on every system: the store refuses others.
        let folder = |name: &str| config.path().join(name).to_string_lossy().into_owned();
        let read_by_the_ui = store
            .update(Settings {
                output_dir: Some(folder("Films")),
                ..Settings::default()
            })
            .unwrap();
        // The folder is picked anew, as `pick_output_folder` does it.
        let picked = store
            .change(|current| {
                Ok(Settings {
                    output_dir: Some(folder("Exports")),
                    ..current.clone()
                })
            })
            .unwrap();
        let file_before = fs::read_to_string(config.path().join("settings.json")).unwrap();
        let sent = Settings {
            cache_limit_mb: read_by_the_ui.cache_limit_mb + 1,
            ..read_by_the_ui
        };

        // As `update_settings` does it.
        let error = store
            .change(|current| check_output_dir(current, &sent).map(|()| sent.clone()))
            .unwrap_err();

        assert_eq!(error.kind, ErrorKind::InvalidArgument);
        assert_eq!(
            error.message,
            "The folder for exports is chosen in its dialog, not sent with the settings."
        );
        assert_eq!(store.get(), picked);
        assert_eq!(
            fs::read_to_string(config.path().join("settings.json")).unwrap(),
            file_before
        );
    }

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
            tone_mapping: false,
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
            tone_mapping: false,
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

    /// A `locate` that counts its runs and finds no FFmpeg.
    fn counting_not_found(
        runs: &AtomicUsize,
    ) -> impl FnOnce() -> Result<Toolchain, FfmpegError> + '_ {
        move || {
            runs.fetch_add(1, Ordering::SeqCst);
            Err(FfmpegError::NotFound {
                settings_dir: None,
                searched: vec![PathBuf::from("/usr/bin")],
            })
        }
    }

    #[test]
    fn a_fresh_check_searches_again_and_what_it_finds_is_used_afterwards() {
        let cache = ToolchainCache::default();
        let runs = AtomicUsize::new(0);
        cache.get_or_locate(counting(&runs)).unwrap();

        let checked = check_with(&cache, counting(&runs)).unwrap();
        let used = cache.get_or_locate(counting(&runs)).unwrap();

        assert_eq!(checked, located());
        assert_eq!(used, located());
        assert_eq!(runs.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_fresh_check_that_fails_forgets_the_toolchain_found_before() {
        let cache = ToolchainCache::default();
        let runs = AtomicUsize::new(0);
        cache.get_or_locate(counting(&runs)).unwrap();

        let error = check_with(&cache, counting_not_found(&runs)).expect_err("nothing found");
        // Right after the check: its failure is remembered, the toolchain before it is gone.
        let next = cache.get_or_locate(counting(&runs));

        assert_eq!(error.kind(), ErrorKind::FfmpegNotFound);
        assert_eq!(
            next.map_err(|error| error.kind()),
            Err(ErrorKind::FfmpegNotFound)
        );
        assert_eq!(runs.load(Ordering::SeqCst), 2, "searched after the check");
    }

    #[test]
    fn three_files_read_right_after_a_failed_search_do_not_search_again() {
        let files = [
            source_file("first.mp4"),
            source_file("second.mp4"),
            source_file("third.mp4"),
        ];
        let cache = ToolchainCache::default();
        let runner = FakeRunner::new(Ok(MP4_H264_AAC));
        let runs = AtomicUsize::new(0);

        let kinds: Vec<ErrorKind> = files
            .iter()
            .map(|(_dir, path)| {
                probe_with(&cache, counting_not_found(&runs), &runner, path)
                    .expect_err("no FFmpeg")
                    .kind
            })
            .collect();

        assert_eq!(runs.load(Ordering::SeqCst), 1, "searched again");
        assert_eq!(kinds, [ErrorKind::FfmpegNotFound; 3]);
        assert_eq!(runner.programs_run(), Vec::<PathBuf>::new(), "programs run");
    }

    #[test]
    fn a_fresh_check_right_after_a_failed_search_searches_again() {
        let cache = ToolchainCache::default();
        let runs = AtomicUsize::new(0);
        cache
            .get_or_locate(counting_not_found(&runs))
            .expect_err("nothing found");

        let checked = check_with(&cache, counting(&runs)).unwrap();
        let used = cache.get_or_locate(counting(&runs)).unwrap();

        assert_eq!(checked, located());
        assert_eq!(used, located());
        assert_eq!(runs.load(Ordering::SeqCst), 2);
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

    // ----- warn_kind -----

    /// What a subscriber wrote, shared with the test.
    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);

    impl io::Write for Captured {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// The lines that `log` writes through the app's log subscriber.
    fn logged(log: impl FnOnce()) -> Vec<String> {
        let captured = Captured::default();
        let writer = captured.clone();
        tracing::subscriber::with_default(logging::subscriber(move || writer.clone()), log);
        let bytes = captured.0.lock().unwrap().clone();
        String::from_utf8(bytes)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    const SECRET_PATH: &str = "/Users/alice/Films/secret.mkv";

    /// An error that names the user's file in its message and its detail, as ffprobe's do.
    fn error_naming_the_file(kind: ErrorKind) -> CommandError {
        CommandError::new(kind, format!("\"{SECRET_PATH}\" could not be read."))
            .with_detail(format!("{SECRET_PATH}: moov atom not found"))
    }

    #[test]
    fn a_failure_is_logged_as_one_warn_line_with_its_kind_and_the_given_message() {
        let cases = [
            (
                ErrorKind::MediaUnreadable,
                "media_unreadable",
                "A preview could not be opened",
            ),
            (
                ErrorKind::FfmpegNotFound,
                "ffmpeg_not_found",
                "A file could not be read",
            ),
        ];
        for (kind, wire_name, message) in cases {
            let error = error_naming_the_file(kind);

            let lines = logged(|| warn_kind(message)(&error));

            assert_eq!(lines.len(), 1, "{message}: {lines:?}");
            let line: Value = serde_json::from_str(&lines[0]).unwrap();
            assert_eq!(line["level"], json!("WARN"), "{line}");
            assert_eq!(line["fields"]["kind"], json!(wire_name), "{line}");
            assert_eq!(line["fields"]["message"], json!(message), "{line}");
        }
    }

    /// `line` as it was logged, which must not hold a path.
    fn logged_search(found: &Result<Toolchain, FfmpegError>) -> Value {
        let lines = logged(|| log_search(found));
        assert_eq!(lines.len(), 1, "{lines:?}");
        for leak in ["alice", "/", "\\"] {
            assert!(!lines[0].contains(leak), "{leak:?} in {}", lines[0]);
        }
        serde_json::from_str(&lines[0]).unwrap()
    }

    /// A folder below the home folder of an account.
    fn home_folder() -> PathBuf {
        PathBuf::from("/Users/alice/ffmpeg")
    }

    #[test]
    fn a_found_toolchain_is_logged_without_its_paths() {
        let tool = |name: &str, version: &str| Tool {
            path: home_folder().join(name),
            version: version.to_owned(),
        };

        let line = logged_search(&Ok(Toolchain {
            ffmpeg: tool("ffmpeg", "9.1"),
            ffprobe: tool("ffprobe", "9.0"),
            ..located()
        }));

        assert_eq!(line["level"], json!("INFO"), "{line}");
        assert_eq!(
            line["fields"],
            json!({
                "message": "FFmpeg found",
                "source": "settings",
                "ffmpeg_version": "9.1",
                "ffprobe_version": "9.0"
            })
        );
    }

    #[test]
    fn a_failed_search_is_logged_with_its_kind_and_without_its_paths() {
        for (error, kind) in [
            (
                FfmpegError::NotFound {
                    settings_dir: Some(home_folder()),
                    searched: vec![home_folder()],
                },
                "ffmpeg_not_found",
            ),
            (
                FfmpegError::Unusable {
                    path: home_folder().join("ffmpeg"),
                    reason: "/Users/alice/ffmpeg/ffmpeg: not an executable".to_owned(),
                },
                "ffmpeg_unusable",
            ),
        ] {
            let line = logged_search(&Err(error));

            assert_eq!(line["level"], json!("WARN"), "{line}");
            assert_eq!(line["fields"]["kind"], json!(kind), "{line}");
        }
    }

    #[test]
    fn the_log_line_of_a_failure_carries_no_path() {
        let error = error_naming_the_file(ErrorKind::MediaUnreadable);

        let lines = logged(|| warn_kind("A preview could not be opened")(&error));

        assert_eq!(lines.len(), 1, "{lines:?}");
        let line = &lines[0];
        for leak in [
            "alice",
            "secret.mkv",
            "moov atom not found",
            "could not be read.",
        ] {
            assert!(!line.contains(leak), "{leak:?} in {line}");
        }
    }
}
