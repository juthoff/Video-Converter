//! The project: a source file plus a description of the result (ADR 0006).
//!
//! Editing never touches the source. Every operation returns a new [`Project`], so undo is a
//! matter of keeping the earlier ones ([`History`]). Nothing here is written to disk; a project
//! becomes a file only when it is saved, and media only when it is exported.
//!
//! Times are seconds of the source, as everywhere in this crate.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::export::Choices;
use crate::media::Chapter;

/// Two times closer than this are the same boundary, so no section is ever this short.
pub const SAME_TIME: f64 = 1e-6;

/// How many earlier states [`History`] keeps for undo.
pub const UNDO_STEPS: usize = 200;

/// The file a project edits, with what it looked like when the project was made: a source that
/// was replaced or edited since has another size or modification time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceRef {
    pub path: PathBuf,
    pub size: u64,
    /// Milliseconds since the Unix epoch, as `preview::cache_key` takes it.
    pub modified_ms: u64,
}

/// A stretch of the source, kept in the result or removed from it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Section {
    pub start: f64,
    pub end: f64,
    pub kept: bool,
}

/// A stretch of time, `start` before `end`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Range {
    pub start: f64,
    pub end: f64,
}

/// Where cuts may land.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Snap {
    /// On keyframes: the export copies everything (ADR 0005).
    #[default]
    Keyframe,
    /// On any frame: the edges of each cut are encoded again.
    ExactFrame,
}

/// A change to a tag of the result. `value: None` removes the tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagChange {
    pub key: String,
    pub value: Option<String>,
}

/// The sections of the source, in order, without gaps, from 0 to its length.
///
/// INVARIANT: `sections` is never empty, the first starts at 0, the last ends at the length,
/// each starts where the one before ends, none is shorter than [`SAME_TIME`], and at least one
/// is kept. Two neighbours may both be kept: that is a split the user made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", try_from = "SavedEditList")]
pub struct EditList {
    sections: Vec<Section>,
}

/// An edit list as read from JSON, before its invariant is checked: reading goes through
/// [`EditList::from_sections`], so a damaged file cannot make an `EditList` that breaks it.
// Must read the shape `EditList` writes: keep its fields and serde attributes in step, or saved
// projects stop loading.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedEditList {
    sections: Vec<Section>,
}

impl TryFrom<SavedEditList> for EditList {
    type Error = CoreError;

    fn try_from(saved: SavedEditList) -> Result<EditList, CoreError> {
        EditList::from_sections(saved.sections)
    }
}

/// A source file plus everything that describes the result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub source: SourceRef,
    /// Also holds the length of the source: [`EditList::duration`].
    pub edits: EditList,
    /// The chapters of the result, in source time.
    // A file may leave out what it has nothing of (`project_file`).
    #[serde(default)]
    pub chapters: Vec<Chapter>,
    #[serde(default)]
    pub tags: Vec<TagChange>,
    /// Track choices and export settings.
    #[serde(default)]
    pub choices: Choices,
    #[serde(default)]
    pub snap: Snap,
}

impl EditList {
    /// One kept section over the whole of a source `duration` seconds long.
    ///
    /// Fails with [`CoreError::InvalidArgument`] for a length that is not finite or shorter than
    /// [`SAME_TIME`].
    pub fn whole(duration: f64) -> Result<EditList, CoreError> {
        if !(duration.is_finite() && duration >= SAME_TIME) {
            return Err(invalid(format!(
                "A film {duration} s long cannot be edited."
            )));
        }
        Ok(EditList {
            sections: vec![Section {
                start: 0.0,
                end: duration,
                kept: true,
            }],
        })
    }

    /// Takes `sections` as they were saved, after checking the invariant of [`EditList`].
    pub fn from_sections(sections: Vec<Section>) -> Result<EditList, CoreError> {
        let broken = |why: &str| Err(invalid(format!("The edit list is broken: {why}.")));
        let Some(first) = sections.first() else {
            return broken("it has no sections");
        };
        if first.start != 0.0 {
            return broken("it does not start at 0");
        }
        for section in &sections {
            if !(section.start.is_finite() && section.end.is_finite()) {
                return broken("a time is not a number");
            }
            // Both times are finite here, so the difference is a number.
            if section.end - section.start < SAME_TIME {
                return broken("a section is too short");
            }
        }
        if sections.windows(2).any(|pair| pair[0].end != pair[1].start) {
            return broken("its sections leave gaps or overlap");
        }
        if !sections.iter().any(|section| section.kept) {
            return broken("nothing is kept");
        }
        Ok(EditList { sections })
    }

    pub fn sections(&self) -> &[Section] {
        &self.sections
    }

    /// The length of the source.
    pub fn duration(&self) -> f64 {
        // INVARIANT: `sections` is never empty.
        self.sections[self.sections.len() - 1].end
    }

    /// The kept time, with kept neighbours joined.
    pub fn kept_ranges(&self) -> Vec<Range> {
        let mut ranges: Vec<Range> = Vec::new();
        for section in self.sections.iter().filter(|section| section.kept) {
            match ranges.last_mut() {
                // Exact `==` is safe: neighbouring sections share the very same `f64` boundary.
                Some(range) if range.end == section.start => range.end = section.end,
                _ => ranges.push(Range {
                    start: section.start,
                    end: section.end,
                }),
            }
        }
        ranges
    }

    /// The length of the result.
    pub fn output_duration(&self) -> f64 {
        self.kept_ranges()
            .iter()
            .map(|range| range.end - range.start)
            .sum()
    }

    /// The index of the section that holds `time`; a boundary belongs to the section it starts.
    /// The end of the source belongs to the last section. `None` outside the source.
    pub fn section_at(&self, time: f64) -> Option<usize> {
        if !(0.0..=self.duration()).contains(&time) {
            return None;
        }
        // The first section that ends after `time`; the end of the source has none.
        let index = self.sections.partition_point(|section| section.end <= time);
        Some(index.min(self.sections.len() - 1))
    }

    /// Where `source` time is in the result. `None` inside removed time or outside the source.
    pub fn to_output(&self, source: f64) -> Option<f64> {
        let index = self.section_at(source)?;
        let section = self.sections[index];
        if !section.kept {
            return None;
        }
        let before: f64 = self.sections[..index]
            .iter()
            .filter(|section| section.kept)
            .map(|section| section.end - section.start)
            .sum();
        Some(before + (source - section.start))
    }

    /// Where `output` time comes from in the source. `None` outside the result. The end of a
    /// kept range is the start of the next one.
    pub fn to_source(&self, output: f64) -> Option<f64> {
        if output.is_nan() || output < 0.0 {
            return None;
        }
        let mut before = 0.0;
        let ranges = self.kept_ranges();
        for range in &ranges {
            let length = range.end - range.start;
            if output < before + length {
                return Some(range.start + (output - before));
            }
            before += length;
        }
        // The very end of the result. At least one section is kept, so the `0.0` is never used.
        (output <= before).then(|| ranges.last().map_or(0.0, |range| range.end))
    }

    /// A boundary at `time`, which splits the section that holds it.
    pub fn split(&self, time: f64) -> Result<EditList, CoreError> {
        self.with_boundary(time).map(|(list, _)| list)
    }

    /// Everything before `time` removed.
    pub fn trim_start(&self, time: f64) -> Result<EditList, CoreError> {
        let (list, at) = self.with_boundary(time)?;
        list.marked(0, at, false)
    }

    /// Everything from `time` on removed.
    pub fn trim_end(&self, time: f64) -> Result<EditList, CoreError> {
        let (list, at) = self.with_boundary(time)?;
        let end = list.sections.len();
        list.marked(at, end, false)
    }

    /// The time from `start` to `end` removed.
    pub fn remove(&self, start: f64, end: f64) -> Result<EditList, CoreError> {
        self.mark(start, end, false)
    }

    /// The time from `start` to `end` kept again.
    pub fn restore(&self, start: f64, end: f64) -> Result<EditList, CoreError> {
        self.mark(start, end, true)
    }

    /// The list with a boundary at `time`, and the index of the section that starts there (the
    /// number of sections for the end of the source). A time within [`SAME_TIME`] of a boundary
    /// is that boundary, so no section gets shorter than it.
    fn with_boundary(&self, time: f64) -> Result<(EditList, usize), CoreError> {
        let duration = self.duration();
        // NaN is in no range, so this refuses it too.
        if !(-SAME_TIME..=duration + SAME_TIME).contains(&time) {
            return Err(invalid(format!(
                "{time} s is not a time of this film, which is {duration} s long."
            )));
        }
        let near = |boundary: f64| (boundary - time).abs() < SAME_TIME;
        if near(duration) {
            return Ok((self.clone(), self.sections.len()));
        }
        if let Some(index) = self.sections.iter().position(|s| near(s.start)) {
            return Ok((self.clone(), index));
        }
        // INVARIANT: the checks above must come first. `time` is now more than SAME_TIME from
        // every boundary, so both halves of the split section stay at least SAME_TIME long.
        let index = self.sections.partition_point(|section| section.end <= time);
        let mut sections = self.sections.clone();
        let held = sections[index];
        sections[index].end = time;
        sections.insert(
            index + 1,
            Section {
                start: time,
                ..held
            },
        );
        Ok((EditList { sections }, index + 1))
    }

    /// The sections from `start` to `end` kept or removed, after boundaries are put there.
    fn mark(&self, start: f64, end: f64, kept: bool) -> Result<EditList, CoreError> {
        if start.is_nan() || end.is_nan() || start >= end {
            return Err(invalid(format!(
                "From {start} s to {end} s is no stretch of time."
            )));
        }
        let (list, from) = self.with_boundary(start)?;
        let (list, to) = list.with_boundary(end)?;
        // Both ends snapped to the same boundary: `start < end`, but closer than SAME_TIME.
        if from == to {
            return Err(invalid(format!(
                "From {start} s to {end} s is too short to edit."
            )));
        }
        list.marked(from, to, kept)
    }

    /// The sections with the indexes `from..to` kept or removed.
    fn marked(mut self, from: usize, to: usize, kept: bool) -> Result<EditList, CoreError> {
        for section in &mut self.sections[from..to] {
            section.kept = kept;
        }
        if !self.sections.iter().any(|section| section.kept) {
            return Err(invalid(
                "That would remove the whole film: at least one section is kept.".to_owned(),
            ));
        }
        Ok(self)
    }
}

fn invalid(message: String) -> CoreError {
    CoreError::InvalidArgument(message)
}

/// An edit of a project, as the UI asks for it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum Edit {
    Split { time: f64 },
    TrimStart { time: f64 },
    TrimEnd { time: f64 },
    Remove { start: f64, end: f64 },
    Restore { start: f64, end: f64 },
    SetSnap { snap: Snap },
}

impl Project {
    /// A project that keeps the whole of `source`, which is `duration` seconds long, and has its
    /// chapters.
    pub fn new(
        source: SourceRef,
        duration: f64,
        chapters: Vec<Chapter>,
    ) -> Result<Project, CoreError> {
        Ok(Project {
            source,
            edits: EditList::whole(duration)?,
            chapters,
            tags: Vec::new(),
            choices: Choices::default(),
            snap: Snap::default(),
        })
    }

    /// The project after `edit`. Fails with [`CoreError::InvalidArgument`] for an edit that
    /// makes no sense: a time that is not a number or lies outside the source, or one that would
    /// remove everything.
    pub fn apply(&self, edit: &Edit) -> Result<Project, CoreError> {
        let mut next = self.clone();
        match *edit {
            Edit::Split { time } => next.edits = self.edits.split(time)?,
            Edit::TrimStart { time } => next.edits = self.edits.trim_start(time)?,
            Edit::TrimEnd { time } => next.edits = self.edits.trim_end(time)?,
            Edit::Remove { start, end } => next.edits = self.edits.remove(start, end)?,
            Edit::Restore { start, end } => next.edits = self.edits.restore(start, end)?,
            Edit::SetSnap { snap } => next.snap = snap,
        }
        Ok(next)
    }
}

/// A project with its earlier and undone states.
#[derive(Debug, Clone, PartialEq)]
pub struct History {
    past: Vec<Project>,
    present: Project,
    future: Vec<Project>,
}

impl History {
    pub fn new(project: Project) -> History {
        History {
            past: Vec::new(),
            present: project,
            future: Vec::new(),
        }
    }

    pub fn present(&self) -> &Project {
        &self.present
    }

    /// Applies `edit`. The undone states are gone after it; at most [`UNDO_STEPS`] earlier ones
    /// stay. A failed edit changes nothing, and so does one that leaves the project as it is: undo
    /// never steps back to an identical state.
    pub fn apply(&mut self, edit: &Edit) -> Result<(), CoreError> {
        let next = self.present.apply(edit)?;
        if next == self.present {
            return Ok(());
        }
        self.past.push(std::mem::replace(&mut self.present, next));
        if self.past.len() > UNDO_STEPS {
            self.past.remove(0);
        }
        self.future.clear();
        Ok(())
    }

    /// Goes back one state. Says whether there was one.
    pub fn undo(&mut self) -> bool {
        let Some(earlier) = self.past.pop() else {
            return false;
        };
        self.future
            .push(std::mem::replace(&mut self.present, earlier));
        true
    }

    /// Goes forward one undone state. Says whether there was one.
    pub fn redo(&mut self) -> bool {
        let Some(later) = self.future.pop() else {
            return false;
        };
        self.past.push(std::mem::replace(&mut self.present, later));
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check:
    //! 1. `whole` keeps one section over the whole source: `sections()`, `duration()`,
    //!    `output_duration()`.
    //! 2. `whole` refuses a length that is not finite and above zero (NaN, ±inf, 0, negative):
    //!    `CoreError::InvalidArgument`.
    //! 3. `split` divides the section that holds the time into two with its `kept`, in kept and in
    //!    removed time: `sections()`, `output_duration()`.
    //! 4. `split` within `SAME_TIME` of a boundary (0, the end, an inner one) changes nothing:
    //!    `Ok` list equal to the input.
    //! 5. `split` refuses NaN and times outside the source: `CoreError::InvalidArgument`.
    //! 6. `trim_start` removes the time before it and `trim_end` the time from it on, leaving the
    //!    rest as it was: `sections()`, `output_duration()`.
    //! 7. `trim_start(0)` and `trim_end(duration)` change nothing: `Ok` list equal to the input.
    //! 8. A trim that would leave nothing kept, or at NaN or outside the source, is refused:
    //!    `CoreError::InvalidArgument`.
    //! 9. `remove` splits at both ends and removes every section between them: `sections()`,
    //!    `kept_ranges()`.
    //! 10. `remove` refuses an empty or reversed span (also within `SAME_TIME`), NaN and times
    //!     outside the source: `CoreError::InvalidArgument`.
    //! 11. `remove` of everything still kept is refused and says at least one section is kept:
    //!     `CoreError::InvalidArgument` and its message.
    //! 12. `restore` keeps a span again; after `remove` it gives back the kept time, with the
    //!     boundaries of the split left in place: `sections()`, `kept_ranges()`.
    //! 13. `restore` refuses what `remove` refuses: `CoreError::InvalidArgument`.
    //! 14. `kept_ranges` joins kept neighbours and `output_duration` is their total length:
    //!     `kept_ranges()`, `output_duration()`.
    //! 15. `section_at` finds the section that starts at or before a time, the end belongs to the
    //!     last one, and outside the source or NaN there is none: the index.
    //! 16. `to_output` maps kept source time to result time and gives `None` in removed time or
    //!     outside the source: the mapped time.
    //! 17. `to_source` maps result time back, the end of a kept range to the start of the next,
    //!     and gives `None` outside the result: the mapped time.
    //! 18. `from_sections` accepts a valid list as it is: `sections()`, `duration()`.
    //! 19. `from_sections` refuses each break of the invariant (empty, first start not 0, gap,
    //!     overlap, a section shorter than `SAME_TIME`, non-finite time, nothing kept):
    //!     `CoreError::InvalidArgument`.
    //! 20. `Project::new` keeps the whole source with no tags, default choices, keyframe snap:
    //!     every field of the project.
    //! 21. `Project::new` refuses an unusable length: `CoreError::InvalidArgument`.
    //! 22. `Project::apply` hands each edit to the edit list and `SetSnap` sets the snap, leaving
    //!     the original as it was: `edits`, `snap`, the original project.
    //! 23. `Project::apply` of an edit that removes everything fails: `CoreError::InvalidArgument`.
    //! 24. An edit read from the UI's JSON applies like the one built in Rust: `edits`, `snap`.
    //! 25. A project serialises with camelCase keys, writes no top-level `duration` (the length
    //!     lives in the edit list) and reads back equal: JSON keys, the deserialised project.
    //! 26. A new history has nothing to undo or redo: `can_undo()`, `can_redo()`, `present()`.
    //! 27. Undo brings back the project before an edit, redo the one after: `present()`,
    //!     `can_undo()`, `can_redo()`, return values of `undo`/`redo`.
    //! 28. An edit after an undo drops the undone states: `can_redo()`, `redo()`, `present()`.
    //! 29. A failed edit changes nothing in the history: the `Err`, `present()`, `can_undo()`,
    //!     `can_redo()`.
    //! 30. `undo`/`redo` with nothing to do say so and change nothing: return value, `present()`.
    //! 31. At most `UNDO_STEPS` edits can be undone: number of successful `undo` calls.
    //! 32. Property, for any length and any sequence of edits (only the accepted ones applied):
    //!     the invariant holds (`sections()`), `output_duration()` is the total of `kept_ranges()`
    //!     and at most the length, `to_source(to_output(t))` gives back kept source times `t`, and
    //!     `to_output(to_source(o))` gives back result times `o`.
    //! 33. An edit list read from JSON goes through `from_sections`: a valid one reads back equal,
    //!     no sections, a gap and nothing kept are refused: the `Ok` value, the error text.
    //! 34. A project whose saved edits break the invariant (nothing kept) is not read, while the
    //!     same JSON with valid edits is: `is_ok()` and the error text of `from_str::<Project>`.
    //! 35. An edit that leaves the project as it is (split at an existing boundary, `SetSnap` to
    //!     the current snap) returns `Ok`, adds no undo step and keeps the redo stack: the whole
    //!     `History` before and after, `can_undo()`/`can_redo()`, `present()` after one undo.

    use super::*;
    use proptest::prelude::*;
    use proptest::test_runner::TestCaseError;
    use serde_json::json;

    const BAD_TIMES: [f64; 3] = [f64::NAN, -0.1, 10.1];

    fn section(start: f64, end: f64, kept: bool) -> Section {
        Section { start, end, kept }
    }

    fn range(start: f64, end: f64) -> Range {
        Range { start, end }
    }

    fn list(sections: &[(f64, f64, bool)]) -> EditList {
        EditList::from_sections(
            sections
                .iter()
                .map(|&(start, end, kept)| section(start, end, kept))
                .collect(),
        )
        .expect("a valid edit list")
    }

    /// Kept [0, 2), removed [2, 5), kept [5, 10].
    fn kept_removed_kept() -> EditList {
        list(&[(0.0, 2.0, true), (2.0, 5.0, false), (5.0, 10.0, true)])
    }

    fn whole_ten() -> EditList {
        EditList::whole(10.0).expect("a valid length")
    }

    fn assert_invalid<T: std::fmt::Debug>(result: Result<T, CoreError>, what: &str) {
        match result {
            Err(CoreError::InvalidArgument(_)) => {}
            other => panic!("{what}: expected InvalidArgument, got {other:?}"),
        }
    }

    fn source() -> SourceRef {
        SourceRef {
            path: PathBuf::from("/videos/holiday.mkv"),
            size: 1_234_567,
            modified_ms: 1_700_000_000_000,
        }
    }

    fn chapters() -> Vec<Chapter> {
        vec![Chapter {
            start: 0.0,
            end: 10.0,
            title: Some("Beach".to_string()),
        }]
    }

    fn project() -> Project {
        Project::new(source(), 10.0, chapters()).expect("a valid project")
    }

    // --- EditList::whole ---

    #[test]
    fn whole_keeps_one_section_over_the_whole_source() {
        let edits = whole_ten();
        assert_eq!(edits.sections(), &[section(0.0, 10.0, true)]);
        assert_eq!(edits.duration(), 10.0);
        assert_eq!(edits.output_duration(), 10.0);
    }

    #[test]
    fn whole_refuses_a_length_that_is_not_finite_and_above_zero() {
        for duration in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -1.0] {
            assert_invalid(EditList::whole(duration), &format!("whole({duration})"));
        }
    }

    // --- split ---

    #[test]
    fn split_divides_the_section_holding_the_time_and_keeps_its_kept() {
        let split = whole_ten().split(4.0).unwrap();
        assert_eq!(
            split.sections(),
            &[section(0.0, 4.0, true), section(4.0, 10.0, true)]
        );
        assert_eq!(split.output_duration(), 10.0);

        let split = kept_removed_kept().split(3.0).unwrap();
        assert_eq!(
            split.sections(),
            &[
                section(0.0, 2.0, true),
                section(2.0, 3.0, false),
                section(3.0, 5.0, false),
                section(5.0, 10.0, true),
            ]
        );
        assert_eq!(split.output_duration(), 7.0);
    }

    #[test]
    fn split_at_an_existing_boundary_changes_nothing() {
        let edits = kept_removed_kept();
        let half = SAME_TIME / 2.0;
        for time in [0.0, half, 2.0, 2.0 + half, 5.0 - half, 10.0 - half, 10.0] {
            assert_eq!(edits.split(time).unwrap(), edits, "split({time})");
        }
    }

    #[test]
    fn split_refuses_nan_and_times_outside_the_source() {
        for time in BAD_TIMES {
            assert_invalid(whole_ten().split(time), &format!("split({time})"));
        }
    }

    // --- trim_start / trim_end ---

    #[test]
    fn trims_remove_the_time_before_or_after_and_leave_the_rest() {
        let trimmed = whole_ten().trim_start(3.0).unwrap();
        assert_eq!(
            trimmed.sections(),
            &[section(0.0, 3.0, false), section(3.0, 10.0, true)]
        );
        assert_eq!(trimmed.output_duration(), 7.0);

        let trimmed = whole_ten().trim_end(7.0).unwrap();
        assert_eq!(
            trimmed.sections(),
            &[section(0.0, 7.0, true), section(7.0, 10.0, false)]
        );
        assert_eq!(trimmed.output_duration(), 7.0);

        let trimmed = kept_removed_kept().trim_start(1.0).unwrap();
        assert_eq!(
            trimmed.sections(),
            &[
                section(0.0, 1.0, false),
                section(1.0, 2.0, true),
                section(2.0, 5.0, false),
                section(5.0, 10.0, true),
            ]
        );

        let trimmed = kept_removed_kept().trim_end(8.0).unwrap();
        assert_eq!(
            trimmed.sections(),
            &[
                section(0.0, 2.0, true),
                section(2.0, 5.0, false),
                section(5.0, 8.0, true),
                section(8.0, 10.0, false),
            ]
        );
    }

    #[test]
    fn trimming_at_the_ends_of_the_source_changes_nothing() {
        let edits = kept_removed_kept();
        assert_eq!(edits.trim_start(0.0).unwrap(), edits);
        assert_eq!(edits.trim_end(10.0).unwrap(), edits);
    }

    #[test]
    fn a_trim_that_would_leave_nothing_kept_or_has_a_bad_time_is_refused() {
        assert_invalid(whole_ten().trim_start(10.0), "trim_start(10) of whole");
        assert_invalid(whole_ten().trim_end(0.0), "trim_end(0) of whole");
        let edits = kept_removed_kept();
        assert_invalid(edits.trim_start(10.0), "trim_start(10)");
        assert_invalid(edits.trim_end(0.0), "trim_end(0)");
        for time in BAD_TIMES {
            assert_invalid(edits.trim_start(time), &format!("trim_start({time})"));
            assert_invalid(edits.trim_end(time), &format!("trim_end({time})"));
        }
    }

    // --- remove / restore ---

    #[test]
    fn remove_splits_at_both_ends_and_removes_everything_between() {
        assert_eq!(whole_ten().remove(2.0, 5.0).unwrap(), kept_removed_kept());

        let removed = kept_removed_kept().remove(1.0, 6.0).unwrap();
        assert_eq!(
            removed.sections(),
            &[
                section(0.0, 1.0, true),
                section(1.0, 2.0, false),
                section(2.0, 5.0, false),
                section(5.0, 6.0, false),
                section(6.0, 10.0, true),
            ]
        );
        assert_eq!(
            removed.kept_ranges(),
            vec![range(0.0, 1.0), range(6.0, 10.0)]
        );
    }

    #[test]
    fn remove_refuses_an_empty_or_reversed_span_and_bad_times() {
        let edits = whole_ten();
        let spans = [
            (5.0, 5.0),
            (5.0, 2.0),
            (5.0, 5.0 + SAME_TIME / 2.0),
            (f64::NAN, 2.0),
            (2.0, f64::NAN),
            (-1.0, 2.0),
            (2.0, 11.0),
        ];
        for (start, end) in spans {
            assert_invalid(edits.remove(start, end), &format!("remove({start}, {end})"));
        }
    }

    #[test]
    fn removing_everything_that_is_kept_is_refused() {
        let attempts = [
            whole_ten().remove(0.0, 10.0),
            kept_removed_kept().remove(0.0, 10.0),
            kept_removed_kept()
                .remove(0.0, 2.0)
                .unwrap()
                .remove(5.0, 10.0),
        ];
        for attempt in attempts {
            match attempt {
                Err(CoreError::InvalidArgument(message)) => assert!(
                    message.contains("at least one section is kept"),
                    "message: {message}"
                ),
                other => panic!("expected InvalidArgument, got {other:?}"),
            }
        }
    }

    #[test]
    fn restore_keeps_a_span_again_and_leaves_the_split_boundaries() {
        let restored = kept_removed_kept().restore(2.0, 5.0).unwrap();
        assert_eq!(
            restored.sections(),
            &[
                section(0.0, 2.0, true),
                section(2.0, 5.0, true),
                section(5.0, 10.0, true),
            ]
        );
        assert_eq!(restored.kept_ranges(), vec![range(0.0, 10.0)]);

        let partly = kept_removed_kept().restore(3.0, 4.0).unwrap();
        assert_eq!(
            partly.sections(),
            &[
                section(0.0, 2.0, true),
                section(2.0, 3.0, false),
                section(3.0, 4.0, true),
                section(4.0, 5.0, false),
                section(5.0, 10.0, true),
            ]
        );

        let original = whole_ten();
        let round_trip = original
            .remove(3.0, 4.0)
            .unwrap()
            .restore(3.0, 4.0)
            .unwrap();
        assert_eq!(round_trip.kept_ranges(), original.kept_ranges());
        assert_eq!(round_trip.sections().len(), 3);
    }

    #[test]
    fn restore_refuses_what_remove_refuses() {
        let edits = kept_removed_kept();
        let spans = [
            (3.0, 3.0),
            (4.0, 3.0),
            (3.0, 3.0 + SAME_TIME / 2.0),
            (f64::NAN, 4.0),
            (3.0, f64::NAN),
            (-1.0, 4.0),
            (3.0, 11.0),
        ];
        for (start, end) in spans {
            assert_invalid(
                edits.restore(start, end),
                &format!("restore({start}, {end})"),
            );
        }
    }

    // --- kept_ranges / output_duration / section_at ---

    #[test]
    fn kept_ranges_join_kept_neighbours_and_output_duration_is_their_total() {
        let edits = list(&[(0.0, 4.0, true), (4.0, 10.0, true)]);
        assert_eq!(edits.kept_ranges(), vec![range(0.0, 10.0)]);
        assert_eq!(edits.output_duration(), 10.0);

        let edits = kept_removed_kept();
        assert_eq!(edits.kept_ranges(), vec![range(0.0, 2.0), range(5.0, 10.0)]);
        assert_eq!(edits.output_duration(), 7.0);

        let edits = list(&[
            (0.0, 1.0, false),
            (1.0, 3.0, true),
            (3.0, 4.0, true),
            (4.0, 10.0, false),
        ]);
        assert_eq!(edits.kept_ranges(), vec![range(1.0, 4.0)]);
        assert_eq!(edits.output_duration(), 3.0);
    }

    #[test]
    fn section_at_finds_the_section_a_time_belongs_to() {
        let edits = kept_removed_kept();
        let cases = [
            (0.0, Some(0)),
            (1.9, Some(0)),
            (2.0, Some(1)),
            (4.9, Some(1)),
            (5.0, Some(2)),
            (10.0, Some(2)),
            (-0.1, None),
            (10.1, None),
            (f64::NAN, None),
        ];
        for (time, expected) in cases {
            assert_eq!(edits.section_at(time), expected, "section_at({time})");
        }
    }

    // --- to_output / to_source ---

    #[test]
    fn to_output_maps_kept_source_time_and_nothing_else() {
        let edits = kept_removed_kept();
        let cases = [
            (0.0, Some(0.0)),
            (1.0, Some(1.0)),
            (3.0, None),
            (5.0, Some(2.0)),
            (6.0, Some(3.0)),
            (10.0, Some(7.0)),
            (-0.1, None),
            (10.1, None),
            (f64::NAN, None),
        ];
        for (time, expected) in cases {
            assert_eq!(edits.to_output(time), expected, "to_output({time})");
        }
    }

    #[test]
    fn to_source_maps_result_time_back_and_nothing_outside_the_result() {
        let edits = kept_removed_kept();
        let cases = [
            (0.0, Some(0.0)),
            (1.0, Some(1.0)),
            (2.0, Some(5.0)),
            (3.0, Some(6.0)),
            (7.0, Some(10.0)),
            (-0.1, None),
            (7.1, None),
            (f64::NAN, None),
        ];
        for (time, expected) in cases {
            assert_eq!(edits.to_source(time), expected, "to_source({time})");
        }
    }

    // --- from_sections ---

    #[test]
    fn from_sections_accepts_a_valid_list_as_it_is() {
        let sections = vec![
            section(0.0, 2.0, true),
            section(2.0, 5.0, false),
            section(5.0, 10.0, true),
        ];
        let edits = EditList::from_sections(sections.clone()).unwrap();
        assert_eq!(edits.sections(), sections.as_slice());
        assert_eq!(edits.duration(), 10.0);
    }

    #[test]
    fn from_sections_refuses_each_break_of_the_invariant() {
        let cases: [(&str, Vec<Section>); 8] = [
            ("empty", vec![]),
            ("first start not 0", vec![section(0.5, 10.0, true)]),
            (
                "gap",
                vec![section(0.0, 2.0, true), section(3.0, 10.0, true)],
            ),
            (
                "overlap",
                vec![section(0.0, 3.0, true), section(2.0, 10.0, true)],
            ),
            (
                "shorter than SAME_TIME",
                vec![
                    section(0.0, SAME_TIME / 2.0, true),
                    section(SAME_TIME / 2.0, 10.0, true),
                ],
            ),
            ("infinite end", vec![section(0.0, f64::INFINITY, true)]),
            ("NaN end", vec![section(0.0, f64::NAN, true)]),
            (
                "nothing kept",
                vec![section(0.0, 2.0, false), section(2.0, 10.0, false)],
            ),
        ];
        for (what, sections) in cases {
            assert_invalid(EditList::from_sections(sections), what);
        }
    }

    // --- Project ---

    #[test]
    fn a_new_project_keeps_the_whole_source() {
        let project = project();
        assert_eq!(project.source, source());
        assert_eq!(project.edits.duration(), 10.0);
        assert_eq!(project.edits, whole_ten());
        assert_eq!(project.chapters, chapters());
        assert!(project.tags.is_empty());
        assert_eq!(project.choices, Choices::default());
        assert_eq!(project.snap, Snap::Keyframe);
    }

    #[test]
    fn a_new_project_refuses_an_unusable_length() {
        for duration in [f64::NAN, f64::INFINITY, 0.0, -1.0] {
            assert_invalid(
                Project::new(source(), duration, chapters()),
                &format!("Project::new(.., {duration}, ..)"),
            );
        }
    }

    #[test]
    fn apply_hands_each_edit_to_the_edit_list_and_leaves_the_original() {
        let original = project();
        let removed = original
            .apply(&Edit::Remove {
                start: 2.0,
                end: 5.0,
            })
            .unwrap();
        let cases = [
            (&original, Edit::Split { time: 4.0 }, whole_ten().split(4.0)),
            (
                &original,
                Edit::TrimStart { time: 3.0 },
                whole_ten().trim_start(3.0),
            ),
            (
                &original,
                Edit::TrimEnd { time: 7.0 },
                whole_ten().trim_end(7.0),
            ),
            (
                &original,
                Edit::Remove {
                    start: 2.0,
                    end: 5.0,
                },
                whole_ten().remove(2.0, 5.0),
            ),
            (
                &removed,
                Edit::Restore {
                    start: 3.0,
                    end: 4.0,
                },
                kept_removed_kept().restore(3.0, 4.0),
            ),
        ];
        for (before, edit, expected) in cases {
            let copy = before.clone();
            let after = before.apply(&edit).unwrap();
            assert_eq!(after.edits, expected.unwrap(), "{edit:?}");
            assert_eq!(after.snap, before.snap, "{edit:?}");
            assert_eq!(*before, copy, "{edit:?} changed the original");
        }

        let snapped = original
            .apply(&Edit::SetSnap {
                snap: Snap::ExactFrame,
            })
            .unwrap();
        assert_eq!(snapped.snap, Snap::ExactFrame);
        assert_eq!(snapped.edits, original.edits);
        assert_eq!(original.snap, Snap::Keyframe);
    }

    #[test]
    fn apply_refuses_an_edit_that_removes_everything() {
        assert_invalid(
            project().apply(&Edit::Remove {
                start: 0.0,
                end: 10.0,
            }),
            "remove everything",
        );
    }

    #[test]
    fn an_edit_read_from_the_ui_json_applies_like_one_built_in_rust() {
        let cases = [
            (
                json!({"type": "split", "time": 4.0}),
                Edit::Split { time: 4.0 },
            ),
            (
                json!({"type": "trim_start", "time": 3.0}),
                Edit::TrimStart { time: 3.0 },
            ),
            (
                json!({"type": "trim_end", "time": 7.0}),
                Edit::TrimEnd { time: 7.0 },
            ),
            (
                json!({"type": "remove", "start": 1.0, "end": 2.0}),
                Edit::Remove {
                    start: 1.0,
                    end: 2.0,
                },
            ),
            (
                json!({"type": "restore", "start": 1.0, "end": 2.0}),
                Edit::Restore {
                    start: 1.0,
                    end: 2.0,
                },
            ),
            (
                json!({"type": "set_snap", "snap": "exact_frame"}),
                Edit::SetSnap {
                    snap: Snap::ExactFrame,
                },
            ),
        ];
        let project = project();
        for (text, built) in cases {
            let read: Edit = serde_json::from_value(text.clone()).unwrap();
            assert_eq!(read, built, "{text}");
            assert_eq!(
                project.apply(&read).unwrap(),
                project.apply(&built).unwrap()
            );
        }
    }

    #[test]
    fn a_project_serialises_with_camel_case_keys_and_reads_back_equal() {
        let project = project()
            .apply(&Edit::Remove {
                start: 2.0,
                end: 5.0,
            })
            .unwrap();
        let value = serde_json::to_value(&project).unwrap();
        assert_eq!(value["source"]["modifiedMs"], json!(1_700_000_000_000_u64));
        assert_eq!(value["edits"]["sections"][1]["kept"], json!(false));
        assert_eq!(value["snap"], json!("keyframe"));
        assert!(
            value.get("duration").is_none(),
            "the length lives only in the edit list: {value}"
        );
        let text = serde_json::to_string(&project).unwrap();
        let read: Project = serde_json::from_str(&text).unwrap();
        assert_eq!(read, project);
    }

    #[test]
    fn an_edit_list_read_from_json_must_keep_the_invariant() {
        let valid = kept_removed_kept();
        let text = serde_json::to_string(&valid).unwrap();
        assert_eq!(serde_json::from_str::<EditList>(&text).unwrap(), valid);

        let broken = [
            ("no sections", json!({"sections": []})),
            (
                "gap",
                json!({"sections": [
                    {"start": 0.0, "end": 2.0, "kept": true},
                    {"start": 3.0, "end": 10.0, "kept": true},
                ]}),
            ),
            (
                "nothing kept",
                json!({"sections": [
                    {"start": 0.0, "end": 2.0, "kept": false},
                    {"start": 2.0, "end": 10.0, "kept": false},
                ]}),
            ),
        ];
        for (what, value) in broken {
            match serde_json::from_str::<EditList>(&value.to_string()) {
                Err(error) => assert!(
                    error.to_string().contains("The edit list is broken"),
                    "{what}: {error}"
                ),
                Ok(read) => panic!("{what}: read {read:?}"),
            }
        }
    }

    #[test]
    fn a_project_whose_saved_edits_break_the_invariant_is_not_read() {
        let mut value = serde_json::to_value(project()).unwrap();
        assert!(serde_json::from_str::<Project>(&value.to_string()).is_ok());

        value["edits"] = json!({"sections": [
            {"start": 0.0, "end": 10.0, "kept": false},
        ]});
        match serde_json::from_str::<Project>(&value.to_string()) {
            Err(error) => assert!(error.to_string().contains("nothing is kept"), "{error}"),
            Ok(read) => panic!("read {read:?}"),
        }
    }

    // --- History ---

    #[test]
    fn a_new_history_has_nothing_to_undo_or_redo() {
        let history = History::new(project());
        assert!(!history.can_undo());
        assert!(!history.can_redo());
        assert_eq!(history.present(), &project());
    }

    #[test]
    fn undo_brings_back_the_project_before_an_edit_and_redo_the_one_after() {
        let mut history = History::new(project());
        let edit = Edit::Remove {
            start: 2.0,
            end: 5.0,
        };
        history.apply(&edit).unwrap();
        let edited = project().apply(&edit).unwrap();
        assert_eq!(history.present(), &edited);
        assert!(history.can_undo());
        assert!(!history.can_redo());

        assert!(history.undo());
        assert_eq!(history.present(), &project());
        assert!(!history.can_undo());
        assert!(history.can_redo());

        assert!(history.redo());
        assert_eq!(history.present(), &edited);
        assert!(history.can_undo());
        assert!(!history.can_redo());
    }

    #[test]
    fn an_edit_after_an_undo_drops_the_undone_states() {
        let mut history = History::new(project());
        history.apply(&Edit::Split { time: 4.0 }).unwrap();
        assert!(history.undo());
        history.apply(&Edit::TrimEnd { time: 7.0 }).unwrap();
        assert!(!history.can_redo());
        assert!(!history.redo());
        assert_eq!(
            history.present(),
            &project().apply(&Edit::TrimEnd { time: 7.0 }).unwrap()
        );
    }

    #[test]
    fn a_failed_edit_changes_nothing_in_the_history() {
        let mut history = History::new(project());
        history.apply(&Edit::Split { time: 4.0 }).unwrap();
        history.apply(&Edit::Split { time: 6.0 }).unwrap();
        assert!(history.undo());
        let before = history.clone();

        let result = history.apply(&Edit::Remove {
            start: 0.0,
            end: 10.0,
        });
        assert_invalid(result, "remove everything");
        assert_eq!(history.present(), before.present());
        assert!(history.can_undo());
        assert!(history.can_redo());
        assert_eq!(history, before);
    }

    #[test]
    fn an_edit_that_leaves_the_project_as_it_is_adds_no_step_and_keeps_redo() {
        let mut history = History::new(project());
        history.apply(&Edit::Split { time: 4.0 }).unwrap();
        history.apply(&Edit::Split { time: 6.0 }).unwrap();
        assert!(history.undo());
        let before = history.clone();
        assert!(before.can_undo());
        assert!(before.can_redo());

        let unchanged = [
            Edit::Split { time: 4.0 },
            Edit::Split { time: 0.0 },
            Edit::SetSnap {
                snap: Snap::Keyframe,
            },
        ];
        for edit in unchanged {
            assert!(history.apply(&edit).is_ok(), "{edit:?}");
            assert_eq!(history, before, "{edit:?} changed the history");
        }

        // One undo goes back to the start: the no-op edits added no step in between.
        assert!(history.undo());
        assert_eq!(history.present(), &project());
        assert!(!history.can_undo());
    }

    #[test]
    fn undo_and_redo_with_nothing_to_do_say_so() {
        let mut history = History::new(project());
        assert!(!history.undo());
        assert!(!history.redo());
        assert_eq!(history.present(), &project());
    }

    #[test]
    fn at_most_undo_steps_edits_can_be_undone() {
        let mut history = History::new(project());
        for step in 0..UNDO_STEPS + 5 {
            let time = 1.0 + step as f64 * 0.01;
            history.apply(&Edit::Split { time }).unwrap();
        }
        let mut undone = 0;
        while history.undo() {
            undone += 1;
            assert!(undone <= UNDO_STEPS + 5, "undo never stops");
        }
        assert_eq!(undone, UNDO_STEPS);
    }

    // --- Properties ---

    #[derive(Debug, Clone)]
    enum Op {
        Split(f64),
        TrimStart(f64),
        TrimEnd(f64),
        Remove(f64, f64),
        Restore(f64, f64),
    }

    /// An edit with its times as fractions of [-1, duration + 1].
    fn op() -> impl Strategy<Value = Op> {
        let at = 0.0..=1.0f64;
        prop_oneof![
            at.clone().prop_map(Op::Split),
            at.clone().prop_map(Op::TrimStart),
            at.clone().prop_map(Op::TrimEnd),
            (at.clone(), at.clone()).prop_map(|(a, b)| Op::Remove(a.min(b), a.max(b))),
            (at.clone(), at).prop_map(|(a, b)| Op::Restore(a.min(b), a.max(b))),
        ]
    }

    fn run(edits: &EditList, op: &Op, duration: f64) -> Result<EditList, CoreError> {
        let time = |fraction: f64| -1.0 + fraction * (duration + 2.0);
        match *op {
            Op::Split(t) => edits.split(time(t)),
            Op::TrimStart(t) => edits.trim_start(time(t)),
            Op::TrimEnd(t) => edits.trim_end(time(t)),
            Op::Remove(a, b) => edits.remove(time(a), time(b)),
            Op::Restore(a, b) => edits.restore(time(a), time(b)),
        }
    }

    fn check_invariant(edits: &EditList, duration: f64) -> Result<(), TestCaseError> {
        let sections = edits.sections();
        prop_assert!(!sections.is_empty(), "no sections");
        prop_assert_eq!(sections[0].start, 0.0);
        prop_assert_eq!(sections[sections.len() - 1].end, duration);
        for pair in sections.windows(2) {
            prop_assert_eq!(pair[0].end, pair[1].start, "not contiguous: {:?}", pair);
        }
        for s in sections {
            prop_assert!(s.end - s.start >= SAME_TIME, "too short: {:?}", s);
        }
        prop_assert!(sections.iter().any(|s| s.kept), "nothing kept");
        Ok(())
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 256,
            failure_persistence: None,
            ..ProptestConfig::default()
        })]

        #[test]
        fn any_sequence_of_edits_keeps_the_invariant_and_the_time_mapping(
            duration in 0.1..20_000.0f64,
            ops in prop::collection::vec(op(), 0..30),
            source_picks in prop::collection::vec((0.0..1.0f64, 0.0..=1.0f64), 1..20),
            output_picks in prop::collection::vec(0.0..1.0f64, 1..20),
        ) {
            let mut edits = EditList::whole(duration).unwrap();
            check_invariant(&edits, duration)?;
            for op in &ops {
                if let Ok(next) = run(&edits, op, duration) {
                    edits = next;
                    check_invariant(&edits, duration)?;
                }
            }

            let ranges = edits.kept_ranges();
            let total: f64 = ranges.iter().map(|r| r.end - r.start).sum();
            let output = edits.output_duration();
            prop_assert!((output - total).abs() <= 1e-9 * duration, "{} vs {}", output, total);
            prop_assert!(output <= duration);

            let tolerance = 1e-9 * duration.max(1.0);
            for &(which, at) in &source_picks {
                let index = ((which * ranges.len() as f64) as usize).min(ranges.len() - 1);
                let r = ranges[index];
                let t = r.start + at * (r.end - r.start);
                if t - r.start < 1e-6 || r.end - t < 1e-6 {
                    continue;
                }
                let out = edits.to_output(t);
                prop_assert!(out.is_some(), "to_output({}) of kept time is None", t);
                let back = edits.to_source(out.unwrap());
                prop_assert!(
                    back.is_some_and(|b| (b - t).abs() <= tolerance),
                    "to_source(to_output({})) = {:?}", t, back
                );
            }

            for &at in &output_picks {
                let o = at * output;
                let src = edits.to_source(o);
                prop_assert!(src.is_some(), "to_source({}) is None", o);
                let back = edits.to_output(src.unwrap());
                prop_assert!(
                    back.is_some_and(|b| (b - o).abs() <= tolerance),
                    "to_output(to_source({})) = {:?}", o, back
                );
            }
        }
    }
}
