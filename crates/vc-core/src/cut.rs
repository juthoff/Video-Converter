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
    /// Its frames are encoded again, to match the stream they join (`crate::smart_cut`): a piece
    /// that starts or ends between keyframes.
    Encode,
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
    check_kept(kept)?;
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
    Ok(plan_of(pieces, landings))
}

/// The plan of `pieces`, with their length and how much of it is encoded.
fn plan_of(pieces: Vec<Piece>, landings: Vec<Landing>) -> CutPlan {
    let length = |piece: &Piece| piece.end - piece.start;
    CutPlan {
        output_duration: pieces.iter().map(length).sum(),
        encoded_seconds: pieces
            .iter()
            .filter(|piece| piece.how == How::Encode)
            .map(length)
            .sum(),
        pieces,
        landings,
    }
}

/// Refuses `kept` unless it is one or more ranges of finite times, each longer than nothing and
/// starting at or after the end of the one before.
fn check_kept(kept: &[Range]) -> Result<(), CoreError> {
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
    // before (`EditList::kept_ranges` gives them so). Otherwise copy_cut could land a joined
    // range late, and exact_cut would take frames twice or out of order.
    let ordered = kept.iter().all(|range| range.end > range.start)
        && kept.windows(2).all(|pair| pair[1].start >= pair[0].end);
    if !ordered {
        return Err(CoreError::InvalidArgument(
            "The parts to keep overlap or are out of order.".to_owned(),
        ));
    }
    Ok(())
}

/// The pieces that keep exactly `kept`, the ranges of the source, frame for frame: what lies
/// between keyframes at either edge of a range is encoded, the rest from keyframe to keyframe is
/// copied. A range that holds no keyframe is encoded whole. A range that ends at `duration`, the
/// end of the source, or on a keyframe has its end copied. Neighbouring pieces of a range that
/// are both encoded become one.
///
/// Every landing is where it was planned. Fails like [`copy_cut`].
pub fn exact_cut(kept: &[Range], keyframes: &[f64], duration: f64) -> Result<CutPlan, CoreError> {
    check_kept(kept)?;
    let on_keyframe = |time: f64| keyframes.iter().any(|k| (k - time).abs() < SAME_TIME);
    let mut pieces = Vec::new();
    for range in kept {
        let (start, end) = (range.start, range.end);
        // A keyframe just before `start` (within SAME_TIME) counts, so the start is on it; one at
        // `end` does not: it starts nothing this range keeps.
        let inside = |k: &&f64| **k > start - SAME_TIME && **k < end - SAME_TIME;
        let mut own: Vec<Piece> = Vec::new();
        let mut add = |piece_start: f64, piece_end: f64, how: How| {
            // Also drops the negative head left when `first` lies just before `start`
            // (see `inside`).
            if piece_end - piece_start < SAME_TIME {
                return;
            }
            match own.last_mut() {
                // Two encoded pieces in a row are one encode.
                Some(before) if before.how == How::Encode && how == How::Encode => {
                    before.end = piece_end;
                }
                _ => own.push(Piece {
                    start: piece_start,
                    end: piece_end,
                    how,
                }),
            }
        };
        // INVARIANT: `keyframes` is sorted ascending (vc-ffmpeg's keyframe list is), so these
        // are the first and last keyframe inside the range.
        // Each scan is linear, which is fine for a film's few thousand keyframes.
        match (
            keyframes.iter().find(inside),
            keyframes.iter().rev().find(inside),
        ) {
            (Some(&first), Some(&last)) => {
                add(start, first, How::Encode);
                // A copy can end anywhere a decoder needs nothing after: on a keyframe, or at
                // the end of the file. Otherwise the frames from the last keyframe are encoded.
                // `duration` is trusted as given: one too short copies tails between keyframes.
                if end > duration - SAME_TIME || on_keyframe(end) {
                    add(first, end, How::Copy);
                } else {
                    add(first, last, How::Copy);
                    add(last, end, How::Encode);
                }
            }
            _ => add(start, end, How::Encode),
        }
        pieces.extend(own);
    }
    let landings = kept
        .iter()
        .map(|range| Landing {
            planned: range.start,
            actual: range.start,
        })
        .collect();
    Ok(plan_of(pieces, landings))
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
    //! 11. `exact_cut` encodes from a range's start to the next keyframe and from the last
    //!     keyframe to its end, and copies between, landing every cut where planned: `pieces`,
    //!     `landings`, `output_duration`, `encoded_seconds`.
    //! 12. A start on a keyframe has no encoded head; an end on a keyframe or at the source's
    //!     duration has no encoded tail: `pieces`, `encoded_seconds`.
    //! 13. A range with no keyframe in it is encoded whole; one whose only keyframe lies inside
    //!     has its head and tail joined into one encoded piece: `pieces`, `encoded_seconds`.
    //! 14. Each range gets its own pieces, in order; pieces of different ranges never join, even
    //!     where they touch: `pieces`, `landings`, `output_duration`, `encoded_seconds`.
    //! 15. `exact_cut` refuses what `copy_cut` refuses: `CoreError::InvalidArgument`.
    //! 16. On a 2 h film with a keyframe every 2 s, under 5 % of the export is encoded and every
    //!     copied piece starts on a keyframe: `encoded_seconds` / `output_duration`, `start` of
    //!     each copied piece, `output_duration`.
    //! 17. A range start less than `SAME_TIME` after or before a keyframe counts as on it: no
    //!     encoded head, the copy starts on the keyframe, the landing stays as planned: `pieces`,
    //!     `landings`, `encoded_seconds`.
    //! 18. A range end less than `SAME_TIME` from a keyframe, either side, or before the
    //!     source's duration counts as on it: no encoded tail; one further away is encoded:
    //!     `pieces`, `encoded_seconds`.
    //! 19. An encoded piece serialises with `how` as `"encode"`: JSON values.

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

    fn encode(start: f64, end: f64) -> Piece {
        Piece {
            start,
            end,
            how: How::Encode,
        }
    }

    fn landing(planned: f64, actual: f64) -> Landing {
        Landing { planned, actual }
    }

    /// Asserts that `actual` is `expected` but for rounding.
    fn assert_close(actual: f64, expected: f64, what: &str) {
        assert!(
            (actual - expected).abs() < 1e-9,
            "{what}: {actual}, expected {expected}"
        );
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

    // --- exact_cut ---

    /// The source of the `exact_cut` tests lasts 6 s, with a keyframe every second.
    const SIX: f64 = 6.0;

    #[test]
    fn an_exact_cut_encodes_the_edges_between_keyframes_and_copies_the_middle() {
        let plan = exact_cut(&[range(1.48, 4.2)], &EVERY_SECOND, SIX).unwrap();

        assert_eq!(
            plan.pieces,
            [encode(1.48, 2.0), copy(2.0, 4.0), encode(4.0, 4.2)]
        );
        assert_eq!(plan.landings, [landing(1.48, 1.48)]);
        assert_close(plan.output_duration, 2.72, "output_duration");
        assert_close(plan.encoded_seconds, 0.72, "encoded_seconds");
    }

    #[test]
    fn a_start_on_a_keyframe_has_no_encoded_head() {
        let plan = exact_cut(&[range(2.0, 4.2)], &EVERY_SECOND, SIX).unwrap();

        assert_eq!(plan.pieces, [copy(2.0, 4.0), encode(4.0, 4.2)]);
        assert_eq!(plan.landings, [landing(2.0, 2.0)]);
        assert_close(plan.encoded_seconds, 0.2, "encoded_seconds");
    }

    #[test]
    fn an_end_on_a_keyframe_or_at_the_end_of_the_source_has_no_encoded_tail() {
        let on_keyframe = exact_cut(&[range(1.5, 4.0)], &EVERY_SECOND, SIX).unwrap();
        let at_end = exact_cut(&[range(1.5, 6.0)], &EVERY_SECOND, SIX).unwrap();

        assert_eq!(on_keyframe.pieces, [encode(1.5, 2.0), copy(2.0, 4.0)]);
        assert_close(on_keyframe.encoded_seconds, 0.5, "on a keyframe");
        assert_eq!(at_end.pieces, [encode(1.5, 2.0), copy(2.0, 6.0)]);
        assert_close(at_end.encoded_seconds, 0.5, "at the end");
        assert_close(at_end.output_duration, 4.5, "at the end");
    }

    #[test]
    fn a_range_without_a_keyframe_is_encoded_whole() {
        let plan = exact_cut(&[range(2.2, 2.8)], &EVERY_SECOND, SIX).unwrap();

        assert_eq!(plan.pieces, [encode(2.2, 2.8)]);
        assert_eq!(plan.landings, [landing(2.2, 2.2)]);
        assert_close(plan.output_duration, 0.6, "output_duration");
        assert_close(plan.encoded_seconds, 0.6, "encoded_seconds");
    }

    #[test]
    fn a_range_whose_only_keyframe_is_inside_it_is_one_encoded_piece() {
        let plan = exact_cut(&[range(1.5, 2.5)], &EVERY_SECOND, SIX).unwrap();

        // Head 1.5–2 and tail 2–2.5 with nothing to copy between them join.
        assert_eq!(plan.pieces, [encode(1.5, 2.5)]);
        assert_close(plan.encoded_seconds, 1.0, "encoded_seconds");
    }

    #[test]
    fn each_range_gets_its_own_pieces_in_order() {
        let plan = exact_cut(&[range(0.5, 1.5), range(3.2, 5.5)], &EVERY_SECOND, SIX).unwrap();

        assert_eq!(
            plan.pieces,
            [
                encode(0.5, 1.5),
                encode(3.2, 4.0),
                copy(4.0, 5.0),
                encode(5.0, 5.5),
            ]
        );
        assert_eq!(plan.landings, [landing(0.5, 0.5), landing(3.2, 3.2)]);
        assert_close(plan.output_duration, 3.3, "output_duration");
        assert_close(plan.encoded_seconds, 2.3, "encoded_seconds");
    }

    #[test]
    fn encoded_pieces_of_different_ranges_never_join_even_where_they_touch() {
        let plan = exact_cut(&[range(1.2, 1.5), range(1.5, 1.8)], &EVERY_SECOND, SIX).unwrap();

        assert_eq!(plan.pieces, [encode(1.2, 1.5), encode(1.5, 1.8)]);
        assert_eq!(plan.landings, [landing(1.2, 1.2), landing(1.5, 1.5)]);
    }

    /// Half of `SAME_TIME`: a time this far from another counts as the same.
    const NEAR: f64 = SAME_TIME / 2.0;

    #[test]
    fn a_start_within_same_time_of_a_keyframe_counts_as_on_it() {
        for start in [2.0 + NEAR, 2.0 - NEAR] {
            let plan = exact_cut(&[range(start, 4.2)], &EVERY_SECOND, SIX).unwrap();

            assert_eq!(
                plan.pieces,
                [copy(2.0, 4.0), encode(4.0, 4.2)],
                "start {start}"
            );
            assert_eq!(plan.landings, [landing(start, start)], "start {start}");
            assert_close(plan.encoded_seconds, 0.2, &format!("start {start}"));
        }
    }

    #[test]
    fn an_end_within_same_time_of_a_keyframe_or_the_source_end_counts_as_on_it() {
        for end in [4.0 + NEAR, 4.0 - NEAR, SIX - NEAR] {
            let plan = exact_cut(&[range(1.5, end)], &EVERY_SECOND, SIX).unwrap();

            assert_eq!(plan.pieces, [encode(1.5, 2.0), copy(2.0, end)], "end {end}");
            assert_close(plan.encoded_seconds, 0.5, &format!("end {end}"));
        }
    }

    #[test]
    fn an_end_further_than_same_time_from_the_source_end_has_an_encoded_tail() {
        let end = SIX - 2.0 * SAME_TIME;

        let plan = exact_cut(&[range(1.5, end)], &EVERY_SECOND, SIX).unwrap();

        assert_eq!(
            plan.pieces,
            [encode(1.5, 2.0), copy(2.0, 5.0), encode(5.0, end)]
        );
    }

    #[test]
    fn an_exact_cut_refuses_what_a_copy_cut_refuses() {
        assert_invalid(exact_cut(&[], &EVERY_SECOND, SIX), "no ranges");
        for (start, end) in [
            (f64::NAN, 3.0),
            (1.0, f64::NAN),
            (1.0, f64::INFINITY),
            (f64::NEG_INFINITY, 3.0),
        ] {
            assert_invalid(
                exact_cut(&[range(start, end)], &EVERY_SECOND, SIX),
                &format!("exact_cut([{start}, {end}])"),
            );
        }
        for kept in [
            [range(0.0, 4.0), range(2.5, 3.5)],
            [range(3.0, 4.0), range(1.0, 2.0)],
            [range(1.0, 1.0), range(2.0, 3.0)],
            [range(1.0, 2.0), range(4.0, 3.0)],
        ] {
            assert_invalid(exact_cut(&kept, &EVERY_SECOND, SIX), &format!("{kept:?}"));
        }
    }

    #[test]
    fn a_long_film_with_keyframes_every_two_seconds_is_almost_all_copied() {
        let duration = 7200.0;
        let keyframes: Vec<f64> = (0..3600).map(|n| f64::from(n) * 2.0).collect();

        let plan = exact_cut(
            &[range(10.3, 2400.7), range(2500.1, 7000.9)],
            &keyframes,
            duration,
        )
        .unwrap();

        assert_close(plan.output_duration, 2390.4 + 4500.8, "output_duration");
        // Heads 10.3–12 and 2500.1–2502, tails 2400–2400.7 and 7000–7000.9.
        assert!(
            (plan.encoded_seconds - 5.2).abs() < 1e-6,
            "encoded_seconds: {}",
            plan.encoded_seconds
        );
        assert!(
            plan.encoded_seconds / plan.output_duration < 0.05,
            "{} of {} s encoded",
            plan.encoded_seconds,
            plan.output_duration
        );
        for piece in plan.pieces.iter().filter(|piece| piece.how == How::Copy) {
            assert!(
                keyframes.contains(&piece.start),
                "copied piece starts off a keyframe: {piece:?}"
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

    #[test]
    fn an_encoded_piece_serialises_with_how_encode() {
        let plan = exact_cut(&[range(1.5, 2.5)], &EVERY_SECOND, SIX).unwrap();

        let value = serde_json::to_value(&plan).unwrap();

        assert_eq!(
            value["pieces"],
            json!([{"start": 1.5, "end": 2.5, "how": "encode"}])
        );
        assert_eq!(value["encodedSeconds"], json!(1.0));
    }
}
