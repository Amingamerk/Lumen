//! Spotify songs played inside Spotify's own web player, in a hidden window on
//! the playback account (ADR 0004). Lumen presses the player's own buttons and
//! reads what it shows. The window is muted unless it clearly plays the song
//! asked for, and the safety gate paces every start.

mod driver;
mod engine;
mod gate;
mod page;
mod rules;
mod safety;

#[cfg(test)]
pub use driver::LOOK_EVERY;
pub use driver::{Driver, Page, PageError};
pub use engine::{Command, WebEngine, WebHandle, web_engine};
#[cfg(test)]
pub use gate::AdCounts;
#[cfg(test)]
pub(crate) use gate::tests::MemoryGate;
pub use gate::{AdStep, Gate, GateStore, GateStoreError, Paused, StopReason};
pub use page::{
    Action, LEAVE_CALL, Reading, SCRIPT, action_call, hear_call, is_track_id, location, parse,
    state_call, track_url,
};
pub use safety::{Seen, classify, navigation_stop};
