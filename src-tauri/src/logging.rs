//! The app log: JSON lines in daily files, of which only the newest few are kept.

use std::fs;
use std::io;
use std::path::Path;

use tracing::Subscriber;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::fmt::MakeWriter;

/// Log files are named `video-converter.<YYYY-MM-DD>.log`.
pub const LOG_FILE_PREFIX: &str = "video-converter";
const LOG_FILE_SUFFIX: &str = "log";

/// A week of daily files: enough to look back after a bug report, small enough to never matter.
pub const MAX_LOG_FILES: usize = 7;

/// Opens today's log file in `log_dir`, creating the directory if needed.
///
/// A new file starts each day (UTC). Old files are removed here, at start, so that at most
/// [`MAX_LOG_FILES`] remain. An app that stays open past midnight goes one file over until its
/// next start.
pub fn appender(log_dir: &Path) -> io::Result<RollingFileAppender> {
    fs::create_dir_all(log_dir)?;
    let appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix(LOG_FILE_PREFIX)
        .filename_suffix(LOG_FILE_SUFFIX)
        .build(log_dir)
        .map_err(io::Error::other)?;
    // Old files are removed here and not by tracing-appender's `max_log_files`: that goes by
    // the files' creation time, which says nothing about files that were copied or restored
    // together, and it removed arbitrary ones on Linux. The date in the name is what counts.
    // A file that cannot be removed (still open elsewhere, for example) is no reason to run
    // without a log, so a failure here is ignored.
    // Must stay after `build`, which creates today's file: it has to count towards the limit.
    let _ = remove_old_log_files(log_dir);
    Ok(appender)
}

/// Deletes the oldest log files until [`MAX_LOG_FILES`] are left. Other files are not touched.
fn remove_old_log_files(log_dir: &Path) -> io::Result<()> {
    let prefix = format!("{LOG_FILE_PREFIX}.");
    let suffix = format!(".{LOG_FILE_SUFFIX}");
    let mut log_files = Vec::new();
    for entry in fs::read_dir(log_dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let is_log = name
            .to_str()
            .is_some_and(|name| name.starts_with(&prefix) && name.ends_with(&suffix));
        if is_log && entry.file_type()?.is_file() {
            log_files.push(entry.path());
        }
    }
    // The date in the name sorts the same way as the age.
    log_files.sort();
    let excess = log_files.len().saturating_sub(MAX_LOG_FILES);
    // One file that cannot be removed must not keep the newer excess files alive.
    for old in &log_files[..excess] {
        let _ = fs::remove_file(old);
    }
    Ok(())
}

/// A subscriber that writes each event as one JSON line to `writer`.
pub fn subscriber<W>(writer: W) -> impl Subscriber + Send + Sync
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    tracing_subscriber::fmt()
        .json()
        // DEBUG and TRACE events are dropped: the file is for bug reports, not for tracing.
        .with_max_level(tracing::Level::INFO)
        .with_ansi(false)
        .with_writer(writer)
        .finish()
}

/// Makes `log_dir` the destination of everything the app logs from now on.
///
/// Lines are written by a background thread; they are flushed when the returned guard is
/// dropped, so keep it for the lifetime of the app.
pub fn init(log_dir: &Path) -> io::Result<WorkerGuard> {
    let (writer, guard) = tracing_appender::non_blocking(appender(log_dir)?);
    tracing::subscriber::set_global_default(subscriber(writer)).map_err(io::Error::other)?;
    Ok(guard)
}

/// `text` with the user's home folder written as `~`, so that a log someone attaches to a bug
/// report does not name their account.
pub fn without_home(text: &str, home: Option<&Path>) -> String {
    match home.map(|home| home.to_string_lossy()) {
        Some(home) if home.len() > 1 => text.replace(home.as_ref(), "~"),
        _ => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check:
    //! 1. An event becomes one JSON line in a daily file: number and names of
    //!    `video-converter.<YYYY-MM-DD>.log` files, number of lines, `level`, `message`, `job`.
    //! 2. A missing nested log dir is created: the dir exists, one log file in it.
    //! 3. Old log files are deleted, other files are left alone: number of log files, which dated
    //!    files remain, `other.txt` still present.
    //! 4. The retention limit and file prefix are pinned: `MAX_LOG_FILES`, `LOG_FILE_PREFIX`.
    //! 5. Old-file removal keeps exactly the newest seven at and around the limit: names left in
    //!    the dir for 6, 7, 8 and 9 dated files.
    //! 6. Directories named like log files are neither counted nor removed: names left in the dir.
    //! 7. Files with other names are neither counted nor removed: names left in the dir.
    //! 8. The home folder becomes `~` in text for a log; without a home, or with `/` as home, the
    //!    text stays as it is: returned text.
    //!
    //! Scenarios 5-7 call `remove_old_log_files` directly: through `appender` the rule would mix
    //! with today's file, whose name depends on the clock.

    use super::*;
    use serde_json::{json, Value};

    /// `video-converter.2000-01-<day>.log`: older than any file `appender` creates today.
    fn dated_log(day: u32) -> String {
        format!("video-converter.2000-01-{day:02}.log")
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

    /// Names of the files in `dir` that look like app logs, sorted.
    fn log_files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.starts_with("video-converter.") && name.ends_with(".log"))
            .collect();
        names.sort();
        names
    }

    /// Whether `name` is `video-converter.<YYYY-MM-DD>.log`.
    fn is_daily_log_name(name: &str) -> bool {
        let Some(date) = name
            .strip_prefix("video-converter.")
            .and_then(|rest| rest.strip_suffix(".log"))
        else {
            return false;
        };
        date.len() == 10
            && date.char_indices().all(|(i, c)| match i {
                4 | 7 => c == '-',
                _ => c.is_ascii_digit(),
            })
    }

    /// Looks `key` up at the top level of a log line or under its `fields`.
    fn field<'a>(line: &'a Value, key: &str) -> Option<&'a Value> {
        line.get(key)
            .or_else(|| line.get("fields").and_then(|fields| fields.get(key)))
    }

    fn log_export_started(log_dir: &Path) {
        let writer = appender(log_dir).unwrap();
        tracing::subscriber::with_default(subscriber(writer), || {
            tracing::info!(job = "j1", "export started");
        });
    }

    #[test]
    fn an_event_becomes_one_json_line_in_a_daily_file() {
        let dir = tempfile::tempdir().unwrap();

        log_export_started(dir.path());

        let files = log_files(dir.path());
        assert_eq!(files.len(), 1, "{files:?}");
        assert!(is_daily_log_name(&files[0]), "{}", files[0]);
        let content = fs::read_to_string(dir.path().join(&files[0])).unwrap();
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 1, "{content}");
        let line: Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(field(&line, "level"), Some(&json!("INFO")), "{line}");
        assert_eq!(
            field(&line, "message"),
            Some(&json!("export started")),
            "{line}"
        );
        assert_eq!(field(&line, "job"), Some(&json!("j1")), "{line}");
    }

    #[test]
    fn creates_a_missing_nested_log_dir() {
        let dir = tempfile::tempdir().unwrap();
        let log_dir = dir.path().join("Video Converter").join("logs");

        log_export_started(&log_dir);

        assert!(log_dir.is_dir());
        assert_eq!(log_files(&log_dir).len(), 1);
    }

    #[test]
    fn keeps_only_the_newest_log_files_and_leaves_other_files_alone() {
        let dir = tempfile::tempdir().unwrap();
        let old: Vec<String> = (1..=10)
            .map(|day| format!("video-converter.2026-01-{day:02}.log"))
            .collect();
        for name in &old {
            fs::write(dir.path().join(name), "{}\n").unwrap();
        }
        fs::write(dir.path().join("other.txt"), "keep me").unwrap();

        log_export_started(dir.path());

        let files = log_files(dir.path());
        assert!(files.len() <= MAX_LOG_FILES, "{files:?}");
        let kept: Vec<&String> = old.iter().filter(|name| files.contains(name)).collect();
        assert!(!kept.is_empty(), "{files:?}");
        assert_eq!(
            kept,
            old[old.len() - kept.len()..].iter().collect::<Vec<_>>(),
            "only the newest old files may remain: {files:?}"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("other.txt")).unwrap(),
            "keep me"
        );
    }

    #[test]
    fn keeps_at_most_seven_log_files_named_video_converter() {
        assert_eq!(MAX_LOG_FILES, 7);
        assert_eq!(LOG_FILE_PREFIX, "video-converter");
    }

    #[test]
    fn removal_keeps_exactly_the_newest_seven_log_files() {
        // Names left in the dir: nothing is removed up to the limit, only the oldest beyond it.
        for count in [6, 7, 8, 9] {
            let dir = tempfile::tempdir().unwrap();
            for day in 1..=count {
                fs::write(dir.path().join(dated_log(day)), "").unwrap();
            }

            remove_old_log_files(dir.path()).unwrap();

            let newest_seven: Vec<String> = (count.saturating_sub(7) + 1..=count)
                .map(dated_log)
                .collect();
            assert_eq!(entries(dir.path()), newest_seven, "{count} files");
        }
    }

    #[test]
    fn removal_neither_counts_nor_removes_directories_named_like_log_files() {
        // Names left in the dir: the newest-sorting entry is a directory, so counting it would
        // remove the oldest file.
        let dir = tempfile::tempdir().unwrap();
        for day in 1..=7 {
            fs::write(dir.path().join(dated_log(day)), "").unwrap();
        }
        fs::create_dir(dir.path().join(dated_log(31))).unwrap();
        let before = entries(dir.path());

        remove_old_log_files(dir.path()).unwrap();

        assert_eq!(entries(dir.path()), before);
    }

    #[test]
    fn removal_neither_counts_nor_removes_files_with_other_names() {
        // Names left in the dir: the other files sort before the log files, so counting them
        // would remove them and more log files than the one beyond the limit.
        let dir = tempfile::tempdir().unwrap();
        let others = [
            "app.2000-01-01.log",
            "other.txt",
            "video-converter-2000-01-01.log",
            "video-converter.2000-01-01.log.bak",
            "video-converter.2000-01-02.txt",
        ];
        for name in others {
            fs::write(dir.path().join(name), "keep me").unwrap();
        }
        for day in 11..=18 {
            fs::write(dir.path().join(dated_log(day)), "").unwrap();
        }

        remove_old_log_files(dir.path()).unwrap();

        let mut expected: Vec<String> = others.iter().map(|name| name.to_string()).collect();
        expected.extend((12..=18).map(dated_log));
        expected.sort();
        assert_eq!(entries(dir.path()), expected);
    }

    #[test]
    fn the_home_folder_becomes_a_tilde() {
        let said = "/Users/ann/Films/a.mkv: Invalid data\n/Users/ann/Films/a.mp4";
        let home = Path::new("/Users/ann");

        assert_eq!(
            without_home(said, Some(home)),
            "~/Films/a.mkv: Invalid data\n~/Films/a.mp4"
        );
        assert_eq!(without_home(said, None), said);
        assert_eq!(without_home(said, Some(Path::new("/"))), said);
    }
}
