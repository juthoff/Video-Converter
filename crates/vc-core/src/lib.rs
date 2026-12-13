//! Domain logic of Video Converter.
//!
//! This crate does no I/O and starts no processes, so everything in it can be unit-tested
//! without media files. See `docs/architecture.md`.

pub mod cut;
pub mod error;
pub mod export;
pub mod media;
pub mod media_player;
pub mod preview;
pub mod project;
pub mod project_file;
pub mod queue;
pub mod settings;
pub mod smart_cut;
