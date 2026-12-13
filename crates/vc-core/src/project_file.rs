//! The `.vcproj` file: a [`Project`] as versioned JSON (ADR 0006).
//!
//! The shell reads and writes the file and the metadata of the source; this module only turns
//! text into a project and back, and says whether the source is still the file the project was
//! made from.

use std::path::PathBuf;

use serde_json::{Map, Value};

use crate::error::CoreError;
use crate::project::{Project, SourceRef};

/// The version of the project format. Raise it when a field changes its meaning or its name, and
/// add the step that carries old files over to `MIGRATIONS`.
pub const PROJECT_VERSION: u32 = 1;

/// The extension of project files, without the dot.
pub const EXTENSION: &str = "vcproj";

/// A project read from a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Loaded {
    pub project: Project,
    /// One sentence per thing the user should know, such as a file from a newer app.
    pub warnings: Vec<String>,
}

/// Whether the source of a project is the file it was made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceState {
    /// Same size and modification time.
    Same,
    /// There is a file at the path, but it was replaced or edited.
    Changed,
    /// Nothing is at the path any more.
    Missing,
}

/// The text of the project file for `project`.
pub fn to_json(project: &Project) -> String {
    let mut fields = match serde_json::to_value(project) {
        Ok(Value::Object(fields)) => fields,
        _ => unreachable!("a project serialises as an object"),
    };
    fields.insert(KEY_VERSION.to_owned(), Value::from(PROJECT_VERSION));
    serde_json::to_string_pretty(&fields).expect("a project holds only text and numbers")
}

/// `MIGRATIONS[n]` turns a file of version `n` into one of version `n + 1`.
///
/// Version 0 is a file without a `version` field. Its fields have the names and meanings of
/// version 1, so there is nothing to change.
const MIGRATIONS: [fn(&mut Map<String, Value>); PROJECT_VERSION as usize] = [|_fields| {}];

const KEY_VERSION: &str = "version";

/// Reads a project from the text of a project file.
///
/// Older formats are carried over; a file from a newer app is read as far as this app
/// understands it, with a warning. Fails with [`CoreError::InvalidArgument`] for text that is not
/// a project, or one whose edits are damaged.
pub fn from_json(text: &str) -> Result<Loaded, CoreError> {
    let refused = |why: String| Err(CoreError::InvalidArgument(why));
    // Some editors, Notepad among them, save a byte order mark that JSON does not allow.
    let text = text.trim_start_matches('\u{feff}');
    let Ok(Value::Object(mut fields)) = serde_json::from_str::<Value>(text) else {
        return refused("This is not a project file.".to_owned());
    };
    let version = match fields.remove(KEY_VERSION) {
        None => 0,
        Some(value) => match value.as_u64() {
            Some(version) => version,
            None => {
                return refused(format!(
                    "The project file has the format version {value}, which is not a version."
                ))
            }
        },
    };
    let mut warnings = Vec::new();
    if version > u64::from(PROJECT_VERSION) {
        warnings.push(format!(
            "The project was saved by a newer version of the app (format {version}, this app \
             knows {PROJECT_VERSION}); what this app does not know of it is left out."
        ));
    }
    // A newer version has no migrations to run: `skip` leaves none.
    for migrate in MIGRATIONS
        .iter()
        .skip(version.try_into().unwrap_or(usize::MAX))
    {
        migrate(&mut fields);
    }
    match serde_json::from_value::<Project>(Value::Object(fields)) {
        Ok(project) => Ok(Loaded { project, warnings }),
        Err(error) => refused(format!("The project file is damaged: {error}")),
    }
}

/// The text of the recent-projects file for `files`: a JSON array of paths.
pub fn recent_to_json(files: &[PathBuf]) -> String {
    serde_json::to_string_pretty(files).expect("paths serialise as text")
}

/// Reads the recent-projects file: the full paths in it, at most `limit`. What cannot be used
/// (another kind of value, a relative path, text that is no list) is left out.
pub fn recent_from_json(text: &str, limit: usize) -> Vec<PathBuf> {
    let Ok(Value::Array(entries)) = serde_json::from_str(text) else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(Value::as_str)
        .map(PathBuf::from)
        // Only a full path names a file wherever the app was started.
        .filter(|path| path.is_absolute())
        .take(limit)
        .collect()
}

/// Compares the source a project was made from with what is at its path now: `found` is the
/// size and modification time (milliseconds since the Unix epoch) of that file, `None` when there
/// is none.
pub fn check_source(saved: &SourceRef, found: Option<(u64, u64)>) -> SourceState {
    match found {
        None => SourceState::Missing,
        Some((size, modified_ms)) if size == saved.size && modified_ms == saved.modified_ms => {
            SourceState::Same
        }
        Some(_) => SourceState::Changed,
    }
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check:
    //! 1. A project with split, remove and trim edits, chapters, a tag change, non-default choices
    //!    and exact-frame snap reads back as it was written: `project` equal to the original,
    //!    `warnings` empty.
    //! 2. `to_json` writes `"version": PROJECT_VERSION` at the top level next to the project's own
    //!    camelCase fields (`source`, `edits`, `chapters`, `tags`, `choices`, `snap`), not nested,
    //!    pretty-printed: JSON keys and values, a newline in the text.
    //! 3. An older file without `version` (format 0) loads with no warning: `project` (source path,
    //!    size, modified time, sections), `warnings` empty.
    //! 4. A file without `chapters`, `tags`, `choices` and `snap` loads with them empty, default
    //!    and keyframe: those fields of `project`, `warnings` empty.
    //! 5. A file from a newer app (version 99, an unknown field) loads what this app knows with
    //!    exactly one warning that says "newer": `project`, number of `warnings`, its text.
    //! 6. A file that starts with a byte order mark is read: `project`, `warnings` empty.
    //! 7. Text that is not JSON, JSON that is not an object, an object without `source` or
    //!    `edits`, and a `version` that is not a whole number are refused:
    //!    `CoreError::InvalidArgument`.
    //! 8. Edits with overlapping sections or nothing kept are refused with the edit list's own
    //!    message: `CoreError::InvalidArgument`, its text contains "The edit list is broken".
    //! 9. `check_source` says `Same` for equal size and time, `Changed` when either differs, and
    //!    `Missing` when there is no file: the `SourceState`.
    //! 10. `SourceState` serialises as `"same"`, `"changed"` and `"missing"`: the JSON value.
    //! 11. A recent list read back from `recent_to_json` is the list written, in order: the
    //!     returned paths.
    //! 12. Text that is no JSON array gives no paths; entries that are not text, and relative or
    //!     empty paths, are left out: the returned paths.
    //! 13. At most `limit` paths are read, the first usable ones; a limit of 0 gives none: the
    //!     returned paths.

    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use serde_json::{json, Value};

    use super::*;
    use crate::export::{Choices, StreamChoice};
    use crate::media::Chapter;
    use crate::project::{Edit, Snap, TagChange};

    fn source() -> SourceRef {
        SourceRef {
            path: PathBuf::from("/videos/holiday.mkv"),
            size: 1_234_567,
            modified_ms: 1_700_000_000_000,
        }
    }

    fn plain_project() -> Project {
        Project::new(source(), 10.0, Vec::new()).expect("a valid project")
    }

    /// A project where every field differs from what `Project::new` gives.
    fn edited_project() -> Project {
        let mut project = Project::new(
            source(),
            10.0,
            vec![
                Chapter {
                    start: 0.0,
                    end: 4.0,
                    title: Some("Beach".to_owned()),
                },
                Chapter {
                    start: 4.0,
                    end: 10.0,
                    title: None,
                },
            ],
        )
        .expect("a valid project");
        for edit in [
            Edit::Split { time: 4.0 },
            Edit::Remove {
                start: 5.0,
                end: 6.0,
            },
            Edit::TrimStart { time: 1.0 },
            Edit::TrimEnd { time: 9.0 },
            Edit::SetSnap {
                snap: Snap::ExactFrame,
            },
        ] {
            project = project.apply(&edit).expect("a valid edit");
        }
        project.tags = vec![
            TagChange {
                key: "title".to_owned(),
                value: Some("Holiday".to_owned()),
            },
            TagChange {
                key: "comment".to_owned(),
                value: None,
            },
        ];
        project.choices = Choices {
            streams: BTreeMap::from([(1, StreamChoice::Encode), (2, StreamChoice::Drop)]),
            default_audio: Some(1),
            quality: Some(30),
            ..Choices::default()
        };
        project
    }

    fn loaded(text: &str) -> Loaded {
        match from_json(text) {
            Ok(loaded) => loaded,
            Err(error) => panic!("not read: {error:?}\n{text}"),
        }
    }

    fn assert_invalid(text: &str, what: &str) -> String {
        match from_json(text) {
            Err(CoreError::InvalidArgument(message)) => message,
            other => panic!("{what}: expected InvalidArgument, got {other:?}"),
        }
    }

    /// The JSON of a plain project, with the version and fields the caller changes.
    fn plain_value() -> Value {
        serde_json::from_str(&to_json(&plain_project())).expect("to_json writes JSON")
    }

    // --- Writing and reading back ---

    #[test]
    fn an_edited_project_reads_back_as_it_was_written() {
        let project = edited_project();
        assert_ne!(project.snap, Snap::Keyframe, "the fixture is not edited");

        let read = loaded(&to_json(&project));

        assert_eq!(read.project, project);
        assert!(read.warnings.is_empty(), "warnings: {:?}", read.warnings);
    }

    #[test]
    fn to_json_puts_the_version_next_to_the_project_fields_pretty_printed() {
        let project = edited_project();
        let text = to_json(&project);
        let value: Value = serde_json::from_str(&text).expect("to_json writes JSON");

        assert_eq!(value["version"], json!(PROJECT_VERSION));
        assert_eq!(PROJECT_VERSION, 1);
        assert_eq!(value["source"]["path"], json!("/videos/holiday.mkv"));
        assert_eq!(value["source"]["modifiedMs"], json!(1_700_000_000_000_u64));
        assert_eq!(
            value["edits"],
            serde_json::to_value(&project.edits).unwrap()
        );
        assert_eq!(value["chapters"][0]["title"], json!("Beach"));
        assert_eq!(value["tags"][0]["key"], json!("title"));
        assert_eq!(value["choices"]["quality"], json!(30));
        assert_eq!(value["choices"]["defaultAudio"], json!(1));
        assert_eq!(value["snap"], json!("exact_frame"));
        let mut keys: Vec<&str> = value
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["chapters", "choices", "edits", "snap", "source", "tags", "version"]
        );
        assert!(text.contains('\n'), "not pretty-printed: {text}");
    }

    // --- Older, newer and hand-written files ---

    #[test]
    fn an_older_file_without_a_version_still_loads() {
        let text = r#"{
            "source": {
                "path": "/videos/old.mp4",
                "size": 2048,
                "modifiedMs": 1600000000000
            },
            "edits": {
                "sections": [
                    {"start": 0.0, "end": 3.0, "kept": false},
                    {"start": 3.0, "end": 8.0, "kept": true}
                ]
            },
            "chapters": [],
            "tags": [],
            "choices": {},
            "snap": "keyframe"
        }"#;

        let read = loaded(text);

        assert_eq!(
            read.project.source,
            SourceRef {
                path: PathBuf::from("/videos/old.mp4"),
                size: 2048,
                modified_ms: 1_600_000_000_000,
            }
        );
        let expected = Project::new(read.project.source.clone(), 8.0, Vec::new())
            .unwrap()
            .apply(&Edit::TrimStart { time: 3.0 })
            .unwrap();
        assert_eq!(read.project, expected);
        assert!(read.warnings.is_empty(), "warnings: {:?}", read.warnings);
    }

    #[test]
    fn missing_optional_fields_load_as_empty_default_and_keyframe() {
        let text = r#"{
            "version": 1,
            "source": {"path": "/videos/old.mp4", "size": 2048, "modifiedMs": 1600000000000},
            "edits": {"sections": [{"start": 0.0, "end": 8.0, "kept": true}]}
        }"#;

        let read = loaded(text);

        assert!(read.project.chapters.is_empty());
        assert!(read.project.tags.is_empty());
        assert_eq!(read.project.choices, Choices::default());
        assert_eq!(read.project.snap, Snap::Keyframe);
        assert_eq!(read.project.edits.duration(), 8.0);
        assert!(read.warnings.is_empty(), "warnings: {:?}", read.warnings);
    }

    #[test]
    fn a_file_from_a_newer_app_loads_what_it_knows_with_one_warning() {
        let project = edited_project();
        let mut value: Value = serde_json::from_str(&to_json(&project)).unwrap();
        value["version"] = json!(99);
        value["somethingNew"] = json!({"from": "the future"});

        let read = loaded(&value.to_string());

        assert_eq!(read.project, project);
        assert_eq!(read.warnings.len(), 1, "warnings: {:?}", read.warnings);
        assert!(
            read.warnings[0].contains("newer"),
            "warning: {}",
            read.warnings[0]
        );
    }

    #[test]
    fn a_file_with_a_byte_order_mark_is_read() {
        let project = edited_project();
        let text = format!("\u{feff}{}", to_json(&project));

        let read = loaded(&text);

        assert_eq!(read.project, project);
        assert!(read.warnings.is_empty(), "warnings: {:?}", read.warnings);
    }

    // --- Refused files ---

    #[test]
    fn text_that_is_not_a_project_is_refused() {
        let mut no_source = plain_value();
        no_source.as_object_mut().unwrap().remove("source");
        let mut no_edits = plain_value();
        no_edits.as_object_mut().unwrap().remove("edits");
        let mut word_version = plain_value();
        word_version["version"] = json!("one");
        let mut fraction_version = plain_value();
        fraction_version["version"] = json!(1.5);
        let mut negative_version = plain_value();
        negative_version["version"] = json!(-1);

        let cases = [
            ("not JSON", "this is not a project".to_owned()),
            ("empty text", String::new()),
            ("an array", "[]".to_owned()),
            ("a string", r#""x""#.to_owned()),
            ("no source", no_source.to_string()),
            ("no edits", no_edits.to_string()),
            ("version \"one\"", word_version.to_string()),
            ("version 1.5", fraction_version.to_string()),
            ("version -1", negative_version.to_string()),
        ];
        for (what, text) in cases {
            assert_invalid(&text, what);
        }
    }

    #[test]
    fn damaged_edits_are_refused_with_the_edit_list_message() {
        let cases = [
            (
                "overlapping sections",
                json!({"sections": [
                    {"start": 0.0, "end": 5.0, "kept": true},
                    {"start": 4.0, "end": 10.0, "kept": true},
                ]}),
            ),
            (
                "nothing kept",
                json!({"sections": [
                    {"start": 0.0, "end": 5.0, "kept": false},
                    {"start": 5.0, "end": 10.0, "kept": false},
                ]}),
            ),
        ];
        for (what, edits) in cases {
            let mut value = plain_value();
            value["edits"] = edits;
            let message = assert_invalid(&value.to_string(), what);
            assert!(
                message.contains("The edit list is broken"),
                "{what}: {message}"
            );
        }
    }

    // --- check_source ---

    #[test]
    fn check_source_compares_size_and_modification_time() {
        let saved = source();
        let (size, time) = (saved.size, saved.modified_ms);
        let cases = [
            ("same", Some((size, time)), SourceState::Same),
            ("other size", Some((size + 1, time)), SourceState::Changed),
            ("other time", Some((size, time + 1)), SourceState::Changed),
            ("both other", Some((0, 0)), SourceState::Changed),
            ("no file", None, SourceState::Missing),
        ];
        for (what, found, expected) in cases {
            assert_eq!(check_source(&saved, found), expected, "{what}");
        }
    }

    #[test]
    fn source_state_serialises_in_snake_case() {
        for (state, expected) in [
            (SourceState::Same, "same"),
            (SourceState::Changed, "changed"),
            (SourceState::Missing, "missing"),
        ] {
            assert_eq!(serde_json::to_value(state).unwrap(), json!(expected));
        }
    }

    // --- Recent projects ---

    /// A full path on this OS, for `name` (written with `/`).
    fn full(name: &str) -> PathBuf {
        let root = if cfg!(windows) { r"C:\" } else { "/" };
        name.split('/')
            .fold(PathBuf::from(root), |path, part| path.join(part))
    }

    fn text_of(path: &std::path::Path) -> String {
        path.to_str().expect("test paths are UTF-8").to_owned()
    }

    #[test]
    fn a_recent_list_reads_back_as_it_was_written() {
        let files = vec![
            full("projects/b.vcproj"),
            full("projects/a.vcproj"),
            full("Ünïcødé/c (1).vcproj"),
        ];

        let read = recent_from_json(&recent_to_json(&files), 10);

        assert_eq!(read, files);
        assert_eq!(
            recent_from_json(&recent_to_json(&[]), 10),
            Vec::<PathBuf>::new()
        );
    }

    #[test]
    fn what_cannot_be_used_is_left_out_of_the_recent_list() {
        for text in ["", "not json", "{}", r#""/a.vcproj""#, "42", "null"] {
            assert_eq!(
                recent_from_json(text, 10),
                Vec::<PathBuf>::new(),
                "{text:?}"
            );
        }
        let (a, b) = (full("a.vcproj"), full("b.vcproj"));
        let list = json!([
            text_of(&a),
            "relative/c.vcproj",
            "",
            42,
            null,
            ["x"],
            {},
            text_of(&b)
        ]);

        assert_eq!(recent_from_json(&list.to_string(), 10), [a, b]);
    }

    #[test]
    fn at_most_limit_recent_paths_are_read() {
        let files: Vec<PathBuf> = (0..5).map(|n| full(&format!("p{n}.vcproj"))).collect();
        let text = recent_to_json(&files);

        assert_eq!(recent_from_json(&text, 3), files[..3]);
        assert_eq!(recent_from_json(&text, 5), files);
        assert_eq!(recent_from_json(&text, 0), Vec::<PathBuf>::new());
        // Only usable paths count towards the limit.
        let mixed = json!(["relative.vcproj", 1, text_of(&files[0]), text_of(&files[1])]);
        assert_eq!(recent_from_json(&mixed.to_string(), 1), files[..1]);
    }
}
