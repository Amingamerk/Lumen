//! The music services. Each one stays in its own module, so a break in one does
//! not take down the others. Everything but Spotify's playback account (ADR
//! 0004) lives in `lumen-core`; it is re-exported here, so `crate::sources::`
//! paths keep working.

pub mod spotify;

pub use lumen_core::sources::*;
