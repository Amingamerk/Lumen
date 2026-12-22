//! Platform-neutral core modules shared between the Windows desktop app
//! (`src-tauri`); it also builds and is tested on Linux.

pub mod art;
pub mod audio;
pub mod catalog;
pub mod guard;
pub mod library;
pub mod logging;
pub mod matching;
pub mod paths;
pub mod queue;
pub mod rate_limit;
pub mod recs;
pub mod release;
pub mod resolver;
pub mod secrets;
pub mod sources;
pub mod state;
pub mod sync;
