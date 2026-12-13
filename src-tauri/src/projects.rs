//! The open project, its undo history, its file, and the list of recent projects.
//!
//! What a project is and how edits change it is decided in `vc_core::project`, and its file
//! format in `vc_core::project_file`. This module holds the one open project between commands and
//! moves text between it and the disk. It knows nothing of Tauri, so it is tested with plain
//! folders.
//!
//! Only one project is open at a time: the editor shows one source.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::Serialize;
use vc_core::error::ErrorKind;
use vc_core::project::{Edit, History, Project, Range, SourceRef};
use vc_core::project_file::{self, SourceState};

use crate::chosen;
use crate::error::CommandError;
use crate::files;

/// The file in the config folder that lists the recent projects.
pub const RECENT_FILE: &str = "recent-projects.json";

/// How many recent projects are remembered.
pub const RECENT_LIMIT: usize = 10;

/// What the UI is told about the open project after every command.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectState {
    pub project: Project,
    /// The project file, `None` until it is first saved.
    pub file: Option<String>,
    /// Changed since it was opened or last saved.
    pub dirty: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    /// The kept time, for the timeline.
    pub kept: Vec<Range>,
    /// The length of the result, in seconds.
    pub output_duration: f64,
}

/// A project read from a file, and whether its source is still there as it was.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Opened {
    pub state: ProjectState,
    /// Anything but `same` means the user has to locate the source ([`Projects::relocate`]).
    pub source: SourceState,
    /// What the user should know about the file, such as one from a newer app.
    pub warnings: Vec<String>,
}

/// The open project, if any. The app keeps one as managed state.
pub struct Projects {
    /// The config folder, where [`RECENT_FILE`] lives. `None`: the list lasts until exit.
    config_dir: Option<PathBuf>,
    open: Mutex<Option<Open>>,
    recent: Mutex<Vec<PathBuf>>,
}

struct Open {
    history: History,
    file: Option<PathBuf>,
    /// As it is in its file, or as it was made: `dirty` compares against it.
    saved: Project,
}

impl Projects {
    /// Reads the recent list from `config_dir`. Never fails: a list that cannot be read is
    /// empty.
    pub fn new(config_dir: Option<PathBuf>) -> Projects {
        let recent = config_dir
            .as_deref()
            .map(|dir| read_recent(&dir.join(RECENT_FILE)))
            .unwrap_or_default();
        Projects {
            config_dir,
            open: Mutex::new(None),
            recent: Mutex::new(recent),
        }
    }

    /// The open project, `None` when there is none.
    pub fn current(&self) -> Option<ProjectState> {
        self.lock().as_ref().map(Open::state)
    }

    /// Whether the open project has changes that are not saved.
    pub fn is_dirty(&self) -> bool {
        self.lock().as_ref().is_some_and(Open::is_dirty)
    }

    /// Makes `project` the open one, unsaved and with nothing to undo.
    pub fn start(&self, project: Project) -> ProjectState {
        let open = Open {
            history: History::new(project.clone()),
            file: None,
            saved: project,
        };
        let state = open.state();
        *self.lock() = Some(open);
        state
    }

    /// Applies `edit` to the open project.
    pub fn edit(&self, edit: &Edit) -> Result<ProjectState, CommandError> {
        self.with_open(|open| {
            open.history.apply(edit)?;
            Ok(())
        })
    }

    pub fn undo(&self) -> Result<ProjectState, CommandError> {
        self.with_open(|open| {
            open.history.undo();
            Ok(())
        })
    }

    pub fn redo(&self) -> Result<ProjectState, CommandError> {
        self.with_open(|open| {
            open.history.redo();
            Ok(())
        })
    }

    /// Saves the open project to its file. Fails when it has none yet: that takes
    /// [`Projects::save_as`].
    pub fn save(&self) -> Result<ProjectState, CommandError> {
        self.with_open(|open| {
            let Some(file) = open.file.clone() else {
                return Err(CommandError::new(
                    ErrorKind::InvalidArgument,
                    "The project has no file yet: save it as one first.",
                ));
            };
            open.write(&file)
        })
    }

    /// Saves the open project to `file`, which becomes its file and the most recent project.
    pub fn save_as(&self, file: &Path) -> Result<ProjectState, CommandError> {
        let state = self.with_open(|open| open.write(file))?;
        self.remember(file);
        Ok(state)
    }

    /// Reads the project in `file` and makes it the open one, and the most recent project.
    pub fn open(&self, file: &Path) -> Result<Opened, CommandError> {
        let text = fs::read_to_string(file).map_err(|error| {
            CommandError::new(ErrorKind::Io, "The project file could not be read.")
                .with_detail(format!("{}: {error}", file.display()))
        })?;
        let loaded = project_file::from_json(&text)?;
        // Only a file can be the source. The file names any path, and a folder that matched
        // (the system volume's never changes) would make everything in it chosen. A device path
        // or one with `..` is not even looked at: it counts as missing, and the user locates it.
        let path = &loaded.project.source.path;
        let found = (chosen::is_plain(path) && path.is_file())
            .then(|| files::stamp(path).ok())
            .flatten();
        let source = project_file::check_source(&loaded.project.source, found);
        // INVARIANT: everything that can fail comes before the open project is replaced, so a
        // failed open keeps it and the recent list unchanged.
        let open = Open {
            history: History::new(loaded.project.clone()),
            file: Some(file.to_owned()),
            saved: loaded.project,
        };
        let state = open.state();
        *self.lock() = Some(open);
        self.remember(file);
        Ok(Opened {
            state,
            source,
            warnings: loaded.warnings,
        })
    }

    /// Points the open project at `source`, the file the user located for it, with that file's
    /// size and modification time. Makes the project dirty.
    ///
    /// Earlier states are of the old source, so undo starts over from here.
    pub fn relocate(&self, source: &Path) -> Result<ProjectState, CommandError> {
        let (size, modified_ms) = files::stamp(source)?;
        self.with_open(|open| {
            let mut project = open.history.present().clone();
            project.source = SourceRef {
                path: source.to_owned(),
                size,
                modified_ms,
            };
            open.history = History::new(project);
            Ok(())
        })
    }

    /// The recent project files, the most recent first.
    pub fn recent(&self) -> Vec<String> {
        self.recent_list()
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect()
    }

    /// The recent project file at `index` of [`Projects::recent`].
    pub fn recent_at(&self, index: usize) -> Option<PathBuf> {
        self.recent_list().get(index).cloned()
    }

    /// Runs `change` on the open project and gives its state afterwards. When `change` fails,
    /// it must have changed nothing.
    fn with_open(
        &self,
        change: impl FnOnce(&mut Open) -> Result<(), CommandError>,
    ) -> Result<ProjectState, CommandError> {
        let mut open = self.lock();
        let Some(open) = open.as_mut() else {
            return Err(CommandError::new(
                ErrorKind::InvalidArgument,
                "No project is open.",
            ));
        };
        change(open)?;
        Ok(open.state())
    }

    /// Puts `file` first in the recent list and saves the list. A list that cannot be saved is
    /// only logged: the project itself was saved or opened.
    fn remember(&self, file: &Path) {
        let mut recent = self.recent_list();
        recent.retain(|known| known != file);
        recent.insert(0, file.to_owned());
        recent.truncate(RECENT_LIMIT);
        if let Some(dir) = &self.config_dir {
            let text = project_file::recent_to_json(&recent);
            let saved = fs::create_dir_all(dir)
                .and_then(|()| files::write_whole(&dir.join(RECENT_FILE), &text));
            if let Err(error) = saved {
                tracing::warn!(%error, "The list of recent projects could not be saved");
            }
        }
    }

    fn recent_list(&self) -> MutexGuard<'_, Vec<PathBuf>> {
        // A panic while changing it leaves at worst an older list.
        self.recent.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lock(&self) -> MutexGuard<'_, Option<Open>> {
        // Every change replaces whole values, so a panic cannot leave half of one.
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Open {
    fn is_dirty(&self) -> bool {
        *self.history.present() != self.saved
    }

    fn state(&self) -> ProjectState {
        let project = self.history.present().clone();
        ProjectState {
            kept: project.edits.kept_ranges(),
            output_duration: project.edits.output_duration(),
            file: self
                .file
                .as_ref()
                .map(|file| file.to_string_lossy().into_owned()),
            dirty: self.is_dirty(),
            can_undo: self.history.can_undo(),
            can_redo: self.history.can_redo(),
            project,
        }
    }

    /// Writes the present project to `file`, which becomes its file.
    fn write(&mut self, file: &Path) -> Result<(), CommandError> {
        let project = self.history.present().clone();
        files::write_whole(file, &project_file::to_json(&project)).map_err(|error| {
            CommandError::new(ErrorKind::Io, "The project could not be saved.")
                .with_detail(format!("{}: {error}", file.display()))
        })?;
        self.file = Some(file.to_owned());
        self.saved = project;
        Ok(())
    }
}

/// The recent list in `file`. A list that cannot be read starts empty.
fn read_recent(file: &Path) -> Vec<PathBuf> {
    fs::read_to_string(file)
        .map(|text| project_file::recent_from_json(&text, RECENT_LIMIT))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check:
    //! 1. A store without a project has none and nothing to undo, redo or save: `current()`,
    //!    `is_dirty()`, `recent()`, error `kind` of `edit`, `undo`, `redo`, `save`.
    //! 2. `start` opens a clean, unsaved project with nothing to undo: every field of the returned
    //!    `ProjectState`, `current()`, `is_dirty()`.
    //! 3. An edit makes the project dirty and undoable and updates the timeline: `project`,
    //!    `dirty`, `can_undo`, `can_redo`, `kept`, `output_duration`, `is_dirty()`.
    //! 4. An invalid edit is refused and changes nothing: error `kind`, `current()`.
    //! 5. Undo goes back to the start state, clean again, and redo forward: the returned states
    //!    (`project`, `dirty`, `can_undo`, `can_redo`), `current()`.
    //! 6. Undo or redo with nothing to undo or redo returns the state unchanged: the returned
    //!    state, `current()`.
    //! 7. `save` of a never-saved project is refused: error `kind`, `is_dirty()`.
    //! 8. `save_as` writes the present project, clean, with no `.part` left: file text through
    //!    `project_file::from_json`, `file`, `dirty`, the folder's entries.
    //! 9. After an edit, `save` writes the same file again and makes it clean: `dirty` before and
    //!    after, file text, `file`.
    //! 10. `open` of a saved project gives it clean with its source the same: `Opened.state`
    //!     (`project`, `file`, `dirty`, `can_undo`, `can_redo`), `source`, `warnings`, `current()`.
    //! 11. Round trip: several edits, `save_as`, a new store, `open`: `state.project` equal.
    //! 12. A deleted source opens as `Missing`, a rewritten one as `Changed`: `source`, `current()`.
    //! 13. `relocate` points the project at the located file with its stamp and makes it dirty:
    //!     `project.source` (`path`, `size`, `modified_ms`), `dirty`, `is_dirty()`.
    //! 14. `open` of text that is not a project is refused as an invalid argument, of a missing
    //!     file as I/O, and the open project stays: error `kind`, `current()`, `recent()`.
    //! 15. `save_as` and `open` put the file first in the recent list without duplicates:
    //!     `recent()`.
    //! 16. The recent list keeps at most `RECENT_LIMIT` files, newest first: `RECENT_LIMIT`,
    //!     `recent()`.
    //! 17. `recent_at` gives the file at an index, `None` past the end: the returned `PathBuf`.
    //! 18. With a config folder the recent list survives a restart: `recent()` of a new store,
    //!     `RECENT_FILE` exists.
    //! 19. A damaged recent file gives an empty list: `recent()`.
    //! 20. Relative paths and entries that are not text are left out of the recent list:
    //!     `recent()`.
    //! 21. A project whose source path is a folder, with the folder's own size and time, opens as
    //!     `Missing`, never `Same`: `source`.
    //! 22. A source path with `..` opens as `Missing` without being looked at, even when it names
    //!     the file with its own size and time: `source`.

    use std::fs;

    use vc_core::error::ErrorKind;
    use vc_core::project::SourceRef;
    use vc_core::project_file;

    use super::*;
    use crate::files;

    /// A folder with a stand-in for a video in it, and a project of it 10 s long.
    struct Fixture {
        dir: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> Fixture {
            let dir = tempfile::tempdir().unwrap();
            fs::write(dir.path().join("holiday.mkv"), b"not really a video").unwrap();
            Fixture { dir }
        }

        fn path(&self, name: &str) -> PathBuf {
            self.dir.path().join(name)
        }

        fn source_path(&self) -> PathBuf {
            self.path("holiday.mkv")
        }

        fn project(&self) -> Project {
            let path = self.source_path();
            let (size, modified_ms) = files::stamp(&path).unwrap();
            let source = SourceRef {
                path,
                size,
                modified_ms,
            };
            Project::new(source, 10.0, Vec::new()).unwrap()
        }
    }

    fn remove(start: f64, end: f64) -> Edit {
        Edit::Remove { start, end }
    }

    fn text(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }

    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn read_project(file: &Path) -> Project {
        project_file::from_json(&fs::read_to_string(file).unwrap())
            .unwrap()
            .project
    }

    fn assert_kind<T: std::fmt::Debug>(result: Result<T, CommandError>, kind: ErrorKind) {
        match result {
            Err(error) => assert_eq!(error.kind, kind, "{error:?}"),
            Ok(value) => panic!("expected {kind:?}, got Ok({value:?})"),
        }
    }

    // --- No project ---

    #[test]
    fn a_store_without_a_project_has_nothing_to_edit_undo_redo_or_save() {
        let projects = Projects::new(None);

        assert_eq!(projects.current(), None);
        assert!(!projects.is_dirty());
        assert_eq!(projects.recent(), Vec::<String>::new());
        assert_kind(projects.edit(&remove(1.0, 2.0)), ErrorKind::InvalidArgument);
        assert_kind(projects.undo(), ErrorKind::InvalidArgument);
        assert_kind(projects.redo(), ErrorKind::InvalidArgument);
        assert_kind(projects.save(), ErrorKind::InvalidArgument);
    }

    // --- Editing ---

    #[test]
    fn start_opens_a_clean_unsaved_project_with_nothing_to_undo() {
        let fixture = Fixture::new();
        let project = fixture.project();
        let projects = Projects::new(None);

        let state = projects.start(project.clone());

        let expected = ProjectState {
            kept: project.edits.kept_ranges(),
            output_duration: project.edits.output_duration(),
            project,
            file: None,
            dirty: false,
            can_undo: false,
            can_redo: false,
        };
        assert_eq!(state, expected);
        assert_eq!(projects.current(), Some(expected));
        assert!(!projects.is_dirty());
    }

    #[test]
    fn an_edit_makes_the_project_dirty_and_undoable_and_updates_the_timeline() {
        let fixture = Fixture::new();
        let project = fixture.project();
        let projects = Projects::new(None);
        projects.start(project.clone());

        let state = projects.edit(&remove(2.0, 5.0)).unwrap();

        let edited = project.apply(&remove(2.0, 5.0)).unwrap();
        assert_eq!(state.kept, edited.edits.kept_ranges());
        assert_eq!(state.output_duration, 7.0);
        assert_eq!(state.project, edited);
        assert!(state.dirty);
        assert!(state.can_undo);
        assert!(!state.can_redo);
        assert!(projects.is_dirty());
        assert_eq!(projects.current(), Some(state));
    }

    #[test]
    fn an_invalid_edit_is_refused_and_changes_nothing() {
        let fixture = Fixture::new();
        let projects = Projects::new(None);
        projects.start(fixture.project());
        let before = projects.edit(&remove(2.0, 5.0)).unwrap();

        // Removing everything that is left is not an edit.
        assert_kind(
            projects.edit(&remove(0.0, 10.0)),
            ErrorKind::InvalidArgument,
        );

        assert_eq!(projects.current(), Some(before));
    }

    #[test]
    fn undo_goes_back_to_the_clean_start_and_redo_forward_again() {
        let fixture = Fixture::new();
        let projects = Projects::new(None);
        let started = projects.start(fixture.project());
        let edited = projects.edit(&remove(2.0, 5.0)).unwrap();

        let undone = projects.undo().unwrap();

        assert_eq!(undone.project, started.project);
        assert_eq!(undone.kept, started.kept);
        assert!(!undone.dirty, "dirty compares with the saved state");
        assert!(!undone.can_undo);
        assert!(undone.can_redo);
        assert!(!projects.is_dirty());

        let redone = projects.redo().unwrap();

        assert_eq!(redone, edited);
        assert_eq!(projects.current(), Some(edited));
    }

    #[test]
    fn undo_and_redo_with_nothing_to_do_return_the_state_unchanged() {
        let fixture = Fixture::new();
        let projects = Projects::new(None);
        let started = projects.start(fixture.project());

        assert_eq!(projects.undo().unwrap(), started);
        assert_eq!(projects.redo().unwrap(), started);
        assert_eq!(projects.current(), Some(started));
    }

    // --- Saving ---

    #[test]
    fn save_of_a_never_saved_project_is_refused() {
        let fixture = Fixture::new();
        let projects = Projects::new(None);
        projects.start(fixture.project());
        projects.edit(&remove(2.0, 5.0)).unwrap();

        assert_kind(projects.save(), ErrorKind::InvalidArgument);
        assert!(projects.is_dirty());
    }

    #[test]
    fn save_as_writes_the_present_project_and_makes_it_clean() {
        let fixture = Fixture::new();
        let projects = Projects::new(None);
        projects.start(fixture.project());
        let edited = projects.edit(&remove(2.0, 5.0)).unwrap();
        let file = fixture.path("a.vcproj");

        let state = projects.save_as(&file).unwrap();

        assert_eq!(read_project(&file), edited.project);
        assert_eq!(state.project, edited.project);
        assert_eq!(state.file, Some(text(&file)));
        assert!(!state.dirty);
        assert!(!projects.is_dirty());
        assert_eq!(entries(fixture.dir.path()), ["a.vcproj", "holiday.mkv"]);
    }

    #[test]
    fn after_an_edit_save_writes_the_same_file_again_and_makes_it_clean() {
        let fixture = Fixture::new();
        let projects = Projects::new(None);
        projects.start(fixture.project());
        let file = fixture.path("a.vcproj");
        projects.save_as(&file).unwrap();

        let edited = projects.edit(&remove(2.0, 5.0)).unwrap();
        assert!(edited.dirty);

        let saved = projects.save().unwrap();

        assert!(!saved.dirty);
        assert!(!projects.is_dirty());
        assert_eq!(saved.file, Some(text(&file)));
        assert_eq!(read_project(&file), edited.project);
        assert_eq!(entries(fixture.dir.path()), ["a.vcproj", "holiday.mkv"]);
    }

    // --- Opening ---

    #[test]
    fn open_gives_a_saved_project_clean_with_its_source_the_same() {
        let fixture = Fixture::new();
        let file = fixture.path("a.vcproj");
        let writer = Projects::new(None);
        writer.start(fixture.project());
        let saved = writer.edit(&remove(2.0, 5.0)).unwrap().project;
        writer.save_as(&file).unwrap();
        let projects = Projects::new(None);

        let opened = projects.open(&file).unwrap();

        assert_eq!(opened.state.project, saved);
        assert_eq!(opened.state.file, Some(text(&file)));
        assert!(!opened.state.dirty);
        assert!(!opened.state.can_undo);
        assert!(!opened.state.can_redo);
        assert_eq!(opened.state.kept, saved.edits.kept_ranges());
        assert_eq!(opened.source, SourceState::Same);
        assert_eq!(opened.warnings, Vec::<String>::new());
        assert_eq!(projects.current(), Some(opened.state));
    }

    #[test]
    fn a_project_with_several_edits_reads_back_identical_in_a_new_store() {
        let fixture = Fixture::new();
        let file = fixture.path("round-trip.vcproj");
        let writer = Projects::new(None);
        writer.start(fixture.project());
        for edit in [
            Edit::Split { time: 4.0 },
            remove(5.0, 6.0),
            Edit::TrimStart { time: 1.0 },
            Edit::TrimEnd { time: 9.0 },
        ] {
            writer.edit(&edit).unwrap();
        }
        let saved = writer.save_as(&file).unwrap().project;

        let opened = Projects::new(None).open(&file).unwrap();

        assert_eq!(opened.state.project, saved);
    }

    #[test]
    fn a_deleted_source_opens_as_missing() {
        let fixture = Fixture::new();
        let file = fixture.path("a.vcproj");
        let writer = Projects::new(None);
        let saved = writer.start(fixture.project()).project;
        writer.save_as(&file).unwrap();
        fs::remove_file(fixture.source_path()).unwrap();
        let projects = Projects::new(None);

        let opened = projects.open(&file).unwrap();

        assert_eq!(opened.source, SourceState::Missing);
        assert_eq!(opened.state.project, saved);
        assert_eq!(projects.current(), Some(opened.state));
    }

    #[test]
    fn a_rewritten_source_opens_as_changed() {
        let fixture = Fixture::new();
        let file = fixture.path("a.vcproj");
        let writer = Projects::new(None);
        writer.start(fixture.project());
        writer.save_as(&file).unwrap();
        fs::write(fixture.source_path(), b"a different and longer stand-in").unwrap();

        let opened = Projects::new(None).open(&file).unwrap();

        assert_eq!(opened.source, SourceState::Changed);
    }

    #[test]
    fn a_source_that_is_a_folder_opens_as_missing_even_with_its_own_stamp() {
        let fixture = Fixture::new();
        let folder = fixture.path("videos");
        fs::create_dir(&folder).unwrap();
        let (size, modified_ms) = files::stamp(&folder).unwrap();
        let source = SourceRef {
            path: folder,
            size,
            modified_ms,
        };
        // Written by hand: no command makes a project of a folder.
        let project = Project::new(source, 10.0, Vec::new()).unwrap();
        let file = fixture.path("folder.vcproj");
        fs::write(&file, project_file::to_json(&project)).unwrap();

        let opened = Projects::new(None).open(&file).unwrap();

        assert_eq!(opened.source, SourceState::Missing);
        assert_eq!(opened.state.project, project);
    }

    #[test]
    fn a_source_path_that_climbs_out_opens_as_missing_even_when_the_file_is_there() {
        let fixture = Fixture::new();
        let real = fixture.path("clip.mkv");
        fs::write(&real, b"a stand-in").unwrap();
        let (size, modified_ms) = files::stamp(&real).unwrap();
        fs::create_dir(fixture.path("sub")).unwrap();
        // The same file, named by a way `ChosenPaths::check` refuses.
        let climbing = fixture.path("sub").join("..").join("clip.mkv");
        let source = SourceRef {
            path: climbing,
            size,
            modified_ms,
        };
        let project = Project::new(source, 10.0, Vec::new()).unwrap();
        let file = fixture.path("climbing.vcproj");
        fs::write(&file, project_file::to_json(&project)).unwrap();

        let opened = Projects::new(None).open(&file).unwrap();

        assert_eq!(opened.source, SourceState::Missing);
    }

    #[test]
    fn relocate_points_the_project_at_the_located_file_and_makes_it_dirty() {
        let fixture = Fixture::new();
        let file = fixture.path("a.vcproj");
        let writer = Projects::new(None);
        writer.start(fixture.project());
        writer.save_as(&file).unwrap();
        fs::remove_file(fixture.source_path()).unwrap();
        let moved = fixture.path("moved.mkv");
        fs::write(&moved, b"the same video, somewhere else").unwrap();
        let projects = Projects::new(None);
        let opened = projects.open(&file).unwrap();
        assert_eq!(opened.source, SourceState::Missing);

        let state = projects.relocate(&moved).unwrap();

        let (size, modified_ms) = files::stamp(&moved).unwrap();
        assert_eq!(
            state.project.source,
            SourceRef {
                path: moved,
                size,
                modified_ms,
            }
        );
        assert_eq!(state.project.edits, opened.state.project.edits);
        assert!(state.dirty);
        assert!(projects.is_dirty());
    }

    #[test]
    fn a_failed_open_is_reported_and_keeps_the_open_project() {
        let fixture = Fixture::new();
        let garbage = fixture.path("garbage.vcproj");
        fs::write(&garbage, "this is not a project").unwrap();
        let projects = Projects::new(None);
        projects.start(fixture.project());
        let before = projects.edit(&remove(2.0, 5.0)).unwrap();

        assert_kind(projects.open(&garbage), ErrorKind::InvalidArgument);
        assert_kind(
            projects.open(&fixture.path("missing.vcproj")),
            ErrorKind::Io,
        );

        assert_eq!(projects.current(), Some(before));
        assert!(projects.is_dirty());
        assert_eq!(projects.recent(), Vec::<String>::new());
    }

    // --- Recent projects ---

    #[test]
    fn save_as_and_open_put_the_file_first_without_duplicates() {
        let fixture = Fixture::new();
        let (a, b) = (fixture.path("a.vcproj"), fixture.path("b.vcproj"));
        let projects = Projects::new(None);
        projects.start(fixture.project());

        projects.save_as(&a).unwrap();
        assert_eq!(projects.recent(), [text(&a)]);
        projects.save_as(&b).unwrap();
        assert_eq!(projects.recent(), [text(&b), text(&a)]);
        projects.open(&a).unwrap();
        assert_eq!(projects.recent(), [text(&a), text(&b)]);
        projects.save_as(&a).unwrap();
        assert_eq!(projects.recent(), [text(&a), text(&b)]);
    }

    #[test]
    fn the_recent_list_keeps_the_newest_ten_files() {
        let fixture = Fixture::new();
        let projects = Projects::new(None);
        projects.start(fixture.project());
        let files: Vec<PathBuf> = (0..12)
            .map(|n| fixture.path(&format!("p{n:02}.vcproj")))
            .collect();

        for file in &files {
            projects.save_as(file).unwrap();
        }

        assert_eq!(RECENT_LIMIT, 10);
        let newest_first: Vec<String> = files.iter().rev().take(10).map(|f| text(f)).collect();
        assert_eq!(projects.recent(), newest_first);
    }

    #[test]
    fn recent_at_gives_the_file_at_an_index_and_none_past_the_end() {
        let fixture = Fixture::new();
        let (a, b) = (fixture.path("a.vcproj"), fixture.path("b.vcproj"));
        let projects = Projects::new(None);
        projects.start(fixture.project());
        projects.save_as(&a).unwrap();
        projects.save_as(&b).unwrap();

        assert_eq!(projects.recent_at(0), Some(b));
        assert_eq!(projects.recent_at(1), Some(a));
        assert_eq!(projects.recent_at(2), None);
    }

    #[test]
    fn with_a_config_folder_the_recent_list_survives_a_restart() {
        let fixture = Fixture::new();
        let config = tempfile::tempdir().unwrap();
        let (a, b) = (fixture.path("a.vcproj"), fixture.path("b.vcproj"));
        let projects = Projects::new(Some(config.path().to_path_buf()));
        projects.start(fixture.project());
        projects.save_as(&a).unwrap();
        projects.save_as(&b).unwrap();
        drop(projects);

        let restarted = Projects::new(Some(config.path().to_path_buf()));

        assert_eq!(RECENT_FILE, "recent-projects.json");
        assert!(config.path().join(RECENT_FILE).is_file());
        assert_eq!(restarted.recent(), [text(&b), text(&a)]);
        assert_eq!(restarted.current(), None);
    }

    #[test]
    fn a_damaged_recent_file_gives_an_empty_list() {
        let config = tempfile::tempdir().unwrap();
        fs::write(config.path().join(RECENT_FILE), "{ not json").unwrap();

        let projects = Projects::new(Some(config.path().to_path_buf()));

        assert_eq!(projects.recent(), Vec::<String>::new());
    }

    #[test]
    fn relative_paths_and_entries_that_are_not_text_are_left_out() {
        let fixture = Fixture::new();
        let config = tempfile::tempdir().unwrap();
        let (a, b) = (fixture.path("a.vcproj"), fixture.path("b.vcproj"));
        let list = serde_json::json!([text(&a), "relative/c.vcproj", 42, null, text(&b)]);
        fs::write(config.path().join(RECENT_FILE), list.to_string()).unwrap();

        let projects = Projects::new(Some(config.path().to_path_buf()));

        assert_eq!(projects.recent(), [text(&a), text(&b)]);
        assert_eq!(projects.recent_at(1), Some(b));
    }
}
