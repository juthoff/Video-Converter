//! The FFmpeg layer of Video Converter.
//!
//! FFmpeg and ffprobe run as separate processes (see `docs/decisions/0002-ffmpeg-as-sidecar.md`).
//! This crate builds their argument lists and parses what they print.

mod cache;
pub mod cover;
pub mod encoders;
pub mod error;
pub mod export;
mod input;
pub mod job;
pub mod job_log;
pub mod keyframes;
pub mod locate;
pub mod probe;
mod process;
pub mod progress;
pub mod proxy;
pub mod run;
pub mod thumbnail;
pub mod version;
