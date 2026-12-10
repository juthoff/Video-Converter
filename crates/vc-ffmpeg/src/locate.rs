//! Finding ffmpeg and ffprobe, and checking that they are new enough and complete enough.
//!
//! The search order is: the copy bundled with the app, the folder from the settings, `PATH`.
//! The first place that has the programs is the one that is used. If that copy turns out to be
//! too old or broken, that is reported; the search does not quietly move on to the next place,
//! because the user would then run an FFmpeg they did not choose without knowing it.

use std::env;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::encoders::{missing_encoders, parse_encoders};
use crate::error::FfmpegError;
use crate::run::Runner;
use crate::version::{parse_version, BuildVersion, MIN_VERSION};

/// Where the FFmpeg in use came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Shipped with the app, next to its executable.
    Bundled,
    /// The folder the user set in the settings.
    Settings,
    /// A folder on `PATH`.
    Path,
}

impl Source {
    /// The name the UI gets. Mirrored in `ui/src/backend.ts`.
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Bundled => "bundled",
            Source::Settings => "settings",
            Source::Path => "path",
        }
    }
}

/// The places to look in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchEnv {
    /// The folder of the app's own executable, where release builds carry their FFmpeg.
    pub bundled_dir: Option<PathBuf>,
    /// The folder the user configured, if any.
    pub settings_dir: Option<PathBuf>,
    /// The folders of `PATH`, in order.
    pub path_dirs: Vec<PathBuf>,
}

/// Where Homebrew installs programs, on Apple silicon and on Intel Macs.
const HOMEBREW_DIRS: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];

impl SearchEnv {
    /// The folders of the `PATH` value `path`.
    ///
    /// An app started from the Finder or the Dock does not get the shell's `PATH`, only
    /// `/usr/bin:/bin:/usr/sbin:/sbin`, so a Homebrew FFmpeg would never be found. On macOS the
    /// Homebrew folders are therefore searched after `PATH`.
    ///
    /// Empty and relative entries are dropped. They mean "the current folder", and the app must
    /// not run an `ffmpeg` that merely lies in the folder it was started from.
    pub fn path_dirs_from(path: Option<&OsStr>, macos: bool) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        if let Some(path) = path {
            push_new(
                &mut dirs,
                env::split_paths(path).filter(|dir| dir.is_absolute()),
            );
        }
        if macos {
            push_new(&mut dirs, HOMEBREW_DIRS.map(PathBuf::from));
        }
        dirs
    }
}

/// Appends the folders of `new` that `dirs` does not have yet, keeping the order.
fn push_new(dirs: &mut Vec<PathBuf>, new: impl IntoIterator<Item = PathBuf>) {
    for dir in new {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
}

/// One of the two programs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tool {
    pub path: PathBuf,
    /// The version as the program prints it, for example `9.1` or `N-118193-gabc1234`.
    pub version: String,
}

/// The ffmpeg and ffprobe the app uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toolchain {
    pub source: Source,
    pub ffmpeg: Tool,
    pub ffprobe: Tool,
    /// Whether this FFmpeg can turn HDR video into normal video ([`TONE_MAPPING_FILTERS`]).
    pub tone_mapping: bool,
}

/// The filters that turning HDR video into normal video takes. Not every FFmpeg has `zscale`:
/// Homebrew's does not.
const TONE_MAPPING_FILTERS: [&str; 2] = ["zscale", "tonemap"];

/// Whether `ffmpeg -filters` printed all of [`TONE_MAPPING_FILTERS`]: one row per filter, which
/// starts with some flags and the name.
fn lists_tone_mapping(filters: &str) -> bool {
    let listed = |wanted: &str| {
        filters
            .lines()
            .any(|row| row.split_whitespace().nth(1) == Some(wanted))
    };
    TONE_MAPPING_FILTERS.into_iter().all(listed)
}

/// The path of `tool` in `dir`, if there is such a file.
fn tool_in(dir: &Path, tool: &str) -> Option<PathBuf> {
    let path = dir.join(format!("{tool}{}", env::consts::EXE_SUFFIX));
    path.is_file().then_some(path)
}

fn both_in(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    Some((tool_in(dir, "ffmpeg")?, tool_in(dir, "ffprobe")?))
}

/// Picks the place to use, without running anything.
fn find(search: &SearchEnv) -> Result<(Source, PathBuf, PathBuf), FfmpegError> {
    // A development build has no bundled copy; that is normal and not worth a word.
    if let Some((ffmpeg, ffprobe)) = search.bundled_dir.as_deref().and_then(both_in) {
        return Ok((Source::Bundled, ffmpeg, ffprobe));
    }
    // A folder the user set is a decision: if it is wrong, say so instead of using another.
    if let Some(dir) = &search.settings_dir {
        return match both_in(dir) {
            Some((ffmpeg, ffprobe)) => Ok((Source::Settings, ffmpeg, ffprobe)),
            None => Err(FfmpegError::NotFound {
                settings_dir: Some(dir.clone()),
                searched: vec![dir.clone()],
            }),
        };
    }
    // PATH counts as one place: as in a shell, each program is its first hit there, so the two
    // may come from different folders. Only the bundled and settings folders must hold both.
    let on_path = |tool| search.path_dirs.iter().find_map(|dir| tool_in(dir, tool));
    if let (Some(ffmpeg), Some(ffprobe)) = (on_path("ffmpeg"), on_path("ffprobe")) {
        return Ok((Source::Path, ffmpeg, ffprobe));
    }
    let mut searched = Vec::new();
    push_new(
        &mut searched,
        search.bundled_dir.iter().chain(&search.path_dirs).cloned(),
    );
    Err(FfmpegError::NotFound {
        settings_dir: None,
        searched,
    })
}

/// How much of a program's unexpected output is kept as the reason. Enough to recognise what
/// answered instead of FFmpeg; the rest would only bloat the log and the error.
const MAX_REASON_CHARS: usize = 2000;

fn unusable(path: &Path, reason: &str) -> FfmpegError {
    FfmpegError::Unusable {
        path: path.to_owned(),
        reason: reason.chars().take(MAX_REASON_CHARS).collect(),
    }
}

/// Runs `path` with `args` and returns what it printed. Not starting, and not exiting with
/// success, both mean the file is not a usable FFmpeg.
fn ask(runner: &dyn Runner, path: &Path, args: &[&str]) -> Result<String, FfmpegError> {
    let output = runner
        .run(path, args)
        .map_err(|error| unusable(path, &error.to_string()))?;
    if !output.success {
        let said = [&output.stderr, &output.stdout]
            .into_iter()
            .find(|text| !text.trim().is_empty())
            .map_or(
                "It exited with an error and printed nothing.",
                String::as_str,
            );
        return Err(unusable(path, said));
    }
    Ok(output.stdout)
}

/// Asks the program at `path` for its version and checks it against [`MIN_VERSION`].
fn check_version(
    tool: &'static str,
    path: PathBuf,
    runner: &dyn Runner,
) -> Result<Tool, FfmpegError> {
    let answer = ask(runner, &path, &["-version"])?;
    let Some((token, version)) =
        parse_version(&answer).and_then(|token| Some((token, BuildVersion::parse(token)?)))
    else {
        return Err(unusable(&path, &answer));
    };
    if !version.meets(MIN_VERSION) {
        return Err(FfmpegError::TooOld {
            tool,
            path,
            found: token.to_owned(),
            minimum: MIN_VERSION,
        });
    }
    Ok(Tool {
        version: token.to_owned(),
        path,
    })
}

/// Finds ffmpeg and ffprobe and makes sure the app can work with them.
///
/// The error says what is wrong and how to fix it; see the module documentation for the search
/// order.
pub fn locate(search: &SearchEnv, runner: &dyn Runner) -> Result<Toolchain, FfmpegError> {
    let (source, ffmpeg, ffprobe) = find(search)?;
    let ffmpeg = check_version("ffmpeg", ffmpeg, runner)?;
    let ffprobe = check_version("ffprobe", ffprobe, runner)?;

    let encoders = ask(runner, &ffmpeg.path, &["-hide_banner", "-encoders"])?;
    if parse_encoders(&encoders).is_empty() {
        // Every FFmpeg has dozens of encoders. A list without any is not a build that lacks
        // two of them but an answer that could not be read.
        let reason = format!("`ffmpeg -encoders` listed no encoders. It printed:\n{encoders}");
        return Err(unusable(&ffmpeg.path, &reason));
    }
    let missing = missing_encoders(&encoders);
    if !missing.is_empty() {
        return Err(FfmpegError::MissingEncoders {
            path: ffmpeg.path,
            missing,
        });
    }

    // Only the look of some previews depends on it, so an FFmpeg that does not say is no error.
    let filters = ask(runner, &ffmpeg.path, &["-hide_banner", "-filters"]);
    let tone_mapping = filters.is_ok_and(|filters| lists_tone_mapping(&filters));

    Ok(Toolchain {
        source,
        ffmpeg,
        ffprobe,
        tone_mapping,
    })
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (no real FFmpeg; `FakeRunner` answers instead):
    //! 1. A bundled copy wins over the settings folder and PATH: `source`, both `path`s, version.
    //! 2. A bundled folder with ffmpeg but no ffprobe is skipped silently: `source`, both
    //!    `path`s, programs run.
    //! 3. The settings folder wins over PATH: `source`, both `path`s, version.
    //! 4. A settings folder missing a tool is NotFound naming it, and PATH is not tried:
    //!    error variant, `settings_dir`, programs run.
    //! 5. PATH is searched in order, ffmpeg and ffprobe may come from different folders, and
    //!    folders that do not exist are passed over: the whole `Toolchain`.
    //! 6. Nothing anywhere is NotFound listing the folders searched: error variant,
    //!    `settings_dir`, `searched`, programs run.
    //! 7. An empty search is NotFound with nothing searched: error variant, `searched`.
    //! 8. ffmpeg below the minimum is TooOld: `tool`, `path`, `found`, `minimum`.
    //! 9. ffprobe below the minimum is TooOld even when ffmpeg is fine: `tool`, `path`, `found`.
    //! 10. A git build is accepted and keeps its raw token: `source`, both `version`s.
    //! 11. A tool whose `-version` prints garbage, exits non-zero or cannot be started is
    //!     Unusable: error variant, `path`.
    //! 12. ffmpeg without libx264 is MissingEncoders: `path`, `missing`.
    //! 13. A too-old bundled copy is reported, not skipped for a good copy on PATH: error
    //!     variant, `path`, programs run.
    //! 14. A broken copy in the settings folder is reported, not skipped for PATH: error variant,
    //!     `path`, programs run.
    //! 15. The happy path returns the source, both paths and the raw version tokens: the whole
    //!     `Toolchain`.
    //! 16. Each source has a fixed name: `Source::as_str()`.
    //! 17. PATH is split with the platform separator, in order; no PATH gives no folders:
    //!     `SearchEnv::path_dirs_from()`.
    //! 18. On macOS the Homebrew folders are appended; ones already on PATH are not added again
    //!     (Unix only): `path_dirs_from()`.
    //! 19. Empty and relative PATH entries are dropped: `path_dirs_from()`.
    //! 20. A folder listed twice in PATH is kept once, at its first place: `path_dirs_from()`.
    //! 21. ffmpeg whose `-encoders` run fails or cannot start is Unusable: error variant, `path`,
    //!     `reason` carries the explanation.
    //! 22. The reason keeps at most 2000 characters, cut at a character, not a byte; shorter
    //!     answers are kept whole: `reason`.
    //! 23. NotFound lists each folder once, the bundled one first, even when it is also on PATH:
    //!     `searched`.
    //! 24. An FFmpeg with both filters that tone mapping takes can do it, one without either, or
    //!     that only speaks of them elsewhere, cannot: `tone_mapping`.
    //! 25. An FFmpeg that does not say which filters it has is used all the same: `tone_mapping`.

    use super::*;
    use crate::error::FfmpegError;
    use crate::run::{Output, Runner};
    use crate::version::MIN_VERSION;
    use std::collections::HashMap;
    use std::env::consts::EXE_SUFFIX;
    use std::ffi::OsString;
    use std::fs;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use tempfile::TempDir;

    fn exe(tool: &str) -> String {
        format!("{tool}{EXE_SUFFIX}")
    }

    /// A new folder holding an empty file for each of `tools`, named as on this platform.
    fn dir_with(tools: &[&str]) -> TempDir {
        let dir = tempfile::tempdir().unwrap();
        for tool in tools {
            fs::write(dir.path().join(exe(tool)), "").unwrap();
        }
        dir
    }

    fn ffmpeg_in(dir: &TempDir) -> PathBuf {
        dir.path().join(exe("ffmpeg"))
    }

    fn ffprobe_in(dir: &TempDir) -> PathBuf {
        dir.path().join(exe("ffprobe"))
    }

    fn search(
        bundled: Option<&TempDir>,
        settings: Option<&TempDir>,
        path: &[&TempDir],
    ) -> SearchEnv {
        SearchEnv {
            bundled_dir: bundled.map(|dir| dir.path().to_owned()),
            settings_dir: settings.map(|dir| dir.path().to_owned()),
            path_dirs: path.iter().map(|dir| dir.path().to_owned()).collect(),
        }
    }

    /// What a fake program answers to `-version`.
    #[derive(Debug, Clone, Copy)]
    enum Reply {
        /// Prints the usual `<tool> version <token> Copyright …` line.
        Version(&'static str),
        /// Exits 0 but prints something that is not a version line.
        Garbage,
        /// Exits 0 and prints exactly this text.
        Prints(&'static str),
        /// Exits non-zero with an error on stderr.
        Fails,
        /// Cannot be started at all.
        CannotStart,
    }

    struct FakeProgram {
        reply: Reply,
        encoders: Vec<&'static str>,
        /// Answers `-encoders` with this instead of listing `encoders`.
        encoders_reply: Option<Reply>,
        /// What it answers `-filters`: at first a list without any.
        filters_reply: Reply,
    }

    /// Answers `-version`, `-hide_banner -encoders` and `-hide_banner -filters` for the programs
    /// registered with it, and records every program it is asked to run. Any other program cannot
    /// be started.
    struct FakeRunner {
        programs: HashMap<PathBuf, FakeProgram>,
        calls: Mutex<Vec<PathBuf>>,
    }

    impl FakeRunner {
        fn new() -> Self {
            Self {
                programs: HashMap::new(),
                calls: Mutex::new(Vec::new()),
            }
        }

        /// Registers one program, listing every required encoder.
        fn program(mut self, path: PathBuf, reply: Reply) -> Self {
            let encoders = vec!["aac", "libx264"];
            let program = FakeProgram {
                reply,
                encoders,
                encoders_reply: None,
                filters_reply: Reply::Prints("Filters:\n"),
            };
            self.programs.insert(path, program);
            self
        }

        /// Registers ffmpeg and ffprobe of `dir`, both answering `reply`.
        fn tools(self, dir: &TempDir, reply: Reply) -> Self {
            self.program(ffmpeg_in(dir), reply)
                .program(ffprobe_in(dir), reply)
        }

        /// Replaces the encoders an already registered program lists.
        fn encoders(mut self, path: &Path, encoders: &[&'static str]) -> Self {
            let program = self.programs.get_mut(path).expect("registered program");
            program.encoders = encoders.to_vec();
            self
        }

        /// Makes an already registered program answer `-encoders` with `reply` instead.
        fn encoders_reply(mut self, path: &Path, reply: Reply) -> Self {
            let program = self.programs.get_mut(path).expect("registered program");
            program.encoders_reply = Some(reply);
            self
        }

        /// Makes an already registered program answer `-filters` with `reply`.
        fn filters_reply(mut self, path: &Path, reply: Reply) -> Self {
            let program = self.programs.get_mut(path).expect("registered program");
            program.filters_reply = reply;
            self
        }

        fn programs_run(&self) -> Vec<PathBuf> {
            self.calls.lock().unwrap().clone()
        }
    }

    fn output(success: bool, stdout: &str, stderr: &str) -> Output {
        Output {
            success,
            stdout: stdout.to_owned(),
            stderr: stderr.to_owned(),
        }
    }

    /// What the fake program `tool` leaves behind when it answers `reply`.
    fn answer(tool: &str, reply: Reply) -> io::Result<Output> {
        match reply {
            Reply::Version(token) => {
                let stdout = format!(
                    "{tool} version {token} Copyright (c) 2000-2026 the FFmpeg developers\n\
                     built with Apple clang version 17.0.0\n"
                );
                Ok(output(true, &stdout, ""))
            }
            Reply::Garbage => Ok(output(true, "Usage: not-ffmpeg [options]\n", "")),
            Reply::Prints(text) => Ok(output(true, text, "")),
            Reply::Fails => Ok(output(
                false,
                "",
                "dyld: Library not loaded: libx264.164.dylib\n",
            )),
            Reply::CannotStart => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "permission denied",
            )),
        }
    }

    /// What `ffmpeg -hide_banner -encoders` prints for a build with `encoders` (and ac3).
    fn encoders_listed(encoders: &[&str]) -> Output {
        let mut stdout = String::from(
            "Encoders:\n V..... = Video\n A..... = Audio\n .....D = Supports direct rendering \
             method 1\n ------\n A....D ac3                  ATSC A/52A (AC-3)\n",
        );
        for name in encoders {
            stdout.push_str(&format!(" V....D {name:<20} test encoder\n"));
        }
        output(true, &stdout, "")
    }

    impl Runner for FakeRunner {
        fn run(&self, program: &Path, args: &[&str]) -> io::Result<Output> {
            self.calls.lock().unwrap().push(program.to_owned());
            let Some(fake) = self.programs.get(program) else {
                let message = format!("no fake program at {program:?}");
                return Err(io::Error::new(io::ErrorKind::NotFound, message));
            };
            let tool = program.file_stem().unwrap().to_string_lossy();
            match args {
                ["-version"] => answer(&tool, fake.reply),
                ["-hide_banner", "-encoders"] => match fake.encoders_reply {
                    Some(reply) => answer(&tool, reply),
                    None => Ok(encoders_listed(&fake.encoders)),
                },
                ["-hide_banner", "-filters"] => answer(&tool, fake.filters_reply),
                other => panic!("{program:?} run with unexpected arguments {other:?}"),
            }
        }
    }

    #[test]
    fn bundled_copy_wins_over_settings_and_path() {
        let bundled = dir_with(&["ffmpeg", "ffprobe"]);
        let settings = dir_with(&["ffmpeg", "ffprobe"]);
        let path = dir_with(&["ffmpeg", "ffprobe"]);
        let runner = FakeRunner::new()
            .tools(&bundled, Reply::Version("7.1"))
            .tools(&settings, Reply::Version("7.0"))
            .tools(&path, Reply::Version("6.1"));
        let env = search(Some(&bundled), Some(&settings), &[&path]);

        let toolchain = locate(&env, &runner).unwrap();

        assert_eq!(toolchain.source, Source::Bundled);
        assert_eq!(toolchain.ffmpeg.path, ffmpeg_in(&bundled));
        assert_eq!(toolchain.ffprobe.path, ffprobe_in(&bundled));
        assert_eq!(toolchain.ffmpeg.version, "7.1");
    }

    #[test]
    fn bundled_dir_without_ffprobe_is_skipped_silently() {
        let bundled = dir_with(&["ffmpeg"]);
        let path = dir_with(&["ffmpeg", "ffprobe"]);
        let runner = FakeRunner::new()
            .program(ffmpeg_in(&bundled), Reply::Version("7.1"))
            .tools(&path, Reply::Version("6.1"));
        let env = search(Some(&bundled), None, &[&path]);

        let toolchain = locate(&env, &runner).unwrap();

        assert_eq!(toolchain.source, Source::Path);
        assert_eq!(toolchain.ffmpeg.path, ffmpeg_in(&path));
        assert_eq!(toolchain.ffprobe.path, ffprobe_in(&path));
        let run = runner.programs_run();
        assert!(!run.contains(&ffmpeg_in(&bundled)), "{run:?}");
    }

    #[test]
    fn settings_folder_wins_over_path() {
        let settings = dir_with(&["ffmpeg", "ffprobe"]);
        let path = dir_with(&["ffmpeg", "ffprobe"]);
        let runner = FakeRunner::new()
            .tools(&settings, Reply::Version("7.0"))
            .tools(&path, Reply::Version("6.1"));
        let env = search(None, Some(&settings), &[&path]);

        let toolchain = locate(&env, &runner).unwrap();

        assert_eq!(toolchain.source, Source::Settings);
        assert_eq!(toolchain.ffmpeg.path, ffmpeg_in(&settings));
        assert_eq!(toolchain.ffprobe.path, ffprobe_in(&settings));
        assert_eq!(toolchain.ffmpeg.version, "7.0");
    }

    #[test]
    fn settings_folder_missing_a_tool_is_not_found_and_path_is_not_tried() {
        let cases: [&[&str]; 3] = [&["ffmpeg"], &["ffprobe"], &[]];
        for present in cases {
            let settings = dir_with(present);
            let path = dir_with(&["ffmpeg", "ffprobe"]);
            let runner = FakeRunner::new().tools(&path, Reply::Version("7.1"));
            let env = search(None, Some(&settings), &[&path]);

            let error = locate(&env, &runner)
                .expect_err("a settings folder without both tools must not fall back to PATH");

            let FfmpegError::NotFound { settings_dir, .. } = &error else {
                panic!("{present:?}: expected NotFound, got {error:?}");
            };
            assert_eq!(
                settings_dir.as_deref(),
                Some(settings.path()),
                "{present:?}"
            );
            assert_eq!(runner.programs_run(), Vec::<PathBuf>::new(), "{present:?}");
        }
    }

    #[test]
    fn path_is_searched_in_order_and_tools_may_come_from_different_folders() {
        let gone = tempfile::tempdir().unwrap();
        let empty = dir_with(&[]);
        let only_ffprobe = dir_with(&["ffprobe"]);
        let both = dir_with(&["ffmpeg", "ffprobe"]);
        let later = dir_with(&["ffmpeg", "ffprobe"]);
        let runner = FakeRunner::new()
            .program(ffprobe_in(&only_ffprobe), Reply::Version("7.1"))
            .tools(&both, Reply::Version("7.0"))
            .tools(&later, Reply::Version("6.1"));
        let env = SearchEnv {
            path_dirs: vec![
                gone.path().join("not-there"),
                empty.path().to_owned(),
                only_ffprobe.path().to_owned(),
                both.path().to_owned(),
                later.path().to_owned(),
            ],
            ..SearchEnv::default()
        };

        let toolchain = locate(&env, &runner).unwrap();

        assert_eq!(
            toolchain,
            Toolchain {
                source: Source::Path,
                ffmpeg: Tool {
                    path: ffmpeg_in(&both),
                    version: "7.0".to_owned(),
                },
                ffprobe: Tool {
                    path: ffprobe_in(&only_ffprobe),
                    version: "7.1".to_owned(),
                },
                tone_mapping: false,
            }
        );
    }

    #[test]
    fn nothing_anywhere_is_not_found_listing_the_folders_searched() {
        let first = dir_with(&[]);
        let second = dir_with(&[]);
        let runner = FakeRunner::new();
        let env = search(None, None, &[&first, &second]);

        let error = locate(&env, &runner).expect_err("there is no ffmpeg anywhere");

        let expected = [first.path().to_owned(), second.path().to_owned()];
        assert!(
            matches!(
                &error,
                FfmpegError::NotFound { settings_dir: None, searched } if *searched == expected
            ),
            "{error:?}"
        );
        assert_eq!(runner.programs_run(), Vec::<PathBuf>::new());
    }

    #[test]
    fn an_empty_search_is_not_found_with_nothing_searched() {
        let error = locate(&SearchEnv::default(), &FakeRunner::new())
            .expect_err("there is nowhere to look");

        assert!(
            matches!(
                &error,
                FfmpegError::NotFound { settings_dir: None, searched } if searched.is_empty()
            ),
            "{error:?}"
        );
    }

    #[test]
    fn ffmpeg_below_the_minimum_is_too_old() {
        let path = dir_with(&["ffmpeg", "ffprobe"]);
        let runner = FakeRunner::new()
            .program(ffmpeg_in(&path), Reply::Version("5.1"))
            .program(ffprobe_in(&path), Reply::Version("7.1"));
        let env = search(None, None, &[&path]);

        let error = locate(&env, &runner).expect_err("5.1 is too old");

        assert!(
            matches!(
                &error,
                FfmpegError::TooOld { tool: "ffmpeg", path: at, found, minimum }
                    if *at == ffmpeg_in(&path) && found == "5.1" && *minimum == MIN_VERSION
            ),
            "{error:?}"
        );
    }

    #[test]
    fn ffprobe_below_the_minimum_is_too_old_even_with_a_good_ffmpeg() {
        let path = dir_with(&["ffmpeg", "ffprobe"]);
        let runner = FakeRunner::new()
            .program(ffmpeg_in(&path), Reply::Version("7.1"))
            .program(ffprobe_in(&path), Reply::Version("5.1"));
        let env = search(None, None, &[&path]);

        let error = locate(&env, &runner).expect_err("5.1 is too old");

        assert!(
            matches!(
                &error,
                FfmpegError::TooOld { tool: "ffprobe", path: at, found, .. }
                    if *at == ffprobe_in(&path) && found == "5.1"
            ),
            "{error:?}"
        );
    }

    #[test]
    fn a_git_build_is_accepted_with_its_raw_token() {
        let path = dir_with(&["ffmpeg", "ffprobe"]);
        let runner = FakeRunner::new().tools(&path, Reply::Version("N-118193-gabc1234"));
        let env = search(None, None, &[&path]);

        let toolchain = locate(&env, &runner).unwrap();

        assert_eq!(toolchain.source, Source::Path);
        assert_eq!(toolchain.ffmpeg.version, "N-118193-gabc1234");
        assert_eq!(toolchain.ffprobe.version, "N-118193-gabc1234");
    }

    #[test]
    fn a_tool_that_does_not_answer_with_a_version_is_unusable() {
        for broken in ["ffmpeg", "ffprobe"] {
            for reply in [Reply::Garbage, Reply::Fails, Reply::CannotStart] {
                let path = dir_with(&["ffmpeg", "ffprobe"]);
                let broken_path = path.path().join(exe(broken));
                let runner = FakeRunner::new()
                    .tools(&path, Reply::Version("7.1"))
                    .program(broken_path.clone(), reply);
                let env = search(None, None, &[&path]);

                let error = locate(&env, &runner).err();

                assert!(
                    matches!(
                        &error,
                        Some(FfmpegError::Unusable { path: at, .. }) if *at == broken_path
                    ),
                    "{broken} answering {reply:?}: {error:?}"
                );
            }
        }
    }

    #[test]
    fn ffmpeg_whose_encoders_run_fails_or_cannot_start_is_unusable() {
        for (reply, explanation) in [
            (Reply::Fails, "Library not loaded"),
            (Reply::CannotStart, "permission denied"),
        ] {
            let path = dir_with(&["ffmpeg", "ffprobe"]);
            let runner = FakeRunner::new()
                .tools(&path, Reply::Version("7.1"))
                .encoders_reply(&ffmpeg_in(&path), reply);
            let env = search(None, None, &[&path]);

            let error = locate(&env, &runner).err();

            assert!(
                matches!(
                    &error,
                    Some(FfmpegError::Unusable { path: at, reason })
                        if *at == ffmpeg_in(&path) && reason.contains(explanation)
                ),
                "-encoders answering {reply:?}: {error:?}"
            );
        }
    }

    #[test]
    fn ffmpeg_that_lists_no_encoders_at_all_is_unusable_not_missing_two() {
        // An answer without a single encoder is not an FFmpeg built without aac and libx264;
        // it is something that does not answer as FFmpeg does.
        for answer in ["", "Encoders:\n"] {
            let path = dir_with(&["ffmpeg", "ffprobe"]);
            let runner = FakeRunner::new()
                .tools(&path, Reply::Version("7.1"))
                .encoders_reply(&ffmpeg_in(&path), Reply::Prints(answer));
            let env = search(None, None, &[&path]);

            let error = locate(&env, &runner).err();

            assert!(
                matches!(
                    &error,
                    Some(FfmpegError::Unusable { path: at, reason })
                        if *at == ffmpeg_in(&path) && !reason.is_empty()
                ),
                "-encoders answering {answer:?}: {error:?}"
            );
        }
    }

    #[test]
    fn the_reason_keeps_at_most_2000_characters_of_the_answer() {
        // "aé€" has characters of one, two and three bytes, so a cut at byte 2000 would land
        // inside an `é` and panic; a cut at character 2000 ends after 666 repeats and "aé".
        let long: &'static str = "aé€".repeat(1000).leak();
        let exactly_2000: &'static str = "é".repeat(2000).leak();
        for (answer, expected) in [
            (long, "aé€".repeat(666) + "aé"),
            (exactly_2000, exactly_2000.to_owned()),
            ("Usage: not-ffmpeg\n", "Usage: not-ffmpeg\n".to_owned()),
        ] {
            let path = dir_with(&["ffmpeg", "ffprobe"]);
            let runner = FakeRunner::new()
                .tools(&path, Reply::Version("7.1"))
                .program(ffmpeg_in(&path), Reply::Prints(answer));
            let env = search(None, None, &[&path]);

            let error = locate(&env, &runner).expect_err("the answer is not a version");

            let FfmpegError::Unusable { reason, .. } = &error else {
                panic!("expected Unusable, got {error:?}");
            };
            assert_eq!(*reason, expected);
            assert!(reason.chars().count() <= 2000, "{}", reason.chars().count());
        }
    }

    #[test]
    fn not_found_lists_each_folder_once_with_the_bundled_one_first() {
        let bundled = dir_with(&[]);
        let other = dir_with(&[]);
        let env = SearchEnv {
            bundled_dir: Some(bundled.path().to_owned()),
            settings_dir: None,
            path_dirs: vec![
                other.path().to_owned(),
                bundled.path().to_owned(),
                other.path().to_owned(),
            ],
        };

        let error = locate(&env, &FakeRunner::new()).expect_err("there is no ffmpeg anywhere");

        let expected = [bundled.path().to_owned(), other.path().to_owned()];
        assert!(
            matches!(
                &error,
                FfmpegError::NotFound { settings_dir: None, searched } if *searched == expected
            ),
            "{error:?}"
        );
    }

    #[test]
    fn ffmpeg_without_libx264_is_missing_encoders() {
        let path = dir_with(&["ffmpeg", "ffprobe"]);
        let runner = FakeRunner::new()
            .tools(&path, Reply::Version("7.1"))
            .encoders(&ffmpeg_in(&path), &["aac"]);
        let env = search(None, None, &[&path]);

        let error = locate(&env, &runner).expect_err("libx264 is missing");

        assert!(
            matches!(
                &error,
                FfmpegError::MissingEncoders { path: at, missing }
                    if *at == ffmpeg_in(&path) && *missing == ["libx264"]
            ),
            "{error:?}"
        );
    }

    #[test]
    fn a_too_old_bundled_copy_is_reported_not_skipped_for_path() {
        let bundled = dir_with(&["ffmpeg", "ffprobe"]);
        let path = dir_with(&["ffmpeg", "ffprobe"]);
        let runner = FakeRunner::new()
            .tools(&bundled, Reply::Version("5.1"))
            .tools(&path, Reply::Version("7.1"));
        let env = search(Some(&bundled), None, &[&path]);

        let error = locate(&env, &runner).expect_err("the bundled copy is too old");

        assert!(
            matches!(
                &error,
                FfmpegError::TooOld { path: at, .. } if at.starts_with(bundled.path())
            ),
            "{error:?}"
        );
        let run = runner.programs_run();
        assert!(
            run.iter()
                .all(|program| program.starts_with(bundled.path())),
            "{run:?}"
        );
    }

    #[test]
    fn a_broken_copy_in_the_settings_folder_is_reported_not_skipped_for_path() {
        let settings = dir_with(&["ffmpeg", "ffprobe"]);
        let path = dir_with(&["ffmpeg", "ffprobe"]);
        let runner = FakeRunner::new()
            .tools(&settings, Reply::Version("7.1"))
            .program(ffmpeg_in(&settings), Reply::Garbage)
            .tools(&path, Reply::Version("7.1"));
        let env = search(None, Some(&settings), &[&path]);

        let error = locate(&env, &runner).expect_err("the settings copy is broken");

        assert!(
            matches!(
                &error,
                FfmpegError::Unusable { path: at, .. } if *at == ffmpeg_in(&settings)
            ),
            "{error:?}"
        );
        let run = runner.programs_run();
        assert!(
            run.iter()
                .all(|program| program.starts_with(settings.path())),
            "{run:?}"
        );
    }

    #[test]
    fn happy_path_returns_source_paths_and_version_tokens() {
        let path = dir_with(&["ffmpeg", "ffprobe"]);
        let runner = FakeRunner::new().tools(&path, Reply::Version("9.1"));
        let env = search(None, None, &[&path]);

        let toolchain = locate(&env, &runner).unwrap();

        assert_eq!(
            toolchain,
            Toolchain {
                source: Source::Path,
                ffmpeg: Tool {
                    path: ffmpeg_in(&path),
                    version: "9.1".to_owned(),
                },
                ffprobe: Tool {
                    path: ffprobe_in(&path),
                    version: "9.1".to_owned(),
                },
                tone_mapping: false,
            }
        );
    }

    #[test]
    fn tone_mapping_takes_both_filters() {
        let path = dir_with(&["ffmpeg", "ffprobe"]);
        let env = search(None, None, &[&path]);
        let without =
            Reply::Prints("Filters:\n T.. tonemap V->V Like zscale.\n .S zscaler V->V X\n");
        for (reply, expected) in [
            (
                Reply::Prints("Filters:\n .S tonemap    V->V   X\r\n TSC zscale     V->V   X\r\n"),
                true,
            ),
            (without, false),
            (Reply::Prints("Filters:\n .S zscale     V->V   X\n"), false),
            (Reply::Fails, false),
            (Reply::CannotStart, false),
        ] {
            let runner = FakeRunner::new()
                .tools(&path, Reply::Version("9.1"))
                .filters_reply(&ffmpeg_in(&path), reply);

            let toolchain = locate(&env, &runner).unwrap();

            assert_eq!(toolchain.tone_mapping, expected, "{reply:?}");
        }
    }

    #[test]
    fn each_source_has_a_fixed_name() {
        for (source, name) in [
            (Source::Bundled, "bundled"),
            (Source::Settings, "settings"),
            (Source::Path, "path"),
        ] {
            assert_eq!(source.as_str(), name, "{source:?}");
        }
    }

    /// `dir` as an absolute path on this platform: as is, or on drive `C:` on Windows, where
    /// `/usr/bin` has no drive and therefore counts as relative.
    fn absolute(dir: &str) -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(format!("C:{}", dir.replace('/', "\\")))
        } else {
            PathBuf::from(dir)
        }
    }

    /// A `PATH` value made of `dirs`, each made absolute on this platform.
    fn joined(dirs: &[&str]) -> OsString {
        std::env::join_paths(dirs.iter().map(|dir| absolute(dir))).unwrap()
    }

    fn dirs(dirs: &[&str]) -> Vec<PathBuf> {
        dirs.iter().map(|dir| absolute(dir)).collect()
    }

    #[test]
    fn path_is_split_in_order_with_the_platform_separator() {
        let path = joined(&["/usr/bin", "/bin", "/opt/my tools/bin"]);

        assert_eq!(
            SearchEnv::path_dirs_from(Some(path.as_os_str()), false),
            dirs(&["/usr/bin", "/bin", "/opt/my tools/bin"])
        );
        assert_eq!(
            SearchEnv::path_dirs_from(None, false),
            Vec::<PathBuf>::new()
        );
    }

    #[test]
    fn a_folder_listed_twice_in_path_is_kept_once_at_its_first_place() {
        let path = joined(&["/usr/bin", "/bin", "/usr/bin", "/opt/tools", "/bin"]);

        assert_eq!(
            SearchEnv::path_dirs_from(Some(path.as_os_str()), false),
            dirs(&["/usr/bin", "/bin", "/opt/tools"])
        );
    }

    #[test]
    fn empty_and_relative_path_entries_are_dropped() {
        // An empty or relative entry means "the current folder", wherever the app was started.
        let absolute = env::temp_dir();
        let path = env::join_paths([
            Path::new(""),
            absolute.as_path(),
            Path::new("."),
            Path::new("bin"),
        ])
        .unwrap();

        assert_eq!(
            SearchEnv::path_dirs_from(Some(path.as_os_str()), false),
            vec![absolute]
        );
    }

    #[test]
    fn on_macos_the_homebrew_folders_are_appended() {
        let homebrew = [
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
        ];
        for (path, expected) in [
            (
                Some(joined(&["/usr/bin", "/bin"])),
                [dirs(&["/usr/bin", "/bin"]), homebrew.to_vec()].concat(),
            ),
            (None, homebrew.to_vec()),
        ] {
            assert_eq!(
                SearchEnv::path_dirs_from(path.as_deref(), true),
                expected,
                "{path:?}"
            );
        }
    }

    /// The Homebrew folders are absolute only on Unix; on Windows `macos` is never true.
    #[cfg(unix)]
    #[test]
    fn homebrew_folders_already_on_path_are_not_added_again() {
        for (path, expected) in [
            (
                Some(joined(&["/usr/local/bin", "/usr/bin"])),
                dirs(&["/usr/local/bin", "/usr/bin", "/opt/homebrew/bin"]),
            ),
            (
                Some(joined(&["/opt/homebrew/bin", "/usr/local/bin"])),
                dirs(&["/opt/homebrew/bin", "/usr/local/bin"]),
            ),
        ] {
            assert_eq!(
                SearchEnv::path_dirs_from(path.as_deref(), true),
                expected,
                "{path:?}"
            );
        }
    }
}
