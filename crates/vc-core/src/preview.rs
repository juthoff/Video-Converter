//! Cheap previews: which frames stand for a file, and where their cache lives.
//!
//! Only the arithmetic is here. `vc-ffmpeg` makes the pictures and the shell stores them.

/// Height of a file's poster frame, in pixels: enough for a row of the Library on a dense
/// display.
pub const POSTER_HEIGHT: u32 = 180;

/// Height of one frame of a thumbnail strip, in pixels.
pub const STRIP_HEIGHT: u32 = 90;

/// How many frames a thumbnail strip has. Each one costs a seek to a keyframe and the decoding
/// of one picture, so the time for a strip does not grow with the length of the file.
pub const STRIP_FRAMES: usize = 20;

/// The furthest into a file its poster frame is taken, in seconds.
const LATEST_POSTER: f64 = 60.0;

/// The name of the cache folder for the previews of one file.
///
/// A file that was replaced or edited has another size or modification time and so gets another
/// key; the stale previews are simply never asked for again.
///
/// The hash is FNV-1a 64, written out here and not taken from `std`: `DefaultHasher` may change
/// between Rust versions, and every change would orphan the whole cache.
pub fn cache_key(path: &str, size: u64, modified_ms: u64) -> String {
    // INVARIANT: the FNV-1a 64 offset basis and prime (isthe.com/chongo/tech/comp/fnv) and the
    // order of the bytes below name folders on disk: a change orphans every cached preview.
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let bytes = path
        .bytes()
        // Ends the path, so that it cannot run into the numbers that follow.
        .chain([0])
        .chain(size.to_le_bytes())
        .chain(modified_ms.to_le_bytes());
    let hash = bytes.fold(OFFSET_BASIS, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(PRIME)
    });
    format!("{hash:016x}")
}

/// A duration that can be divided up: known, finite and above zero.
fn usable(duration: Option<f64>) -> Option<f64> {
    duration.filter(|seconds| seconds.is_finite() && *seconds > 0.0)
}

/// Where in a file its poster frame is taken, in seconds: a tenth in, which is past most
/// logos and black openings, but never more than a minute.
pub fn poster_time(duration: Option<f64>) -> f64 {
    usable(duration).map_or(0.0, |seconds| (seconds / 10.0).min(LATEST_POSTER))
}

/// Where the `count` frames of a strip are taken, in seconds: the middle of each of `count`
/// equal parts. A file of unknown length gets one frame, from its start.
pub fn strip_times(duration: Option<f64>, count: usize) -> Vec<f64> {
    if count == 0 {
        return Vec::new();
    }
    match usable(duration) {
        #[allow(clippy::cast_precision_loss)] // A strip has a handful of frames.
        Some(seconds) => (0..count)
            .map(|index| (index as f64 + 0.5) * seconds / count as f64)
            .collect(),
        None => vec![0.0],
    }
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check:
    //!
    //! Sizes
    //! 1. A poster is 180 pixels high, a strip frame 90, and a strip has 20 frames:
    //!    `POSTER_HEIGHT`, `STRIP_HEIGHT`, `STRIP_FRAMES`.
    //!
    //! `cache_key`
    //! 2. The test's own FNV-1a 64 gives the published test vectors, so it can stand in as the
    //!    independent implementation: return value of `fnv1a64` (a test helper).
    //! 3. The key is FNV-1a 64 over the path's UTF-8 bytes, one 0 byte, the size and the
    //!    modification time as 8 little-endian bytes each, written as 16 lowercase hex digits, for
    //!    plain, Unicode and empty paths and for zero and the largest numbers: `cache_key()`
    //!    against the reference, its length and characters.
    //! 4. The same input gives the same key: `cache_key()` twice.
    //! 5. A change of the path, the size or the modification time alone gives another key:
    //!    `cache_key()`.
    //!
    //! `poster_time`
    //! 6. A tenth of the duration, at most 60 seconds: return value for 20, 0.5, 599, 600, 601
    //!    and 7200 seconds.
    //! 7. An unknown, NaN, infinite, zero or negative duration gives 0: return value.
    //!
    //! `strip_times`
    //! 8. The middles of `count` equal parts: return value for (100, 4), (10, 1) and (7200, 20).
    //! 9. Every time of a 20-frame strip lies inside the film and the times rise: return value.
    //! 10. A count of 0 gives no times, whatever the duration: return value.
    //! 11. An unknown, NaN, infinite, zero or negative duration gives the single time 0 for any
    //!     count above 0: return value.

    use super::*;

    /// How far two times may be apart and still count as the same: far below a frame.
    const TOLERANCE: f64 = 1e-9;

    fn assert_time(actual: f64, expected: f64, what: &str) {
        assert!(
            (actual - expected).abs() <= TOLERANCE,
            "{what}: {actual} is not {expected}"
        );
    }

    fn assert_times(actual: &[f64], expected: &[f64], what: &str) {
        assert_eq!(actual.len(), expected.len(), "{what}: {actual:?}");
        for (index, (got, want)) in actual.iter().zip(expected).enumerate() {
            assert_time(*got, *want, &format!("{what}, time {index} of {actual:?}"));
        }
    }

    /// FNV-1a with 64 bits, written here from its definition: the reference `cache_key` must
    /// agree with.
    fn fnv1a64(bytes: &[u8]) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        hash
    }

    /// The key as the contract defines it, computed with [`fnv1a64`].
    fn reference_key(path: &str, size: u64, modified_ms: u64) -> String {
        let mut bytes = path.as_bytes().to_vec();
        bytes.push(0);
        bytes.extend_from_slice(&size.to_le_bytes());
        bytes.extend_from_slice(&modified_ms.to_le_bytes());
        format!("{:016x}", fnv1a64(&bytes))
    }

    // ----- sizes -----

    #[test]
    fn a_poster_is_180_high_a_strip_frame_90_and_a_strip_has_20_frames() {
        assert_eq!(POSTER_HEIGHT, 180);
        assert_eq!(STRIP_HEIGHT, 90);
        assert_eq!(STRIP_FRAMES, 20);
    }

    // ----- cache_key -----

    #[test]
    fn the_reference_fnv1a64_gives_the_published_test_vectors() {
        // From the FNV reference test suite (also in Go's hash/fnv tests).
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a64(b"abc"), 0xe71f_a219_0541_574b);
    }

    #[test]
    fn the_key_is_fnv1a64_over_path_zero_byte_size_and_time_as_16_lowercase_hex_digits() {
        for (path, size, modified_ms) in [
            (
                "/Users/me/Movies/Film (2020).mkv",
                4_831_838_208,
                1_733_745_600_123,
            ),
            ("/Volumes/NAS/Filme/Über – Ein Film ü.mp4", 1, 0),
            (
                "C:\\Users\\me\\Videos\\clip.mov",
                169_753,
                1_700_000_000_000,
            ),
            ("", 0, 0),
            ("/x", u64::MAX, u64::MAX),
        ] {
            let key = cache_key(path, size, modified_ms);

            assert_eq!(
                key,
                reference_key(path, size, modified_ms),
                "{path:?}, {size}, {modified_ms}"
            );
            assert_eq!(key.len(), 16, "{key:?}");
            assert!(
                key.chars()
                    .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)),
                "{key:?} is not lowercase hex"
            );
        }
    }

    #[test]
    fn the_same_input_gives_the_same_key() {
        let first = cache_key("/videos/film.mkv", 1_000, 1_733_745_600_000);
        let second = cache_key("/videos/film.mkv", 1_000, 1_733_745_600_000);

        assert_eq!(first, second);
    }

    #[test]
    fn a_change_of_path_size_or_time_alone_gives_another_key() {
        let base = cache_key("/videos/film.mkv", 1_000, 1_733_745_600_000);

        for (what, other) in [
            (
                "path",
                cache_key("/videos/film2.mkv", 1_000, 1_733_745_600_000),
            ),
            (
                "path case",
                cache_key("/videos/Film.mkv", 1_000, 1_733_745_600_000),
            ),
            (
                "size",
                cache_key("/videos/film.mkv", 1_001, 1_733_745_600_000),
            ),
            (
                "time",
                cache_key("/videos/film.mkv", 1_000, 1_733_745_600_001),
            ),
            // Size and time swapped: each number has its own place.
            (
                "swapped",
                cache_key("/videos/film.mkv", 1_733_745_600_000, 1_000),
            ),
        ] {
            assert_ne!(other, base, "{what}");
        }
    }

    // ----- poster_time -----

    #[test]
    fn the_poster_is_taken_a_tenth_into_the_film_at_most_60_seconds() {
        for (duration, expected) in [
            (20.0, 2.0),
            (0.5, 0.05),
            (599.0, 59.9),
            (600.0, 60.0),
            (601.0, 60.0),
            (7200.0, 60.0),
        ] {
            assert_time(
                poster_time(Some(duration)),
                expected,
                &format!("{duration} s"),
            );
        }
    }

    #[test]
    fn an_unusable_duration_puts_the_poster_at_0() {
        for duration in [
            None,
            Some(f64::NAN),
            Some(f64::INFINITY),
            Some(f64::NEG_INFINITY),
            Some(0.0),
            Some(-5.0),
        ] {
            assert_time(poster_time(duration), 0.0, &format!("{duration:?}"));
        }
    }

    // ----- strip_times -----

    #[test]
    fn the_strip_takes_the_middles_of_equal_parts() {
        assert_times(
            &strip_times(Some(100.0), 4),
            &[12.5, 37.5, 62.5, 87.5],
            "100 s, 4",
        );
        assert_times(&strip_times(Some(10.0), 1), &[5.0], "10 s, 1");
        let two_hours: Vec<f64> = (0..20).map(|i| 180.0 + 360.0 * f64::from(i)).collect();
        assert_times(&strip_times(Some(7200.0), 20), &two_hours, "7200 s, 20");
    }

    #[test]
    fn every_time_of_a_strip_lies_inside_the_film_and_the_times_rise() {
        let duration = 6730.48;

        let times = strip_times(Some(duration), 20);

        assert_eq!(times.len(), 20, "{times:?}");
        assert!(
            times.iter().all(|time| *time > 0.0 && *time < duration),
            "{times:?}"
        );
        assert!(times.windows(2).all(|pair| pair[0] < pair[1]), "{times:?}");
    }

    #[test]
    fn a_count_of_0_gives_no_times() {
        for duration in [Some(100.0), None, Some(f64::NAN)] {
            assert_eq!(strip_times(duration, 0), Vec::<f64>::new(), "{duration:?}");
        }
    }

    #[test]
    fn an_unusable_duration_gives_the_single_time_0() {
        for duration in [
            None,
            Some(f64::NAN),
            Some(f64::INFINITY),
            Some(f64::NEG_INFINITY),
            Some(0.0),
            Some(-5.0),
        ] {
            for count in [1, 20] {
                assert_times(
                    &strip_times(duration, count),
                    &[0.0],
                    &format!("{duration:?}, {count}"),
                );
            }
        }
    }
}
