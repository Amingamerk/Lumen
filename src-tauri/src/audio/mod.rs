//! Playback: the player's state and rules, over an engine that makes the sound.

mod engine;
mod local;
mod mpv;
mod mpv_events;
mod player;
mod route;
mod state;

#[cfg(test)]
mod fake;
#[cfg(test)]
mod mpv_events_tests;
#[cfg(test)]
mod mpv_tests;
#[cfg(test)]
mod real_audio_tests;
#[cfg(test)]
mod simulated;

pub use engine::{AudioDevice, Engine, EngineError, EngineEvent, Media};
#[cfg(test)]
pub use fake::{FakeEngine, FakeTracks};
pub use local::{file_media, play_file_arg};
pub use mpv::{Heard, MpvEngine, MpvEvents, MpvShutdown};
#[cfg(test)]
pub(crate) use player::SNAPSHOTS;
pub use player::{
    AHEAD_DELAY, DEFAULT_VOLUME, Fetch, Lookup, MatchRequest, NoStream, Placement, Player,
    PlayerError, RadioContext, RadioTicket, Refill, RefillTicket, TrackLookup,
};
pub use route::RoutingEngine;
#[cfg(test)]
pub use simulated::SimulatedEngine;
pub use state::{
    LoadingStage, NowPlaying, PlaybackStatus, PlayerEvent, PlayerPosition, PlayerState, QueueItem,
    QueueSlice, Skipped,
};
