//! The platform-neutral side of playback: what an engine is asked, what it
//! answers, and the state the player shows. The libmpv engine stays in the app.

mod crossfade;
mod engine;
mod equalizer;
#[cfg(any(test, feature = "test-support"))]
mod fake;
mod state;

pub use crossfade::{
    MAX_CROSSFADE_SECS, MIN_RAMP, can_crossfade, clamp_crossfade_secs, crossfade_from_setting,
    deck_volume, fade_levels, fade_progress, ramp_length,
};
pub use engine::{AudioDevice, Engine, EngineError, EngineEvent, Media};
pub use equalizer::{
    BAND_COUNT, BAND_FREQUENCIES, BAND_LIMIT_DB, Equalizer, LOUDNESS_FILTER, PRESET_CUSTOM,
    PRESET_FLAT, PRESETS, audio_filter, preset_bands,
};
#[cfg(any(test, feature = "test-support"))]
pub use fake::{Fake, FakeEngine};
pub use state::{
    LoadingStage, NowPlaying, PlaybackStatus, PlayerEvent, PlayerPosition, PlayerState, QueueItem,
    QueueSlice, Skipped,
};
