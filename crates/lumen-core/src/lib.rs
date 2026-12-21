//! Platform-neutral core modules shared between the Windows desktop app
//! (`src-tauri`) and headless Linux targets (`lumen-server`).

pub mod art;
pub mod audio;
pub mod catalog;
pub mod guard;
pub mod library;
pub mod logging;
pub mod matching;
pub mod paths;
pub mod queue;
pub mod recs;
pub mod release;
pub mod resolver;
pub mod secrets;
pub mod sources;
pub mod state;
pub mod sync;
