//! Which parts of the source an export of a project takes, and how (ADR 0005).
//!
//! A copied piece must start on a keyframe: every frame after it can be decoded from it. So a
//! kept range starts at the keyframe at or before the time the user chose, and the plan says
//! where each cut really lands. The end of a piece stays where it was chosen.

use serde::Serialize;

use crate::error::CoreError;
use crate::project::{Project, Range, SAME_TIME};

/// How a piece reaches the export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    /// Its packets are copied as they are.
    Copy,
}

/// A stretch of the source, in seconds from its start, that the export takes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Piece {
    pub start: f64,
    pub end: f64,
    pub how: How,
}

/// Where a kept range was meant to start and where its piece starts. `actual` is never after
/// `planned`: what lies between is kept as well.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Landing {
    pub planned: f64,
    pub actual: f64,
}

/// The pieces an export of a project takes, in order, and what that means.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CutPlan {
    pub pieces: Vec<Piece>,
    /// One for each kept range, in order.
    pub landings: Vec<Landing>,
    /// How long the export is: the length of the pieces together.
    pub output_duration: f64,
    /// How much of it is encoded; none when every piece is copied.
    pub encoded_seconds: f64,
}

impl CutPlan {
    /// What the user should know about where the cuts landed, as a sentence: `None` when every
    /// cut is where it was planned.
    pub fn note(&self) -> Option<String> {
        let largest = self
            .landings
            .iter()
            .map(|landing| landing.planned - landing.actual)
            .fold(0.0, f64::max);
        (largest >= SAME_TIME).then(|| {
            format!(
                "Cuts start on the keyframe before them, so up to {largest:.1} s more is kept \
                 than planned."
            )
        })
    }
}

/// The keyframe at or before `time` (a keyframe less than [`SAME_TIME`] after it counts as at
/// it), or 0 when there is none: the start of the file.
pub fn keyframe_before(time: f64, keyframes: &[f64]) -> f64 {
    keyframes
        .iter()
        .copied()
        .filter(|keyframe| *keyframe < time + SAME_TIME)
        .fold(0.0, f64::max)
}

/// The pieces that copy `kept`, the ranges of the source to keep, each moved to start on a
/// keyframe of `keyframes` (sorted, in seconds). A range whose start moves back into the piece
/// before it joins that piece: what was removed between them stays.
///
/// Fails with [`CoreError::InvalidArgument`] when `kept` is empty, a time in it is no finite
/// number, or its ranges are empty, out of order or overlapping.
pub fn copy_cut(kept: &[Range], keyframes: &[f64]) -> Result<CutPlan, CoreError> {
    if kept.is_empty() {
        return Err(CoreError::InvalidArgument(
            "An export has to keep something of the film.".to_owned(),
        ));
    }
    if kept
        .iter()
        .any(|range| !range.start.is_finite() || !range.end.is_finite())
    {
        return Err(CoreError::InvalidArgument(
            "A cut is at a time that is no number.".to_owned(),
        ));
    }
    // INVARIANT: each range is longer than nothing and starts at or after the end of the one
    // before (`EditList::kept_ranges` gives them so). Otherwise a joined range could land after
    // where it was planned.
    let ordered = kept.iter().all(|range| range.end > range.start)
        && kept.windows(2).all(|pair| pair[1].start >= pair[0].end);
    if !ordered {
        return Err(CoreError::InvalidArgument(
            "The parts to keep overlap or are out of order.".to_owned(),
        ));
    }
    let mut pieces: Vec<Piece> = Vec::with_capacity(kept.len());
    let mut landings = Vec::with_capacity(kept.len());
    for range in kept {
        let snapped = keyframe_before(range.start, keyframes);
        let actual = match pieces.last_mut() {
            // Copied from the keyframe on, it would show again what the piece before showed.
            Some(before) if snapped < before.end + SAME_TIME => {
                let joined_at = before.end;
                before.end = before.end.max(range.end);
                joined_at
            }
            _ => {
                pieces.push(Piece {
                    start: snapped,
                    // Only the start needs a keyframe: the frames up to the end decode from it.
                    end: range.end,
                    how: How::Copy,
                });
                snapped
            }
        };
        landings.push(Landing {
            planned: range.start,
            actual,
        });
    }
    let output_duration = pieces.iter().map(|piece| piece.end - piece.start).sum();
    Ok(CutPlan {
        pieces,
        landings,
        output_duration,
        encoded_seconds: 0.0,
    })
}

/// The plan for exporting `project`, whose source has its keyframes at `keyframes`: `None` when
/// the project keeps the whole source, which is then exported as it is.
pub fn project_cut(project: &Project, keyframes: &[f64]) -> Result<Option<CutPlan>, CoreError> {
    if keeps_whole(project) {
        return Ok(None);
    }
    copy_cut(&project.edits.kept_ranges(), keyframes).map(Some)
}

/// Whether `project` keeps all of its source: its export needs no cut, and no keyframes.
pub fn keeps_whole(project: &Project) -> bool {
    match project.edits.kept_ranges().as_slice() {
        [only] => only.start < SAME_TIME && only.end > project.edits.duration() - SAME_TIME,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check:
    //! 1. `keyframe_before` gives the last keyframe at or before a time; one less than
    //!    `SAME_TIME` after it counts as at it; with none before it (or none at all) it is 0:
    //!    the returned time.
    //! 2. `copy_cut` moves each range's start back to a keyframe and keeps its end, copying
    //!    every piece: `pieces`, `landings`, `output_duration`, `encoded_seconds`.
    //! 3. A range that starts on a keyframe stays where it is: its piece's `start`, its landing.
    //! 4. A range whose start moves back into the piece before it joins that piece: `pieces`,
    //!    `landings`, `output_duration`.
    //! 5. No ranges, or a time that is no finite number, is refused: `CoreError::InvalidArgument`.
    //! 6. `note` says nothing when every cut landed where planned (within `SAME_TIME`), and
    //!    otherwise names keyframes and the largest shift, to a tenth of a second: the
    //!    returned text.
    //! 7. `project_cut` gives nothing for a project that keeps the whole source, and the
    //!    snapped pieces of its kept ranges otherwise (a trimmed start, a removed middle):
    //!    `None`, `pieces`, `output_duration`.
    //! 8. A plan serialises with camelCase keys and `how` as `"copy"`: JSON keys and values.
    //! 9. Ranges that are empty, out of order or overlapping are refused: they would land a cut
    //!    after where it was planned. `CoreError::InvalidArgument`.
    //! 10. A range that starts before the first keyframe starts at 0, the start of the file:
    //!     `pieces`, `landings`, `output_duration`.

    use super::*;
    use crate::project::{Edit, SourceRef, SAME_TIME};
    use serde_json::json;
    use std::path::PathBuf;

    const EVERY_SECOND: [f64; 6] = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0];

    fn range(start: f64, end: f64) -> Range {
        Range { start, end }
    }

    fn copy(start: f64, end: f64) -> Piece {
        Piece {
            start,
            end,
            how: How::Copy,
        }
    }

    fn landing(planned: f64, actual: f64) -> Landing {
        Landing { planned, actual }
    }

    fn assert_invalid<T: std::fmt::Debug>(result: Result<T, CoreError>, what: &str) {
        match result {
            Err(CoreError::InvalidArgument(_)) => {}
            other => panic!("{what}: expected InvalidArgument, got {other:?}"),
        }
    }

    /// A project over a 6 s source that keeps all of it.
    fn six_seconds() -> Project {
        let source = SourceRef {
            path: PathBuf::from("/videos/gop.mp4"),
            size: 1_000,
            modified_ms: 1_700_000_000_000,
        };
        Project::new(source, 6.0, Vec::new()).expect("a valid project")
    }

    fn plan_with(landings: Vec<Landing>) -> CutPlan {
        CutPlan {
            pieces: vec![copy(0.0, 6.0)],
            landings,
            output_duration: 6.0,
            encoded_seconds: 0.0,
        }
    }

    // --- keyframe_before ---

    #[test]
    fn keyframe_before_gives_the_last_keyframe_at_or_before_the_time() {
        let cases = [
            (2.5, &EVERY_SECOND[..], 2.0),
            (3.0, &EVERY_SECOND[..], 3.0),
            (9.0, &EVERY_SECOND[..], 5.0),
            // Less than SAME_TIME before a keyframe is at it.
            (1.0 - SAME_TIME / 2.0, &EVERY_SECOND[..], 1.0),
            // None at or before: the start of the file.
            (0.5, &[1.0, 2.0][..], 0.0),
            (3.0, &[][..], 0.0),
        ];
        for (time, keyframes, expected) in cases {
            assert_eq!(
                keyframe_before(time, keyframes),
                expected,
                "keyframe_before({time}, {keyframes:?})"
            );
        }
    }

    // --- copy_cut ---

    #[test]
    fn each_range_starts_at_the_keyframe_before_it_and_keeps_its_end() {
        let plan = copy_cut(&[range(1.5, 3.0), range(4.2, 6.0)], &EVERY_SECOND).unwrap();

        assert_eq!(plan.pieces, [copy(1.0, 3.0), copy(4.0, 6.0)]);
        assert_eq!(plan.landings, [landing(1.5, 1.0), landing(4.2, 4.0)]);
        assert_eq!(plan.output_duration, 4.0);
        assert_eq!(plan.encoded_seconds, 0.0);
    }

    #[test]
    fn a_range_that_starts_on_a_keyframe_stays() {
        let plan = copy_cut(&[range(2.0, 3.5)], &EVERY_SECOND).unwrap();

        assert_eq!(plan.pieces, [copy(2.0, 3.5)]);
        assert_eq!(plan.landings, [landing(2.0, 2.0)]);
        assert_eq!(plan.output_duration, 1.5);
    }

    #[test]
    fn a_range_that_moves_back_into_the_piece_before_joins_it() {
        let plan = copy_cut(&[range(0.0, 2.5), range(2.7, 4.0)], &[0.0, 1.0, 2.0, 3.0]).unwrap();

        assert_eq!(plan.pieces, [copy(0.0, 4.0)]);
        assert_eq!(plan.landings, [landing(0.0, 0.0), landing(2.7, 2.5)]);
        assert_eq!(plan.output_duration, 4.0);
    }

    #[test]
    fn ranges_that_are_empty_out_of_order_or_overlapping_are_refused() {
        let cases = [
            [range(0.0, 4.0), range(2.5, 3.5)],
            [range(3.0, 4.0), range(1.0, 2.0)],
            [range(1.0, 1.0), range(2.0, 3.0)],
            [range(1.0, 2.0), range(4.0, 3.0)],
        ];
        for kept in cases {
            assert_invalid(copy_cut(&kept, &EVERY_SECOND), &format!("{kept:?}"));
        }
    }

    #[test]
    fn a_range_before_the_first_keyframe_starts_at_the_start_of_the_file() {
        let plan = copy_cut(&[range(0.2, 1.0)], &[0.5, 1.5]).unwrap();

        assert_eq!(plan.pieces, [copy(0.0, 1.0)]);
        assert_eq!(plan.landings, [landing(0.2, 0.0)]);
        assert_eq!(plan.output_duration, 1.0);
    }

    #[test]
    fn no_ranges_or_a_time_that_is_no_number_is_refused() {
        assert_invalid(copy_cut(&[], &EVERY_SECOND), "no ranges");
        for (start, end) in [
            (f64::NAN, 3.0),
            (1.0, f64::NAN),
            (1.0, f64::INFINITY),
            (f64::NEG_INFINITY, 3.0),
        ] {
            assert_invalid(
                copy_cut(&[range(start, end)], &EVERY_SECOND),
                &format!("copy_cut([{start}, {end}])"),
            );
        }
    }

    // --- note ---

    #[test]
    fn the_note_says_nothing_when_every_cut_landed_where_planned() {
        let exact = plan_with(vec![landing(0.0, 0.0), landing(3.0, 3.0)]);
        assert_eq!(exact.note(), None);

        let nearly = plan_with(vec![landing(1.0 + SAME_TIME / 2.0, 1.0)]);
        assert_eq!(nearly.note(), None);
    }

    #[test]
    fn the_note_names_keyframes_and_the_largest_shift() {
        let shifted = plan_with(vec![landing(1.5, 1.0), landing(4.2, 4.0)]);

        let note = shifted.note().expect("the cuts moved");

        assert!(note.contains("keyframe"), "{note}");
        assert!(note.contains("0.5 s"), "{note}");
        assert!(!note.contains("0.2 s"), "only the largest shift: {note}");
    }

    // --- project_cut ---

    #[test]
    fn a_project_that_keeps_the_whole_source_needs_no_cut() {
        assert_eq!(project_cut(&six_seconds(), &EVERY_SECOND), Ok(None));
        assert!(keeps_whole(&six_seconds()));
    }

    #[test]
    fn a_split_alone_still_keeps_the_whole_source_and_a_trim_does_not() {
        let split = six_seconds().apply(&Edit::Split { time: 3.0 }).unwrap();
        let trimmed = six_seconds().apply(&Edit::TrimEnd { time: 5.0 }).unwrap();

        assert!(keeps_whole(&split));
        assert!(!keeps_whole(&trimmed));
    }

    #[test]
    fn a_trimmed_start_moves_back_to_its_keyframe() {
        let trimmed = six_seconds().apply(&Edit::TrimStart { time: 1.5 }).unwrap();

        let plan = project_cut(&trimmed, &EVERY_SECOND)
            .unwrap()
            .expect("a cut");

        assert_eq!(plan.pieces, [copy(1.0, 6.0)]);
        assert_eq!(plan.output_duration, 5.0);
    }

    #[test]
    fn a_removed_middle_leaves_two_pieces() {
        let removed = six_seconds()
            .apply(&Edit::Remove {
                start: 2.5,
                end: 3.5,
            })
            .unwrap();

        let plan = project_cut(&removed, &EVERY_SECOND)
            .unwrap()
            .expect("a cut");

        // 3.5 moves back to 3, which is still after the first piece's end.
        assert_eq!(plan.pieces, [copy(0.0, 2.5), copy(3.0, 6.0)]);
        assert_eq!(plan.landings, [landing(0.0, 0.0), landing(3.5, 3.0)]);
        assert_eq!(plan.output_duration, 5.5);
    }

    // --- serialisation ---

    #[test]
    fn a_plan_serialises_with_camel_case_keys() {
        let plan = copy_cut(&[range(1.5, 3.0)], &EVERY_SECOND).unwrap();

        let value = serde_json::to_value(&plan).unwrap();

        assert_eq!(
            value,
            json!({
                "pieces": [{"start": 1.0, "end": 3.0, "how": "copy"}],
                "landings": [{"planned": 1.5, "actual": 1.0}],
                "outputDuration": 2.0,
                "encodedSeconds": 0.0,
            })
        );
    }
}
