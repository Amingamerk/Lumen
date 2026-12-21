//! Playback: the player's state and rules, over an engine that makes the sound.

mod crossfade;
mod local;
mod mpv;
mod mpv_events;
mod player;
mod route;

#[cfg(test)]
mod fake_tracks;
#[cfg(test)]
mod mpv_events_tests;
#[cfg(test)]
mod mpv_tests;
#[cfg(test)]
mod real_audio_tests;
#[cfg(test)]
mod simulated;

#[cfg(test)]
pub use fake_tracks::FakeTracks;
pub use local::{file_media, play_file_arg};
#[cfg(test)]
pub use lumen_core::audio::FakeEngine;
pub use lumen_core::audio::{
    AudioDevice, Engine, EngineError, EngineEvent, Equalizer, Media, audio_filter,
    clamp_crossfade_secs, crossfade_from_setting,
};
pub use lumen_core::audio::{
    LoadingStage, NowPlaying, PlaybackStatus, PlayerEvent, PlayerPosition, PlayerState, QueueItem,
    QueueSlice, Skipped,
};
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
