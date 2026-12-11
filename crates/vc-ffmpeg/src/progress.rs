//! Reads what FFmpeg prints with `-progress pipe:1`: blocks of `key=value` lines, one block
//! about twice a second, each ending with `progress=continue` or `progress=end`.

/// Seconds of output written so far, from one line of `-progress` output. `None` for every
/// other line and for a time FFmpeg does not know yet (`N/A`).
pub fn out_time(line: &str) -> Option<f64> {
    let (key, value) = line.trim().split_once('=')?;
    // EXTERNAL: `out_time_ms` holds microseconds too, despite its name; FFmpeg kept the
    // mistake for the scripts that rely on it. Older versions print only that key.
    if !matches!(key.trim(), "out_time_us" | "out_time_ms") {
        return None;
    }
    let microseconds: u64 = value.trim().parse().ok()?;
    #[allow(clippy::cast_precision_loss)] // Exact up to 2^53 microseconds: 285 years.
    Some(microseconds as f64 / 1_000_000.0)
}

/// How far a job is, from 0 to 1. `None` when the length of the file is not known, so that
/// the UI shows "working" and not a number it made up.
pub fn fraction(out_time: f64, duration: Option<f64>) -> Option<f64> {
    let duration = duration.filter(|seconds| seconds.is_finite() && *seconds > 0.0)?;
    Some((out_time / duration).clamp(0.0, 1.0))
}

/// How many times as fast as the film plays the work goes, from a line `speed=1.5x`. `None` for
/// every other line, and while FFmpeg does not know (`N/A`).
pub fn speed(line: &str) -> Option<f64> {
    let (key, value) = line.trim().split_once('=')?;
    if key.trim() != "speed" {
        return None;
    }
    let speed: f64 = value.trim().strip_suffix('x')?.trim().parse().ok()?;
    Some(speed).filter(|speed| speed.is_finite() && *speed > 0.0)
}

/// Roughly how many seconds the work takes still, at `speed`. `None` when the length of the
/// film or the speed is not known.
pub fn seconds_left(out_time: f64, duration: Option<f64>, speed: Option<f64>) -> Option<f64> {
    let duration = duration.filter(|seconds| seconds.is_finite() && *seconds > 0.0)?;
    let speed = speed.filter(|speed| speed.is_finite() && *speed > 0.0)?;
    Some((duration - out_time).max(0.0) / speed)
}

#[cfg(test)]
mod tests {
    //! Scenarios and the attributes they check (pure functions, no FFmpeg):
    //!
    //! `out_time`
    //! 1. `out_time_us=` is the output time in microseconds: return value for 1500000, 0 and a
    //!    two-hour value.
    //! 2. `out_time_ms=` is in microseconds too, as FFmpeg writes it: return value.
    //! 3. Surrounding spaces, tabs and the `\r` of a Windows line ending are tolerated: return
    //!    value.
    //! 4. `N/A`, a negative value, an empty value and a value that is no number give nothing:
    //!    `None`.
    //! 5. Other keys (`frame=`, `progress=`, the clock form `out_time=00:00:01.500000`), an empty
    //!    line and text without `=` give nothing: `None`.
    //!
    //! `fraction`
    //! 6. The output time over the duration: return value for 0, a quarter, a half and the end.
    //! 7. It is clamped to 0..=1: return value for a time past the end and a negative time.
    //! 8. An unknown, zero, negative, NaN or infinite duration gives nothing: `None`.
    //!
    //! `speed` and `seconds_left`
    //! 9. `speed=1.5x` is 1.5, also with spaces; `N/A`, 0, a value without `x` and other keys
    //!    give nothing: return value.
    //! 10. The time left is what is left of the film over the speed, never below 0; without a
    //!     usable length or speed it is not known: return value.

    use super::*;

    /// Far below anything a progress bar could show.
    const TOLERANCE: f64 = 1e-9;

    fn assert_seconds(actual: Option<f64>, expected: f64, what: &str) {
        match actual {
            Some(seconds) => assert!(
                (seconds - expected).abs() <= TOLERANCE,
                "{what}: {seconds} is not {expected}"
            ),
            None => panic!("{what}: None, expected {expected}"),
        }
    }

    // ----- out_time -----

    #[test]
    fn out_time_us_is_the_output_time_in_microseconds() {
        assert_seconds(out_time("out_time_us=1500000"), 1.5, "1.5 s");
        assert_seconds(out_time("out_time_us=0"), 0.0, "0 s");
        assert_seconds(out_time("out_time_us=7200000000"), 7200.0, "two hours");
    }

    #[test]
    fn out_time_ms_is_in_microseconds_too() {
        // FFmpeg's `out_time_ms` has always held microseconds, despite its name.
        assert_seconds(out_time("out_time_ms=1500000"), 1.5, "out_time_ms");
    }

    #[test]
    fn surrounding_whitespace_and_a_carriage_return_are_tolerated() {
        for line in [
            "out_time_us=1500000\r",
            "  out_time_us=1500000  ",
            "\tout_time_us=1500000\r\n",
        ] {
            assert_seconds(out_time(line), 1.5, &format!("{line:?}"));
        }
    }

    #[test]
    fn a_value_that_is_not_a_time_gives_nothing() {
        for line in [
            "out_time_us=N/A",
            "out_time_ms=N/A",
            "out_time_us=-1",
            "out_time_us=-1500000",
            "out_time_us=",
            "out_time_us=abc",
            "out_time_us=1.5x",
        ] {
            assert_eq!(out_time(line), None, "{line:?}");
        }
    }

    #[test]
    fn other_keys_empty_lines_and_garbage_give_nothing() {
        for line in [
            "frame=12",
            "progress=continue",
            "progress=end",
            "out_time=00:00:01.500000",
            "total_size=1024",
            "",
            "   ",
            "out_time_us",
            "garbage",
            "xout_time_us=1500000",
        ] {
            assert_eq!(out_time(line), None, "{line:?}");
        }
    }

    // ----- fraction -----

    #[test]
    fn the_fraction_is_the_output_time_over_the_duration() {
        for (time, expected) in [(0.0, 0.0), (2.5, 0.25), (5.0, 0.5), (10.0, 1.0)] {
            assert_seconds(
                fraction(time, Some(10.0)),
                expected,
                &format!("{time} of 10"),
            );
        }
    }

    #[test]
    fn the_fraction_is_clamped_to_0_and_1() {
        assert_seconds(fraction(12.0, Some(10.0)), 1.0, "past the end");
        assert_seconds(fraction(-1.0, Some(10.0)), 0.0, "before the start");
    }

    #[test]
    fn an_unusable_duration_gives_no_fraction() {
        for duration in [
            None,
            Some(0.0),
            Some(-5.0),
            Some(f64::NAN),
            Some(f64::INFINITY),
            Some(f64::NEG_INFINITY),
        ] {
            assert_eq!(fraction(1.0, duration), None, "{duration:?}");
        }
    }

    // ----- speed and seconds_left -----

    #[test]
    fn the_speed_is_read_from_its_line() {
        assert_seconds(speed("speed=1.5x"), 1.5, "1.5x");
        assert_seconds(speed("speed= 12.3x\r"), 12.3, "spaces");
        for line in [
            "speed=N/A",
            "speed=0x",
            "speed=1.5",
            "speed=-2x",
            "fps=25",
            "",
        ] {
            assert_eq!(speed(line), None, "{line:?}");
        }
    }

    #[test]
    fn the_time_left_is_what_is_left_over_the_speed() {
        assert_seconds(
            seconds_left(20.0, Some(100.0), Some(2.0)),
            40.0,
            "half speed",
        );
        assert_seconds(
            seconds_left(120.0, Some(100.0), Some(2.0)),
            0.0,
            "past the end",
        );
        assert_eq!(seconds_left(20.0, None, Some(2.0)), None);
        assert_eq!(seconds_left(20.0, Some(f64::NAN), Some(2.0)), None);
        assert_eq!(seconds_left(20.0, Some(100.0), None), None);
        assert_eq!(seconds_left(20.0, Some(100.0), Some(0.0)), None);
    }
}
