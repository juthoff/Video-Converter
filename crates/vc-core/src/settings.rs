//! The user's settings: a versioned struct, read leniently from JSON and checked before it is stored.
//!
//! The shell stores them as JSON in the OS config directory (`src-tauri/src/settings_store.rs`);
//! this module only turns text into settings and back, and checks what the UI sends.

use std::fmt::Display;
use std::path::{Component, Path, Prefix};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::CoreError;

/// The version of the settings format. Raise it when a field changes its meaning or its name,
/// and add the step that carries old files over to [`MIGRATIONS`].
pub const SETTINGS_VERSION: u32 = 1;

/// Two gigabytes: room for the thumbnails and waveforms of a few hundred sources.
pub const DEFAULT_CACHE_LIMIT_MB: u64 = 2048;
/// Below this the cache would evict what the editor is showing.
pub const MIN_CACHE_LIMIT_MB: u64 = 100;
/// A terabyte. Larger values are typing mistakes.
pub const MAX_CACHE_LIMIT_MB: u64 = 1_000_000;

/// As long as the longest path Linux accepts (macOS: 1024; Windows goes further only with the
/// `\\?\` long form, which nobody types). Keeps a runaway value out of the file and the log.
pub const MAX_FOLDER_BYTES: usize = 4096;
/// FFmpeg's longest encoder names have about 20 characters.
pub const MAX_ENCODER_CHARS: usize = 64;
/// How much of a refused value a message repeats.
const MAX_QUOTED_CHARS: usize = 100;

/// What the app remembers between runs. Mirrored as `Settings` in `ui/src/backend.ts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    /// Always [`SETTINGS_VERSION`] in memory; older files are migrated when they are read.
    pub version: u32,
    /// The folder that holds ffmpeg and ffprobe. `None`: search for them. A build that carries
    /// its own FFmpeg uses that copy and ignores this folder.
    pub ffmpeg_dir: Option<String>,
    /// The folder exports go to by default. `None`: next to the source file.
    pub output_dir: Option<String>,
    /// The FFmpeg encoder to use for video, for example `h264_videotoolbox`. `None`: the app
    /// chooses.
    pub preferred_video_encoder: Option<String>,
    /// How large the thumbnail, waveform and proxy cache may grow, in megabytes.
    pub cache_limit_mb: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: SETTINGS_VERSION,
            ffmpeg_dir: None,
            output_dir: None,
            preferred_video_encoder: None,
            cache_limit_mb: DEFAULT_CACHE_LIMIT_MB,
        }
    }
}

/// The result of reading a settings file, which never fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loaded {
    pub settings: Settings,
    /// One sentence per thing that could not be used, for the log.
    pub warnings: Vec<String>,
    /// True when the text was not a JSON object at all, so nothing of it could be kept.
    pub unreadable: bool,
}

/// `MIGRATIONS[n]` turns a file of version `n` into one of version `n + 1`.
///
/// Version 0 is a file without a `version` field, as written before versions existed. Its
/// fields have the names and meanings of version 1, so there is nothing to change.
const MIGRATIONS: [fn(&mut Map<String, Value>); SETTINGS_VERSION as usize] = [|_fields| {}];

// INVARIANT: the names `rename_all = "camelCase"` gives the fields of `Settings`. `to_json` writes
// through the derive, `from_json` reads by these keys; a new field needs a key and a read here.
const KEY_VERSION: &str = "version";
const KEY_FFMPEG_DIR: &str = "ffmpegDir";
const KEY_OUTPUT_DIR: &str = "outputDir";
const KEY_ENCODER: &str = "preferredVideoEncoder";
const KEY_CACHE_LIMIT: &str = "cacheLimitMb";

impl Settings {
    /// Reads settings from the text of a settings file.
    ///
    /// Whatever is readable is kept: a field that is missing or of the wrong kind takes its
    /// default, and only text that is not a JSON object at all gives the defaults throughout.
    pub fn from_json(text: &str) -> Loaded {
        // Some editors, Notepad among them, save a byte order mark that JSON does not allow.
        let text = text.trim_start_matches('\u{feff}');
        let Ok(Value::Object(mut fields)) = serde_json::from_str::<Value>(text) else {
            return Loaded {
                settings: Settings::default(),
                warnings: vec!["The settings are not a JSON object; using the defaults.".into()],
                unreadable: true,
            };
        };
        let mut warnings = Vec::new();

        let version = match fields.get(KEY_VERSION) {
            None => 0,
            Some(value) => value.as_u64().unwrap_or_else(|| {
                warnings.push(format!(
                    "`{KEY_VERSION}` is {}, not a whole number; reading the settings as the \
                     oldest format.",
                    quoted(value)
                ));
                0
            }),
        };
        if version > u64::from(SETTINGS_VERSION) {
            warnings.push(format!(
                "The settings were written by a newer version of the app (format {version}, \
                 this app knows {SETTINGS_VERSION}); reading what this app knows."
            ));
        }
        // A newer version has no migrations to run: `skip` leaves none.
        for migrate in MIGRATIONS
            .iter()
            .skip(version.try_into().unwrap_or(usize::MAX))
        {
            migrate(&mut fields);
        }

        // A value in the file is held to the same rules as one the UI sends, so the rest of the
        // app can rely on them whichever way the settings came in.
        // Its warnings do not say what the value is: it may be a folder, which usually holds the
        // account name, and warnings go to the log.
        let mut text_field = |key: &str, check: &dyn Fn(&str) -> Checked| match fields.get(key) {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) => check(text).unwrap_or_else(|_| {
                warnings.push(format!("`{key}` cannot be used; using the default."));
                None
            }),
            Some(_) => {
                warnings.push(format!("`{key}` is not text; using the default."));
                None
            }
        };
        let ffmpeg_dir = text_field(KEY_FFMPEG_DIR, &ffmpeg_folder);
        let output_dir = text_field(KEY_OUTPUT_DIR, &output_folder);
        let preferred_video_encoder = text_field(KEY_ENCODER, &encoder_name);

        let cache_limit_mb = match fields.get(KEY_CACHE_LIMIT) {
            None => DEFAULT_CACHE_LIMIT_MB,
            Some(value) => value
                .as_u64()
                .filter(|megabytes| cache_limit_is_valid(*megabytes))
                .unwrap_or_else(|| {
                    warnings.push(format!(
                        "`{KEY_CACHE_LIMIT}` is {}, not a whole number from \
                         {MIN_CACHE_LIMIT_MB} to {MAX_CACHE_LIMIT_MB}; using the default.",
                        quoted(value)
                    ));
                    DEFAULT_CACHE_LIMIT_MB
                }),
        };

        Loaded {
            settings: Settings {
                version: SETTINGS_VERSION,
                ffmpeg_dir,
                output_dir,
                preferred_video_encoder,
                cache_limit_mb,
            },
            warnings,
            unreadable: false,
        }
    }

    /// The text of the settings file for these settings.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("settings hold only text and numbers")
    }

    /// Checks settings that come from outside, and tidies them.
    ///
    /// Text is trimmed and empty text means "not set". The version is always the current one,
    /// whatever was sent. The error names the field and says what is wrong with it.
    pub fn validated(self) -> Result<Settings, CoreError> {
        let checked = |value: Option<String>, check: &dyn Fn(&str) -> Checked| {
            value
                .as_deref()
                .map_or(Ok(None), check)
                .map_err(CoreError::InvalidArgument)
        };
        let ffmpeg_dir = checked(self.ffmpeg_dir, &ffmpeg_folder)?;
        let output_dir = checked(self.output_dir, &output_folder)?;
        let preferred_video_encoder = checked(self.preferred_video_encoder, &encoder_name)?;

        if !cache_limit_is_valid(self.cache_limit_mb) {
            return Err(CoreError::InvalidArgument(format!(
                "The cache limit of {} MB is out of range: it must be between \
                 {MIN_CACHE_LIMIT_MB} and {MAX_CACHE_LIMIT_MB} MB.",
                self.cache_limit_mb
            )));
        }

        Ok(Settings {
            version: SETTINGS_VERSION,
            ffmpeg_dir,
            output_dir,
            preferred_video_encoder,
            cache_limit_mb: self.cache_limit_mb,
        })
    }
}

fn cache_limit_is_valid(megabytes: u64) -> bool {
    (MIN_CACHE_LIMIT_MB..=MAX_CACHE_LIMIT_MB).contains(&megabytes)
}

/// `text` without surrounding white space, or nothing if that leaves nothing.
fn non_empty(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// `value` as a message shows it: in full when short, otherwise its beginning.
fn quoted(value: impl Display) -> String {
    let text = value.to_string();
    match text.char_indices().nth(MAX_QUOTED_CHARS) {
        Some((cut, _)) => format!("{}…", &text[..cut]),
        None => text,
    }
}

/// A text setting after its check: the tidied value, `None` for "not set", or a sentence that
/// names the setting and says what is wrong with it.
type Checked = Result<Option<String>, String>;

fn ffmpeg_folder(text: &str) -> Checked {
    folder("FFmpeg folder", text, true)
}

fn output_folder(text: &str) -> Checked {
    // Exporting to a network share is an ordinary wish.
    folder("output folder", text, false)
}

/// Checks a folder setting; `field` is what the message calls it.
fn folder(field: &str, text: &str, local_drive_only: bool) -> Checked {
    let Some(folder) = non_empty(text) else {
        return Ok(None);
    };
    let refuse = |problem: &str| {
        Err(format!(
            "The {field} \"{}\" {problem}. Choose the folder again.",
            quoted(&folder)
        ))
    };
    if folder.len() > MAX_FOLDER_BYTES {
        return refuse("is too long to be a path");
    }
    let path = Path::new(&folder);
    // A relative path would mean a different folder depending on where the app was started.
    if !path.is_absolute() {
        return refuse("is not a full path");
    }
    // Windows only (elsewhere a path has no prefix): `\\server\share` and device paths such as
    // `\\.\pipe` are absolute too. The app starts programs from the FFmpeg folder, and a path
    // like that lets whoever can set it name any server on the network to fetch them from. So
    // that folder has to be on a drive letter (`C:\…`, or its long form `\\?\C:\…`). A share the
    // user mapped to a drive letter passes: mapping it was their decision.
    if let (true, Some(Component::Prefix(prefix))) = (local_drive_only, path.components().next()) {
        if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) {
            return refuse("is not on a drive of this computer");
        }
    }
    Ok(Some(folder))
}

/// Checks the name of an FFmpeg encoder. The name ends up in an FFmpeg argument list, so it may
/// hold only what encoder names consist of, and must not read as an option.
fn encoder_name(text: &str) -> Checked {
    let Some(name) = non_empty(text) else {
        return Ok(None);
    };
    let is_encoder_name = name.chars().count() <= MAX_ENCODER_CHARS
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if !is_encoder_name {
        return Err(format!(
            "The video encoder \"{}\" is not an encoder name: at most {MAX_ENCODER_CHARS} \
             letters, digits, _ and -, starting with a letter or digit.",
            quoted(&name)
        ));
    }
    Ok(Some(name))
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check:
    //! 1. The limits and the version are pinned: `SETTINGS_VERSION`, `DEFAULT_CACHE_LIMIT_MB`,
    //!    `MIN_CACHE_LIMIT_MB`, `MAX_CACHE_LIMIT_MB`.
    //! 2. Defaults are version 1, no folders, no encoder, the default cache limit: every field of
    //!    `Settings::default()`.
    //! 3. `to_json` writes camelCase keys with `null` for unset values, pretty-printed: JSON value,
    //!    number of lines.
    //! 4. `to_json` then `from_json` gives back any validated settings: `settings`, `warnings`,
    //!    `unreadable`.
    //! 5. Complete valid JSON is read as is: `settings`, `warnings`, `unreadable`.
    //! 6. Text that is not a JSON object gives the defaults and one warning: `settings`, number of
    //!    `warnings`, `unreadable`.
    //! 7. A field of the wrong type falls back to its default and the others are kept: `settings`,
    //!    the one warning names the JSON key, `unreadable`.
    //! 8. A missing field takes its default without a warning: `settings`, `warnings`.
    //! 9. A cache limit outside the allowed range falls back to the default: `settings`, the one
    //!    warning names `cacheLimitMb`; the limits themselves are accepted without a warning.
    //! 10. Unknown keys are ignored without a warning: `settings`, `warnings`.
    //! 11. Empty strings for the folders and the encoder mean "not set": `settings`, `unreadable`.
    //! 12. A file from before versions existed is migrated: `settings` (fields kept, version 1),
    //!     `warnings`, `unreadable`.
    //! 13. A file from a newer app version is still read: `settings` (version 1), the one warning
    //!     says "newer".
    //! 14. A `version` of the wrong type is treated as missing: `settings`, the one warning names
    //!     `version`.
    //! 15. `validated` sets the current version whatever was sent: `version` of the result.
    //! 16. `validated` trims strings and turns empty ones into `None`: the three string fields.
    //! 17. `validated` rejects relative folders, naming the field and the value:
    //!     `CoreError::InvalidArgument` and its message.
    //! 18. `validated` rejects a cache limit outside the range, naming both limits: the message;
    //!     the limits themselves are accepted.
    //! 19. `validated` accepts FFmpeg encoder names and rejects anything with other characters:
    //!     `preferred_video_encoder` of the result, `CoreError::InvalidArgument`.
    //! 20. A file value is held to the same rules as an update (relative or over-long folder,
    //!     encoder with other characters, starting with `-` or too long): `settings`, the one
    //!     warning names the key, `unreadable`.
    //! 21. A warning quotes at most a short piece of a bad value: length of the warning.
    //! 22. A file saved with a byte order mark is read: `settings`, `warnings`, `unreadable`.
    //! 23. `validated` rejects an encoder that reads as an option or is too long:
    //!     `CoreError::InvalidArgument`.
    //! 24. `validated` rejects a folder longer than any path, without repeating all of it: the
    //!     message names the field, its length.
    //! 25. (Windows) `validated` rejects UNC and device paths and accepts drive paths, plain and
    //!     `\\?\`: `CoreError::InvalidArgument`, `ffmpeg_dir` of the result.
    //! 26. A refused value with multi-byte text is cut on a character after 100 characters, and
    //!     one of exactly 100 is not cut: the quoted value in the message, presence of `…`.
    //! 27. A warning cuts a multi-byte JSON value the same way: the quoted value in the warning.
    //! 28. A folder of exactly `MAX_FOLDER_BYTES` is accepted, one byte more is refused, and the
    //!     length counts bytes, not characters: `output_dir` of the result, the message.
    //! 29. An encoder name of exactly `MAX_ENCODER_CHARS` is accepted: `preferred_video_encoder`.
    //! 30. An explicit `"version": 0` is the oldest format and earns no warning: `settings`,
    //!     `warnings`, `unreadable`.
    //! 31. A `version` of -1, 1.5 or beyond `u64` keeps the fields with one warning naming
    //!     `version`: `settings`, `warnings`, `unreadable`.
    //! 32. A `version` of `u64::MAX` is read as a newer file: `settings`, the one warning says
    //!     "newer".
    //! 33. Text values from a file are trimmed: `settings`, `warnings`.
    //! 34. A folder from the file is not repeated in a warning (issue #113): the one warning
    //!     names the field and not the value.

    use super::*;
    use serde_json::json;

    /// An absolute path that is absolute on every OS.
    fn abs(name: &str) -> String {
        std::env::temp_dir()
            .join(name)
            .to_string_lossy()
            .into_owned()
    }

    /// Settings with every field set to a non-default value.
    fn full() -> Settings {
        Settings {
            version: SETTINGS_VERSION,
            ffmpeg_dir: Some(abs("ffmpeg-bin")),
            output_dir: Some(abs("Exports")),
            preferred_video_encoder: Some("libx264".to_string()),
            cache_limit_mb: 4096,
        }
    }

    /// `full()` as the settings file stores it.
    fn full_json() -> Value {
        json!({
            "version": 1,
            "ffmpegDir": abs("ffmpeg-bin"),
            "outputDir": abs("Exports"),
            "preferredVideoEncoder": "libx264",
            "cacheLimitMb": 4096,
        })
    }

    /// The message of an `InvalidArgument`, or a panic naming what came instead.
    fn invalid_argument_message(result: Result<Settings, CoreError>, input: &str) -> String {
        match result {
            Err(CoreError::InvalidArgument(message)) => message,
            other => panic!("{input}: expected InvalidArgument, got {other:?}"),
        }
    }

    #[test]
    fn a_file_is_held_to_the_same_rules_as_an_update() {
        // What `validated` refuses must not come in through a hand-edited file either.
        let long_folder = abs(&"d".repeat(MAX_FOLDER_BYTES));
        for (key, value) in [
            ("ffmpegDir", json!("bin")),
            ("outputDir", json!("./out")),
            ("ffmpegDir", json!(long_folder)),
            ("preferredVideoEncoder", json!("h264;rm")),
            ("preferredVideoEncoder", json!("-y")),
            (
                "preferredVideoEncoder",
                json!("x".repeat(MAX_ENCODER_CHARS + 1)),
            ),
        ] {
            let mut file = full_json();
            file[key] = value.clone();
            let mut expected = full();
            match key {
                "ffmpegDir" => expected.ffmpeg_dir = None,
                "outputDir" => expected.output_dir = None,
                _ => expected.preferred_video_encoder = None,
            }

            let loaded = Settings::from_json(&file.to_string());

            assert_eq!(loaded.settings, expected, "{key}: {value}");
            assert_eq!(loaded.warnings.len(), 1, "{key}: {:?}", loaded.warnings);
            assert!(loaded.warnings[0].contains(key), "{:?}", loaded.warnings);
            assert!(!loaded.unreadable, "{key}: {value}");
        }
    }

    #[test]
    fn a_warning_quotes_at_most_a_short_piece_of_a_bad_value() {
        let file = json!({ "version": 1, "cacheLimitMb": "9".repeat(100_000) });

        let loaded = Settings::from_json(&file.to_string());

        assert_eq!(loaded.warnings.len(), 1, "{:?}", loaded.warnings);
        assert!(
            loaded.warnings[0].len() < 500,
            "{}",
            loaded.warnings[0].len()
        );
    }

    #[test]
    fn a_file_saved_with_a_byte_order_mark_is_read() {
        // Notepad on Windows writes one in front of the text.
        let loaded = Settings::from_json(&format!("\u{feff}{}", full_json()));

        assert_eq!(loaded.settings, full());
        assert_eq!(loaded.warnings, Vec::<String>::new());
        assert!(!loaded.unreadable);
    }

    #[test]
    fn validated_rejects_an_encoder_that_reads_as_an_option_or_is_too_long() {
        for encoder in [
            "-y",
            "-",
            "--help",
            "_x264",
            &"x".repeat(MAX_ENCODER_CHARS + 1),
        ] {
            let settings = Settings {
                preferred_video_encoder: Some(encoder.to_string()),
                ..Settings::default()
            };

            invalid_argument_message(settings.validated(), encoder);
        }
    }

    #[test]
    fn validated_rejects_a_folder_longer_than_any_path() {
        let folder = abs(&"d".repeat(MAX_FOLDER_BYTES));
        let settings = Settings {
            output_dir: Some(folder.clone()),
            ..Settings::default()
        };

        let message = invalid_argument_message(settings.validated(), "a very long folder");

        assert!(
            message.to_lowercase().contains("output folder"),
            "{message}"
        );
        assert!(message.len() < 500, "the message repeats the whole value");
    }

    #[cfg(windows)]
    #[test]
    fn validated_rejects_folders_on_other_computers_and_device_paths() {
        // Looking into such a folder already contacts the other computer.
        for folder in [
            r"\\server\share\ffmpeg",
            r"\\?\UNC\server\share\ffmpeg",
            r"\\.\pipe\ffmpeg",
            r"\\?\GLOBALROOT\Device\ffmpeg",
        ] {
            let settings = Settings {
                ffmpeg_dir: Some(folder.to_string()),
                ..Settings::default()
            };

            invalid_argument_message(settings.validated(), folder);
        }
    }

    #[cfg(windows)]
    #[test]
    fn validated_accepts_an_output_folder_on_a_network_share() {
        let settings = Settings {
            output_dir: Some(r"\\nas\videos\exports".to_string()),
            ..Settings::default()
        };

        assert_eq!(
            settings.validated().map(|settings| settings.output_dir),
            Ok(Some(r"\\nas\videos\exports".to_string()))
        );
    }

    #[cfg(windows)]
    #[test]
    fn validated_accepts_folders_on_a_drive() {
        for folder in [r"C:\Tools\ffmpeg", r"\\?\C:\Tools\ffmpeg"] {
            let settings = Settings {
                ffmpeg_dir: Some(folder.to_string()),
                ..Settings::default()
            };

            assert_eq!(
                settings.validated().map(|settings| settings.ffmpeg_dir),
                Ok(Some(folder.to_string())),
                "{folder}"
            );
        }
    }

    #[test]
    fn version_and_cache_limits_are_pinned() {
        assert_eq!(SETTINGS_VERSION, 1);
        assert_eq!(DEFAULT_CACHE_LIMIT_MB, 2048);
        assert_eq!(MIN_CACHE_LIMIT_MB, 100);
        assert_eq!(MAX_CACHE_LIMIT_MB, 1_000_000);
    }

    #[test]
    fn defaults_have_no_folders_no_encoder_and_the_default_cache_limit() {
        assert_eq!(
            Settings::default(),
            Settings {
                version: 1,
                ffmpeg_dir: None,
                output_dir: None,
                preferred_video_encoder: None,
                cache_limit_mb: DEFAULT_CACHE_LIMIT_MB,
            }
        );
    }

    #[test]
    fn to_json_writes_camel_case_keys_and_null_for_unset_values() {
        let text = Settings::default().to_json();

        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            value,
            json!({
                "version": 1,
                "ffmpegDir": null,
                "outputDir": null,
                "preferredVideoEncoder": null,
                "cacheLimitMb": 2048,
            }),
            "{text}"
        );
        assert!(text.lines().count() > 1, "not pretty-printed: {text}");
    }

    #[test]
    fn to_json_writes_set_values_as_strings_and_numbers() {
        let text = full().to_json();

        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value, full_json(), "{text}");
    }

    #[test]
    fn to_json_then_from_json_gives_back_the_same_settings() {
        let samples = [
            Settings::default(),
            full(),
            Settings {
                cache_limit_mb: MIN_CACHE_LIMIT_MB,
                ..full()
            },
            Settings {
                cache_limit_mb: MAX_CACHE_LIMIT_MB,
                preferred_video_encoder: Some("h264_videotoolbox".to_string()),
                ..Settings::default()
            },
            Settings {
                output_dir: Some(abs("Vidéos 日本 \"quoted\"")),
                ..Settings::default()
            },
        ];
        for settings in samples {
            let text = settings.to_json();

            let loaded = Settings::from_json(&text);

            assert_eq!(loaded.settings, settings, "{text}");
            assert_eq!(loaded.warnings, Vec::<String>::new(), "{text}");
            assert!(!loaded.unreadable, "{text}");
        }
    }

    #[test]
    fn complete_valid_json_is_read_as_is() {
        let text = full_json().to_string();

        let loaded = Settings::from_json(&text);

        assert_eq!(
            loaded,
            Loaded {
                settings: full(),
                warnings: vec![],
                unreadable: false,
            }
        );
    }

    #[test]
    fn text_that_is_not_a_json_object_gives_the_defaults_and_one_warning() {
        for text in [
            "",
            "{",
            "{ not json",
            "[]",
            "null",
            "42",
            "\"settings\"",
            "true",
        ] {
            let loaded = Settings::from_json(text);

            assert_eq!(loaded.settings, Settings::default(), "{text:?}");
            assert_eq!(loaded.warnings.len(), 1, "{text:?}: {:?}", loaded.warnings);
            assert!(loaded.unreadable, "{text:?}");
        }
    }

    #[test]
    fn a_field_of_the_wrong_type_falls_back_to_its_default_and_the_rest_is_kept() {
        let cases = [
            ("ffmpegDir", json!(5)),
            ("outputDir", json!(true)),
            ("preferredVideoEncoder", json!(["libx264"])),
            ("cacheLimitMb", json!("big")),
            ("cacheLimitMb", json!({ "mb": 4096 })),
        ];
        for (key, bad) in cases {
            let mut value = full_json();
            value[key] = bad;
            let text = value.to_string();
            let mut expected = full();
            match key {
                "ffmpegDir" => expected.ffmpeg_dir = None,
                "outputDir" => expected.output_dir = None,
                "preferredVideoEncoder" => expected.preferred_video_encoder = None,
                "cacheLimitMb" => expected.cache_limit_mb = DEFAULT_CACHE_LIMIT_MB,
                _ => unreachable!("{key}"),
            }

            let loaded = Settings::from_json(&text);

            assert_eq!(loaded.settings, expected, "{text}");
            assert_eq!(loaded.warnings.len(), 1, "{text}: {:?}", loaded.warnings);
            assert!(
                loaded.warnings[0].contains(key),
                "{text}: warning does not name {key}: {:?}",
                loaded.warnings
            );
            assert!(!loaded.unreadable, "{text}");
        }
    }

    #[test]
    fn a_missing_field_takes_its_default_without_a_warning() {
        let cases = [
            (json!({}), Settings::default()),
            (json!({ "version": 1 }), Settings::default()),
            (
                json!({ "version": 1, "outputDir": abs("Exports") }),
                Settings {
                    output_dir: Some(abs("Exports")),
                    ..Settings::default()
                },
            ),
            (
                json!({ "version": 1, "cacheLimitMb": 500 }),
                Settings {
                    cache_limit_mb: 500,
                    ..Settings::default()
                },
            ),
        ];
        for (value, expected) in cases {
            let text = value.to_string();

            let loaded = Settings::from_json(&text);

            assert_eq!(loaded.settings, expected, "{text}");
            assert_eq!(loaded.warnings, Vec::<String>::new(), "{text}");
            assert!(!loaded.unreadable, "{text}");
        }
    }

    #[test]
    fn a_cache_limit_outside_the_range_falls_back_to_the_default() {
        let output_dir = serde_json::to_string(&abs("Exports")).unwrap();
        for raw in ["0", "99", "1000001", "-1", "1.5"] {
            let text = format!(r#"{{"version":1,"outputDir":{output_dir},"cacheLimitMb":{raw}}}"#);

            let loaded = Settings::from_json(&text);

            assert_eq!(
                loaded.settings,
                Settings {
                    output_dir: Some(abs("Exports")),
                    ..Settings::default()
                },
                "{text}"
            );
            assert_eq!(loaded.warnings.len(), 1, "{text}: {:?}", loaded.warnings);
            assert!(
                loaded.warnings[0].contains("cacheLimitMb"),
                "{text}: {:?}",
                loaded.warnings
            );
            assert!(!loaded.unreadable, "{text}");
        }
    }

    #[test]
    fn the_cache_limits_themselves_are_read_without_a_warning() {
        for limit in [MIN_CACHE_LIMIT_MB, MAX_CACHE_LIMIT_MB] {
            let text = json!({ "version": 1, "cacheLimitMb": limit }).to_string();

            let loaded = Settings::from_json(&text);

            assert_eq!(loaded.settings.cache_limit_mb, limit, "{text}");
            assert_eq!(loaded.warnings, Vec::<String>::new(), "{text}");
        }
    }

    #[test]
    fn unknown_keys_are_ignored_without_a_warning() {
        let mut value = full_json();
        value["theme"] = json!("dark");
        value["window"] = json!({ "width": 800 });
        let text = value.to_string();

        let loaded = Settings::from_json(&text);

        assert_eq!(loaded.settings, full(), "{text}");
        assert_eq!(loaded.warnings, Vec::<String>::new(), "{text}");
        assert!(!loaded.unreadable, "{text}");
    }

    #[test]
    fn empty_strings_for_folders_and_encoder_mean_not_set() {
        // Whether an empty string also earns a warning is left open by the spec.
        let text = json!({
            "version": 1,
            "ffmpegDir": "",
            "outputDir": "",
            "preferredVideoEncoder": "",
            "cacheLimitMb": 4096,
        })
        .to_string();

        let loaded = Settings::from_json(&text);

        assert_eq!(
            loaded.settings,
            Settings {
                cache_limit_mb: 4096,
                ..Settings::default()
            },
            "{text}"
        );
        assert!(!loaded.unreadable, "{text}");
    }

    #[test]
    fn a_file_from_before_versions_existed_is_migrated_with_its_fields() {
        let mut value = full_json();
        value.as_object_mut().unwrap().remove("version");
        let text = value.to_string();

        let loaded = Settings::from_json(&text);

        assert_eq!(loaded.settings, full(), "{text}");
        assert_eq!(loaded.settings.version, 1, "{text}");
        assert_eq!(loaded.warnings, Vec::<String>::new(), "{text}");
        assert!(!loaded.unreadable, "{text}");
    }

    #[test]
    fn a_file_from_a_newer_version_is_read_with_a_warning() {
        let mut value = full_json();
        value["version"] = json!(2);
        value["somethingNew"] = json!(true);
        let text = value.to_string();

        let loaded = Settings::from_json(&text);

        assert_eq!(loaded.settings, full(), "{text}");
        assert_eq!(loaded.settings.version, SETTINGS_VERSION, "{text}");
        assert_eq!(loaded.warnings.len(), 1, "{text}: {:?}", loaded.warnings);
        assert!(
            loaded.warnings[0].to_lowercase().contains("newer"),
            "{text}: {:?}",
            loaded.warnings
        );
        assert!(!loaded.unreadable, "{text}");
    }

    #[test]
    fn a_version_of_the_wrong_type_is_treated_as_missing_with_a_warning() {
        let mut value = full_json();
        value["version"] = json!("one");
        let text = value.to_string();

        let loaded = Settings::from_json(&text);

        assert_eq!(loaded.settings, full(), "{text}");
        assert_eq!(loaded.warnings.len(), 1, "{text}: {:?}", loaded.warnings);
        assert!(
            loaded.warnings[0].contains("version"),
            "{text}: {:?}",
            loaded.warnings
        );
        assert!(!loaded.unreadable, "{text}");
    }

    #[test]
    fn validated_sets_the_current_version_whatever_was_sent() {
        for sent in [0, 1, 2, 7, u32::MAX] {
            let settings = Settings {
                version: sent,
                ..full()
            };

            let checked = settings.validated().unwrap();

            assert_eq!(checked, full(), "version {sent}");
        }
    }

    #[test]
    fn validated_trims_strings_and_turns_empty_ones_into_none() {
        let padded = Settings {
            version: 1,
            ffmpeg_dir: Some(format!("  {}\t", abs("ffmpeg-bin"))),
            output_dir: Some(format!("\n{} ", abs("Exports"))),
            preferred_video_encoder: Some(" libx264 ".to_string()),
            cache_limit_mb: 4096,
        };
        assert_eq!(padded.validated().unwrap(), full());

        for blank in ["", "   ", "\t\n"] {
            let settings = Settings {
                ffmpeg_dir: Some(blank.to_string()),
                output_dir: Some(blank.to_string()),
                preferred_video_encoder: Some(blank.to_string()),
                ..full()
            };

            let checked = settings.validated().unwrap();

            assert_eq!(
                checked,
                Settings {
                    cache_limit_mb: 4096,
                    ..Settings::default()
                },
                "{blank:?}"
            );
        }
    }

    #[test]
    fn validated_rejects_a_relative_ffmpeg_folder_naming_field_and_value() {
        for relative in ["videos", "./out"] {
            let settings = Settings {
                ffmpeg_dir: Some(relative.to_string()),
                ..full()
            };

            let message = invalid_argument_message(settings.validated(), relative);

            assert!(
                message.to_lowercase().contains("ffmpeg folder"),
                "{relative}: {message}"
            );
            assert!(message.contains(relative), "{relative}: {message}");
        }
    }

    #[test]
    fn validated_rejects_a_relative_output_folder_naming_field_and_value() {
        for relative in ["videos", "./out"] {
            let settings = Settings {
                output_dir: Some(relative.to_string()),
                ..full()
            };

            let message = invalid_argument_message(settings.validated(), relative);

            assert!(
                message.to_lowercase().contains("output folder"),
                "{relative}: {message}"
            );
            assert!(message.contains(relative), "{relative}: {message}");
        }
    }

    #[test]
    fn validated_rejects_a_cache_limit_outside_the_range_naming_both_limits() {
        for limit in [0, 99, 1_000_001, u64::MAX] {
            let settings = Settings {
                cache_limit_mb: limit,
                ..full()
            };

            let message = invalid_argument_message(settings.validated(), &limit.to_string());

            assert!(message.contains("100"), "{limit}: {message}");
            assert!(message.contains("1000000"), "{limit}: {message}");
        }
    }

    #[test]
    fn validated_accepts_the_cache_limits_themselves() {
        for limit in [MIN_CACHE_LIMIT_MB, MAX_CACHE_LIMIT_MB] {
            let settings = Settings {
                cache_limit_mb: limit,
                ..full()
            };

            let checked = settings.validated();

            assert_eq!(checked.map(|s| s.cache_limit_mb), Ok(limit), "{limit}");
        }
    }

    #[test]
    fn validated_accepts_ffmpeg_encoder_names() {
        for name in [
            "libx264",
            "h264_videotoolbox",
            "hevc_nvenc",
            "libsvtav1",
            "h264-v4l2m2m",
        ] {
            let settings = Settings {
                preferred_video_encoder: Some(name.to_string()),
                ..full()
            };

            let checked = settings.validated();

            assert_eq!(
                checked.map(|s| s.preferred_video_encoder),
                Ok(Some(name.to_string())),
                "{name}"
            );
        }
    }

    #[test]
    fn validated_rejects_encoder_names_with_other_characters() {
        for name in ["lib x264", "h264;rm", "libx264\n-y", "a/b", "ä264", "x.264"] {
            let settings = Settings {
                preferred_video_encoder: Some(name.to_string()),
                ..full()
            };

            invalid_argument_message(settings.validated(), name);
        }
    }

    #[test]
    fn a_refused_value_with_multi_byte_text_is_cut_after_100_characters() {
        // A byte-based cut inside "日" would panic; exactly 100 characters stay whole.
        for (relative, quoted_as) in [
            ("日".repeat(100), format!("\"{}\"", "日".repeat(100))),
            ("日".repeat(101), format!("\"{}…\"", "日".repeat(100))),
            ("日本".repeat(500), format!("\"{}…\"", "日本".repeat(50))),
        ] {
            let settings = Settings {
                ffmpeg_dir: Some(relative.clone()),
                ..Settings::default()
            };

            let message = invalid_argument_message(settings.validated(), &relative);

            assert!(message.contains(&quoted_as), "{message}");
            assert_eq!(message.contains('…'), quoted_as.contains('…'), "{message}");
        }
    }

    #[test]
    fn no_warning_repeats_a_folder_from_the_file() {
        // Warnings go to the log, and a folder usually holds the account name.
        for key in ["ffmpegDir", "outputDir"] {
            for bad in [json!("alice/Videos"), json!(["/Users/alice/Videos"])] {
                let mut file = full_json();
                file[key] = bad;

                let loaded = Settings::from_json(&file.to_string());

                assert_eq!(loaded.warnings.len(), 1, "{:?}", loaded.warnings);
                let warning = &loaded.warnings[0];
                assert!(warning.contains(key), "{warning}");
                assert!(!warning.contains("alice"), "{warning}");
            }
        }
    }

    #[test]
    fn a_warning_cuts_a_multi_byte_value_after_100_characters() {
        // The JSON form is quoted: its opening `"` is the first of the 100 characters.
        let file = json!({ "version": 1, "cacheLimitMb": "€".repeat(300) });

        let loaded = Settings::from_json(&file.to_string());

        assert_eq!(loaded.warnings.len(), 1, "{:?}", loaded.warnings);
        assert!(
            loaded.warnings[0].contains(&format!("is \"{}…,", "€".repeat(99))),
            "{}",
            loaded.warnings[0]
        );
        assert!(!loaded.warnings[0].contains(&"€".repeat(100)));
    }

    #[test]
    fn validated_accepts_a_folder_of_exactly_the_longest_length_and_refuses_one_byte_more() {
        let base = abs("d");
        let longest = format!("{base}{}", "d".repeat(MAX_FOLDER_BYTES - base.len()));
        assert_eq!(longest.len(), MAX_FOLDER_BYTES);

        let accepted = Settings {
            output_dir: Some(longest.clone()),
            ..Settings::default()
        }
        .validated();
        let refused = Settings {
            output_dir: Some(format!("{longest}d")),
            ..Settings::default()
        }
        .validated();

        assert_eq!(accepted.map(|s| s.output_dir), Ok(Some(longest)));
        invalid_argument_message(refused, "one byte too long");
    }

    #[test]
    fn validated_counts_the_folder_length_in_bytes_not_characters() {
        // Fewer than MAX_FOLDER_BYTES characters, but more bytes: "é" takes two.
        let folder = abs(&"é".repeat(MAX_FOLDER_BYTES / 2));
        assert!(folder.chars().count() < MAX_FOLDER_BYTES);
        assert!(folder.len() > MAX_FOLDER_BYTES);
        let settings = Settings {
            ffmpeg_dir: Some(folder),
            ..Settings::default()
        };

        let message = invalid_argument_message(settings.validated(), "two-byte folder");

        assert!(message.contains("too long"), "{message}");
    }

    #[test]
    fn validated_accepts_an_encoder_name_of_exactly_the_longest_length() {
        let name = "x".repeat(MAX_ENCODER_CHARS);
        let settings = Settings {
            preferred_video_encoder: Some(name.clone()),
            ..Settings::default()
        };

        assert_eq!(
            settings.validated().map(|s| s.preferred_video_encoder),
            Ok(Some(name))
        );
    }

    #[test]
    fn an_explicit_version_0_is_read_as_the_oldest_format_without_a_warning() {
        let mut value = full_json();
        value["version"] = json!(0);
        let text = value.to_string();

        let loaded = Settings::from_json(&text);

        assert_eq!(loaded.settings, full(), "{text}");
        assert_eq!(loaded.warnings, Vec::<String>::new(), "{text}");
        assert!(!loaded.unreadable, "{text}");
    }

    #[test]
    fn a_version_that_is_not_a_whole_number_keeps_the_fields_with_one_warning() {
        let mut value = full_json();
        value.as_object_mut().unwrap().remove("version");
        let rest = value.to_string();
        // The last one is u64::MAX + 1, which JSON reads as a float.
        for raw in ["-1", "1.5", "18446744073709551616"] {
            let text = format!(r#"{{"version":{raw},{}"#, &rest[1..]);

            let loaded = Settings::from_json(&text);

            assert_eq!(loaded.settings, full(), "{text}");
            assert_eq!(loaded.warnings.len(), 1, "{text}: {:?}", loaded.warnings);
            assert!(
                loaded.warnings[0].contains("version"),
                "{:?}",
                loaded.warnings
            );
            assert!(!loaded.unreadable, "{text}");
        }
    }

    #[test]
    fn the_largest_version_number_is_read_as_a_newer_file() {
        let mut value = full_json();
        value["version"] = json!(u64::MAX);
        let text = value.to_string();

        let loaded = Settings::from_json(&text);

        assert_eq!(loaded.settings, full(), "{text}");
        assert_eq!(loaded.warnings.len(), 1, "{text}: {:?}", loaded.warnings);
        assert!(
            loaded.warnings[0].to_lowercase().contains("newer"),
            "{:?}",
            loaded.warnings
        );
    }

    #[test]
    fn text_values_from_a_file_are_trimmed() {
        let text = json!({
            "version": 1,
            "ffmpegDir": format!("  {}\t", abs("ffmpeg-bin")),
            "outputDir": format!("\n{} ", abs("Exports")),
            "preferredVideoEncoder": " libx264 ",
            "cacheLimitMb": 4096,
        })
        .to_string();

        let loaded = Settings::from_json(&text);

        assert_eq!(loaded.settings, full(), "{text}");
        assert_eq!(loaded.warnings, Vec::<String>::new(), "{text}");
    }
}
