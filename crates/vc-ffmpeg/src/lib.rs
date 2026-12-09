//! The FFmpeg layer of Video Converter.
//!
//! FFmpeg and ffprobe run as separate processes (see `docs/decisions/0002-ffmpeg-as-sidecar.md`).
//! This crate builds their argument lists and parses what they print.

pub mod error;
pub mod job_log;
pub mod version;
