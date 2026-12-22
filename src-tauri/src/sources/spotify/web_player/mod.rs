//! Spotify songs played inside Spotify's own web player, in a hidden window on
//! the playback account (ADR 0004). Lumen presses the player's own buttons and
//! reads what it shows. The window is muted unless it clearly plays the song
//! asked for, and the safety gate can refuse every start. The gate itself and
//! its page-safety rules are in `lumen-core`, shared with live search. Quick
//! skips settle before a page is asked for.

mod driver;
mod engine;
mod page;
mod rules;

#[cfg(test)]
pub use driver::LOOK_EVERY;
pub use driver::{Driver, Page, PageError};
pub use engine::{Command, WebEngine, WebHandle, web_engine};
#[cfg(test)]
pub use lumen_core::sources::spotify::AdCounts;
#[cfg(test)]
pub(crate) use lumen_core::sources::spotify::MemoryGate;
pub use lumen_core::sources::spotify::{
    AdStep, Gate, GateStore, GateStoreError, Paused, Seen, StopReason, classify, navigation_stop,
};
pub use page::{
    Action, LEAVE_CALL, Reading, SCRIPT, action_call, hear_call, is_track_id, location, parse,
    state_call, track_url,
};
