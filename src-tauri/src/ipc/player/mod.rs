//! Player commands in, player events out. The rules live in `audio`.

mod commands;
mod handle;
mod runtime;

pub use commands::*;
pub use handle::{Pending, PlayerHandle};
#[cfg(test)]
pub(super) use runtime::PANIC_NOTICE;
pub(super) use runtime::report_playback_failure;
pub use runtime::{start, stop};

use crate::audio::{Engine, Player};

/// Events sent to the UI. Mirrored in `src/lib/ipc.ts`.
pub const PLAYER_CHANGED: &str = "player-changed";
pub const PLAYER_POSITION: &str = "player-position";

/// libmpv in the app, stand-ins in tests.
pub(super) type AppPlayer = Player<Box<dyn Engine>>;
