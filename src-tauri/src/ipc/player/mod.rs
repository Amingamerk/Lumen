//! Player commands in, player events out. The rules live in `audio`.

mod commands;
mod handle;
mod runtime;

pub use commands::{
    change_volume, clear_queue, cycle_repeat, get_player_state, get_queue, get_queue_history,
    jump_to_queue_entry, move_queue_entry, next_track, play_collection, play_search_result,
    previous_track, queue_track, remove_queue_entry, seek, seek_by, set_volume, switch_source,
    toggle_play, toggle_shuffle,
};
pub use handle::{Pending, PlayerHandle};
pub use runtime::{AudioThread, start, stop};

use crate::audio::{Engine, Player};

/// Events sent to the UI. Mirrored in `src/lib/ipc.ts`.
pub const PLAYER_CHANGED: &str = "player-changed";
pub const PLAYER_POSITION: &str = "player-position";

/// libmpv in the app, stand-ins in tests.
pub(super) type AppPlayer = Player<Box<dyn Engine>>;
