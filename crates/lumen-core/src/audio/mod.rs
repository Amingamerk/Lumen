//! The platform-neutral side of playback: what an engine is asked, what it
//! answers, and the state the player shows. The libmpv engine stays in the app.

mod engine;
mod equalizer;
#[cfg(any(test, feature = "test-support"))]
mod fake;
mod state;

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
