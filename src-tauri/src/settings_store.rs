//! Loads the user settings from, and saves them to, `settings.json` in the OS config folder.
//!
//! What the settings are, how old files are read and what is valid is decided in
//! `vc_core::settings`. This module only moves the text between that and the disk.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use vc_core::error::ErrorKind;
use vc_core::settings::Settings;

use crate::error::CommandError;

pub const SETTINGS_FILE: &str = "settings.json";
/// Where a settings file goes that could not be read at all, so that the next save does not
/// overwrite what may be a hand-edited file with one typing mistake.
pub const INVALID_SETTINGS_FILE: &str = "settings.invalid.json";
/// The unfinished copy of a save. It replaces the settings file only when completely written.
const PART_FILE: &str = "settings.json.part";

/// The settings of the running app, and the file behind them.
pub struct SettingsStore {
    /// The config folder. `None` when the OS has none to offer: settings then last until exit.
    dir: Option<PathBuf>,
    current: Mutex<Settings>,
}

impl SettingsStore {
    /// Loads the settings from `dir`. This never fails, because the app must start whatever
    /// state the file is in; the returned sentences say what could not be used. They are for the
    /// log and name no folder, since that usually holds the account name.
    pub fn open(dir: Option<PathBuf>) -> (Self, Vec<String>) {
        let (settings, warnings) = dir.as_deref().map(load).unwrap_or_default();
        let store = Self {
            dir,
            current: Mutex::new(settings),
        };
        (store, warnings)
    }

    pub fn get(&self) -> Settings {
        self.lock().clone()
    }

    /// Checks `settings`, saves them and makes them current, in that order: when the check or
    /// the save fails, the old settings stay in force and the file is as it was.
    pub fn update(&self, settings: Settings) -> Result<Settings, CommandError> {
        self.change(|_| Ok(settings))
    }

    /// Makes new settings from the current ones with `f`, then checks, saves and stores them,
    /// all under one lock: a change that reads the settings cannot undo another that ran in
    /// between (#143). When `f`, the check or the save fails, nothing changes.
    pub fn change(
        &self,
        f: impl FnOnce(&Settings) -> Result<Settings, CommandError>,
    ) -> Result<Settings, CommandError> {
        // Held across the write, so that two changes cannot leave the file and the memory
        // with different settings.
        let mut current = self.lock();
        // INVARIANT: `f` runs under the lock: it must not call back into this store (the lock is
        // not reentrant) and must not wait on the user, or every read of the settings waits too.
        let settings = f(&current)?.validated()?;
        if let Some(dir) = &self.dir {
            save(dir, &settings).map_err(|error| {
                CommandError::new(ErrorKind::Io, "The settings could not be saved.")
                    .with_detail(format!("{}: {error}", dir.join(SETTINGS_FILE).display()))
            })?;
        }
        *current = settings.clone();
        Ok(settings)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Settings> {
        // The settings are replaced in one assignment, so a thread that panicked while holding
        // the lock cannot have left them half-changed.
        self.current.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn load(dir: &Path) -> (Settings, Vec<String>) {
    let file = dir.join(SETTINGS_FILE);
    let text = match fs::read(&file) {
        // A file with bytes that are not text is read as empty, which sets it aside below.
        // Reading around such a byte would change the value it sits in, a folder for example.
        Ok(bytes) => String::from_utf8(bytes).unwrap_or_default(),
        // The first start, or settings never changed.
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return (Settings::default(), Vec::new());
        }
        Err(error) => {
            let warning =
                format!("The settings file could not be read ({error}); using the defaults.");
            return (Settings::default(), vec![warning]);
        }
    };
    let mut loaded = Settings::from_json(&text);
    if loaded.unreadable {
        let aside = dir.join(INVALID_SETTINGS_FILE);
        // The rename replaces an older copy: only the latest unreadable file is kept.
        loaded.warnings.push(match fs::rename(&file, &aside) {
            Ok(()) => {
                format!("The unreadable settings file was kept as {INVALID_SETTINGS_FILE}.")
            }
            Err(error) => format!(
                "The unreadable settings file could not be set aside ({error}); the next \
                 change to the settings overwrites it."
            ),
        });
    }
    (loaded.settings, loaded.warnings)
}

fn save(dir: &Path, settings: &Settings) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let part = dir.join(PART_FILE);
    // A save that was interrupted may have left one behind.
    let _ = fs::remove_file(&part);
    let written = write_new(&part, &settings.to_json())
        .and_then(|()| fs::rename(&part, dir.join(SETTINGS_FILE)));
    if written.is_err() {
        // Nothing is left to remove after a successful rename.
        let _ = fs::remove_file(&part);
    }
    written
}

/// Writes `text` to a file that must not exist yet, and waits until it is on the disk.
fn write_new(file: &Path, text: &str) -> io::Result<()> {
    // `create_new` refuses a link that appeared at this name, where a plain write would
    // overwrite whatever the link points to.
    let mut new = File::options().write(true).create_new(true).open(file)?;
    new.write_all(text.as_bytes())?;
    // Without this, a power cut after the rename can leave an empty settings file.
    new.sync_all()
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check:
    //! 1. The file names are pinned: `SETTINGS_FILE`, `INVALID_SETTINGS_FILE`.
    //! 2. An empty config folder gives the defaults and creates no file: `get()`, warnings, the
    //!    folder's entries.
    //! 3. An update survives a restart: `get()` and warnings of a second `open` on the same folder.
    //! 4. `update` returns and keeps the validated settings: the returned value, `get()`.
    //! 5. The file on disk is exactly `to_json()` of the stored settings: file text.
    //! 6. An update leaves no temporary file behind: the folder's entries.
    //! 7. An update into a folder that does not exist yet creates it: folder exists, file text.
    //! 8. A corrupt file is moved aside and the defaults are used: `get()`, warnings, text of
    //!    `settings.invalid.json`, `settings.json` gone.
    //! 9. A corrupt file replaces an older `settings.invalid.json`: its text.
    //! 10. After a corrupt file, an update writes a fresh `settings.json` and keeps the corrupt
    //!     copy: text of both files.
    //! 11. A partly damaged file keeps what is readable and stays where it is: `get()`, warnings,
    //!     text of `settings.json`, no `settings.invalid.json`.
    //! 12. A settings file that cannot be read gives the defaults and a warning: `get()`, warnings.
    //! 13. An invalid update is rejected and changes nothing: error `kind`, `get()`, file text.
    //! 14. A failed write is reported as I/O and changes nothing: error `kind`, `get()`.
    //! 15. Without a config folder the settings live in memory: `get()`, warnings, update result,
    //!     invalid update rejected.
    //! 16. The store can be shared between threads: `SettingsStore: Send + Sync` (compile time).
    //! 17. A file that is not text is moved aside like any unreadable one: `get()`, warnings, the
    //!     folder's entries, bytes of `settings.invalid.json`.
    //! 18. A `.part` file left by an interrupted save does not stop the next one: the folder's
    //!     entries, file text.
    //! 19. (Unix) A save does not write through a link at the `.part` name: the link target's
    //!     text, the folder's entries.
    //! 20. A byte that is not text inside one value moves the file aside as well: `get()`,
    //!     warnings, the folder's entries, the bytes of the copy.
    //! 21. A second update replaces the first: the returned value, `get()`, file text, `get()`
    //!     after a restart.
    //! 22. A failed rename removes the `.part` file and reports I/O with the settings path:
    //!     error `kind`, `detail`, the folder's entries, `get()`.
    //! 24. No warning names the config folder, which holds the account name and would end up in
    //!     the log (issue #113): the warnings about a corrupt and an unreadable file.
    //! 23. Concurrent updates from several threads leave file and memory alike: file text against
    //!     `get()`, the folder's entries, `get()` after a restart.
    //! 25. `change` hands its function the current settings and keeps what it returns,
    //!     validated, in memory and on disk (issue #143): the value the function saw, the
    //!     returned value, `get()`, file text.
    //! 26. When the function of `change` fails, its error is returned and nothing changes:
    //!     error `kind` and `message`, `get()`, file text.
    //! 27. Concurrent `change`s that each count up lose no change: `cache_limit_mb` in memory
    //!     and on disk against the start plus the number of calls.

    use super::*;
    use vc_core::settings::DEFAULT_CACHE_LIMIT_MB;

    /// An absolute path that is absolute on every OS.
    fn abs(name: &str) -> String {
        std::env::temp_dir()
            .join(name)
            .to_string_lossy()
            .into_owned()
    }

    /// Valid settings with every field set to a non-default value.
    fn sample() -> Settings {
        Settings {
            version: 1,
            ffmpeg_dir: Some(abs("ffmpeg-bin")),
            output_dir: Some(abs("Exports")),
            preferred_video_encoder: Some("libx264".to_string()),
            cache_limit_mb: 4096,
        }
    }

    /// Names of all entries in `dir`, sorted.
    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn open_in(dir: &Path) -> (SettingsStore, Vec<String>) {
        SettingsStore::open(Some(dir.to_path_buf()))
    }

    fn read(dir: &Path, name: &str) -> String {
        fs::read_to_string(dir.join(name)).unwrap()
    }

    #[test]
    fn a_file_that_is_not_text_is_moved_aside_like_any_unreadable_one() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = [b'{', 0xff, 0xfe, b'}'];
        fs::write(dir.path().join(SETTINGS_FILE), bytes).unwrap();

        let (store, warnings) = open_in(dir.path());

        assert_eq!(store.get(), Settings::default());
        assert!(!warnings.is_empty());
        assert_eq!(entries(dir.path()), [INVALID_SETTINGS_FILE]);
        assert_eq!(
            fs::read(dir.path().join(INVALID_SETTINGS_FILE)).unwrap(),
            bytes
        );
    }

    #[test]
    fn a_leftover_from_an_interrupted_save_does_not_stop_the_next_one() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("settings.json.part"), "half a fi").unwrap();
        let (store, _) = open_in(dir.path());

        let stored = store.update(sample()).unwrap();

        assert_eq!(entries(dir.path()), [SETTINGS_FILE]);
        assert_eq!(read(dir.path(), SETTINGS_FILE), stored.to_json());
    }

    #[cfg(unix)]
    #[test]
    fn a_save_does_not_write_through_a_link_left_in_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let target = elsewhere.path().join("precious.txt");
        fs::write(&target, "keep me").unwrap();
        std::os::unix::fs::symlink(&target, dir.path().join("settings.json.part")).unwrap();
        let (store, _) = open_in(dir.path());

        store.update(sample()).unwrap();

        assert_eq!(fs::read_to_string(&target).unwrap(), "keep me");
        assert_eq!(entries(dir.path()), [SETTINGS_FILE]);
    }

    #[test]
    fn file_names_are_pinned() {
        assert_eq!(SETTINGS_FILE, "settings.json");
        assert_eq!(INVALID_SETTINGS_FILE, "settings.invalid.json");
    }

    #[test]
    fn an_empty_config_folder_gives_the_defaults_and_creates_no_file() {
        let dir = tempfile::tempdir().unwrap();

        let (store, warnings) = open_in(dir.path());

        assert_eq!(store.get(), Settings::default());
        assert_eq!(warnings, Vec::<String>::new());
        assert_eq!(entries(dir.path()), Vec::<String>::new());
    }

    #[test]
    fn an_update_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = open_in(dir.path());
        store.update(sample()).unwrap();
        drop(store);

        let (reopened, warnings) = open_in(dir.path());

        assert_eq!(reopened.get(), sample());
        assert_eq!(warnings, Vec::<String>::new());
    }

    #[test]
    fn update_returns_and_keeps_the_validated_settings() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = open_in(dir.path());
        let sent = Settings {
            version: 0,
            ffmpeg_dir: Some(format!("  {} ", abs("ffmpeg-bin"))),
            preferred_video_encoder: Some(String::new()),
            ..sample()
        };
        let expected = Settings {
            preferred_video_encoder: None,
            ..sample()
        };

        let stored = store.update(sent).unwrap();

        assert_eq!(stored, expected);
        assert_eq!(store.get(), expected);
    }

    #[test]
    fn the_file_on_disk_is_exactly_the_json_of_the_stored_settings() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = open_in(dir.path());

        let stored = store.update(sample()).unwrap();

        assert_eq!(read(dir.path(), SETTINGS_FILE), stored.to_json());
    }

    #[test]
    fn an_update_leaves_only_the_settings_file_in_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = open_in(dir.path());

        store.update(sample()).unwrap();
        store.update(Settings::default()).unwrap();

        assert_eq!(entries(dir.path()), vec![SETTINGS_FILE.to_string()]);
    }

    #[test]
    fn an_update_into_a_missing_folder_creates_it() {
        let dir = tempfile::tempdir().unwrap();
        let config_dir = dir.path().join("Video Converter").join("config");
        let (store, warnings) = open_in(&config_dir);
        assert_eq!(warnings, Vec::<String>::new());

        let stored = store.update(sample()).unwrap();

        assert!(config_dir.is_dir());
        assert_eq!(read(&config_dir, SETTINGS_FILE), stored.to_json());
    }

    #[test]
    fn a_corrupt_file_is_moved_aside_and_the_defaults_are_used() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(SETTINGS_FILE), "{ not json").unwrap();

        let (store, warnings) = open_in(dir.path());

        assert_eq!(store.get(), Settings::default());
        assert!(!warnings.is_empty());
        assert_eq!(read(dir.path(), INVALID_SETTINGS_FILE), "{ not json");
        assert!(
            !dir.path().join(SETTINGS_FILE).exists(),
            "{:?}",
            entries(dir.path())
        );
    }

    #[test]
    fn a_corrupt_file_replaces_an_older_invalid_copy() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(INVALID_SETTINGS_FILE), "older junk").unwrap();
        fs::write(dir.path().join(SETTINGS_FILE), "{ not json").unwrap();

        let (_store, warnings) = open_in(dir.path());

        assert!(!warnings.is_empty());
        assert_eq!(read(dir.path(), INVALID_SETTINGS_FILE), "{ not json");
        assert_eq!(entries(dir.path()), vec![INVALID_SETTINGS_FILE.to_string()]);
    }

    #[test]
    fn after_a_corrupt_file_an_update_writes_a_fresh_file_and_keeps_the_corrupt_copy() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(SETTINGS_FILE), "{ not json").unwrap();
        let (store, _) = open_in(dir.path());

        let stored = store.update(sample()).unwrap();

        assert_eq!(read(dir.path(), SETTINGS_FILE), stored.to_json());
        assert_eq!(read(dir.path(), INVALID_SETTINGS_FILE), "{ not json");
    }

    #[test]
    fn a_partly_damaged_file_keeps_what_is_readable_and_stays_where_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let output_dir = serde_json::to_string(&abs("Exports")).unwrap();
        let text = format!(r#"{{"version":1,"cacheLimitMb":"big","outputDir":{output_dir}}}"#);
        fs::write(dir.path().join(SETTINGS_FILE), &text).unwrap();

        let (store, warnings) = open_in(dir.path());

        assert_eq!(
            store.get(),
            Settings {
                output_dir: Some(abs("Exports")),
                cache_limit_mb: DEFAULT_CACHE_LIMIT_MB,
                ..Settings::default()
            }
        );
        assert!(!warnings.is_empty());
        assert_eq!(read(dir.path(), SETTINGS_FILE), text);
        assert_eq!(entries(dir.path()), vec![SETTINGS_FILE.to_string()]);
    }

    #[test]
    fn a_settings_file_that_cannot_be_read_gives_the_defaults_and_a_warning() {
        // A folder where the file should be: reading it fails on every OS.
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(SETTINGS_FILE)).unwrap();

        let (store, warnings) = open_in(dir.path());

        assert_eq!(store.get(), Settings::default());
        assert!(!warnings.is_empty());
    }

    #[test]
    fn no_warning_names_the_config_folder() {
        let corrupt = tempfile::tempdir().unwrap();
        fs::write(corrupt.path().join(SETTINGS_FILE), "{ not json").unwrap();
        let unreadable = tempfile::tempdir().unwrap();
        fs::create_dir(unreadable.path().join(SETTINGS_FILE)).unwrap();

        for dir in [corrupt, unreadable] {
            let (_store, warnings) = open_in(dir.path());

            assert!(!warnings.is_empty());
            let folder = dir.path().display().to_string();
            for warning in warnings {
                assert!(!warning.contains(&folder), "{warning}");
            }
        }
    }

    #[test]
    fn an_invalid_update_is_rejected_and_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = open_in(dir.path());
        store.update(sample()).unwrap();
        let file_before = read(dir.path(), SETTINGS_FILE);

        let error = store
            .update(Settings {
                ffmpeg_dir: Some("videos".to_string()),
                ..sample()
            })
            .unwrap_err();

        assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error:?}");
        assert_eq!(store.get(), sample());
        assert_eq!(read(dir.path(), SETTINGS_FILE), file_before);
        assert_eq!(entries(dir.path()), vec![SETTINGS_FILE.to_string()]);
    }

    #[test]
    fn a_failed_write_is_reported_as_io_and_changes_nothing() {
        // The config folder would have to be created inside a regular file.
        let dir = tempfile::tempdir().unwrap();
        let plain_file = dir.path().join("plain-file");
        fs::write(&plain_file, "not a folder").unwrap();
        let (store, _) = open_in(&plain_file.join("config"));

        let error = store.update(sample()).unwrap_err();

        assert_eq!(error.kind, ErrorKind::Io, "{error:?}");
        assert_eq!(store.get(), Settings::default());
        assert_eq!(read(dir.path(), "plain-file"), "not a folder");
    }

    #[test]
    fn without_a_config_folder_the_settings_live_in_memory() {
        let (store, warnings) = SettingsStore::open(None::<PathBuf>);
        assert_eq!(store.get(), Settings::default());
        assert_eq!(warnings, Vec::<String>::new());

        let stored = store.update(sample()).unwrap();

        assert_eq!(stored, sample());
        assert_eq!(store.get(), sample());

        let error = store
            .update(Settings {
                output_dir: Some("./out".to_string()),
                ..sample()
            })
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::InvalidArgument, "{error:?}");
        assert_eq!(store.get(), sample());
    }

    #[test]
    fn the_store_can_be_shared_between_threads() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<SettingsStore>();
    }

    #[test]
    fn a_byte_that_is_not_text_inside_a_value_moves_the_file_aside_too() {
        // Reading around the byte would change the value it sits in, a folder for example,
        // without anyone noticing.
        let dir = tempfile::tempdir().unwrap();
        let output_dir = serde_json::to_string(&abs("Exports")).unwrap();
        let mut bytes =
            format!(r#"{{"version":1,"outputDir":{output_dir},"preferredVideoEncoder":"lib"#)
                .into_bytes();
        bytes.push(0xff);
        bytes.extend_from_slice(br#"x264","cacheLimitMb":4096}"#);
        fs::write(dir.path().join(SETTINGS_FILE), &bytes).unwrap();

        let (store, warnings) = open_in(dir.path());

        assert_eq!(store.get(), Settings::default());
        assert!(!warnings.is_empty());
        assert_eq!(entries(dir.path()), [INVALID_SETTINGS_FILE]);
        assert_eq!(
            fs::read(dir.path().join(INVALID_SETTINGS_FILE)).unwrap(),
            bytes
        );
    }

    #[test]
    fn a_second_update_replaces_the_first_in_memory_on_disk_and_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = open_in(dir.path());
        let second = Settings {
            output_dir: None,
            preferred_video_encoder: Some("hevc_nvenc".to_string()),
            cache_limit_mb: 300,
            ..sample()
        };
        store.update(sample()).unwrap();

        let stored = store.update(second.clone()).unwrap();

        assert_eq!(stored, second);
        assert_eq!(store.get(), second);
        assert_eq!(read(dir.path(), SETTINGS_FILE), second.to_json());
        drop(store);
        assert_eq!(open_in(dir.path()).0.get(), second);
    }

    #[test]
    fn a_failed_rename_removes_the_part_file_and_reports_the_settings_path() {
        // A non-empty folder at the name of the settings file: no OS replaces it with a file.
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join(SETTINGS_FILE);
        fs::create_dir(&blocker).unwrap();
        fs::write(blocker.join("keep.txt"), "kept").unwrap();
        let (store, _) = open_in(dir.path());

        let error = store.update(sample()).unwrap_err();

        assert_eq!(error.kind, ErrorKind::Io, "{error:?}");
        let detail = error.detail.unwrap_or_default();
        assert!(detail.contains(&blocker.display().to_string()), "{detail}");
        assert_eq!(entries(dir.path()), [SETTINGS_FILE]);
        assert_eq!(read(&blocker, "keep.txt"), "kept");
        assert_eq!(store.get(), Settings::default());
    }

    #[test]
    fn concurrent_updates_leave_the_file_and_the_memory_alike() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = open_in(dir.path());

        std::thread::scope(|scope| {
            for thread in 0..8u64 {
                let store = &store;
                scope.spawn(move || {
                    for round in 0..10u64 {
                        let settings = Settings {
                            cache_limit_mb: 100 + thread * 10 + round,
                            ..sample()
                        };
                        store.update(settings).unwrap();
                    }
                });
            }
        });

        let current = store.get();
        assert_eq!(read(dir.path(), SETTINGS_FILE), current.to_json());
        assert_eq!(entries(dir.path()), [SETTINGS_FILE]);
        drop(store);
        assert_eq!(open_in(dir.path()).0.get(), current);
    }

    #[test]
    fn change_hands_over_the_current_settings_and_keeps_what_comes_back_validated() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = open_in(dir.path());
        store.update(sample()).unwrap();
        let mut seen = None;

        let stored = store
            .change(|current| {
                seen = Some(current.clone());
                Ok(Settings {
                    preferred_video_encoder: Some(String::new()),
                    cache_limit_mb: current.cache_limit_mb + 1,
                    ..current.clone()
                })
            })
            .unwrap();

        let expected = Settings {
            preferred_video_encoder: None,
            cache_limit_mb: 4097,
            ..sample()
        };
        assert_eq!(seen, Some(sample()));
        assert_eq!(stored, expected);
        assert_eq!(store.get(), expected);
        assert_eq!(read(dir.path(), SETTINGS_FILE), expected.to_json());
    }

    #[test]
    fn a_change_whose_function_fails_returns_its_error_and_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = open_in(dir.path());
        store.update(sample()).unwrap();
        let file_before = read(dir.path(), SETTINGS_FILE);

        let error = store
            .change(|_| {
                Err(CommandError::new(
                    ErrorKind::InvalidArgument,
                    "Not like this.",
                ))
            })
            .unwrap_err();

        assert_eq!(error.kind, ErrorKind::InvalidArgument);
        assert_eq!(error.message, "Not like this.");
        assert_eq!(store.get(), sample());
        assert_eq!(read(dir.path(), SETTINGS_FILE), file_before);
    }

    #[test]
    fn concurrent_changes_lose_no_change() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = open_in(dir.path());
        store.update(sample()).unwrap();
        let (threads, rounds) = (8u64, 10u64);

        std::thread::scope(|scope| {
            for _ in 0..threads {
                let store = &store;
                scope.spawn(move || {
                    for _ in 0..rounds {
                        store
                            .change(|current| {
                                Ok(Settings {
                                    cache_limit_mb: current.cache_limit_mb + 1,
                                    ..current.clone()
                                })
                            })
                            .unwrap();
                    }
                });
            }
        });

        let expected = Settings {
            cache_limit_mb: 4096 + threads * rounds,
            ..sample()
        };
        assert_eq!(store.get(), expected);
        assert_eq!(read(dir.path(), SETTINGS_FILE), expected.to_json());
    }
}
