//! What the UI is told about playback. Mirrored in `src/lib/ipc.ts`. Nothing
//! here grows with the length of the Queue, except a slice, which is capped.

use serde::Serialize;

use crate::catalog::{SourceKind, TrackRow};
use crate::queue::Repeat;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaybackStatus {
    Idle,
    /// Real audio is being opened, and plays once it is.
    Loading,
    Playing,
    Paused,
    /// A stream was lost and a new one is on its way.
    Reconnecting,
    /// Real audio played to its end.
    Ended,
    Error,
}

/// How far a song has come while it is not heard yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "stage", rename_all = "camelCase")]
pub enum LoadingStage {
    /// Its stream is being resolved, or the web player is starting.
    Resolving,
    /// The stream is known, but its URL does not work before this Unix time.
    #[serde(rename_all = "camelCase")]
    Waiting { ready_at_ms: u64 },
    /// Whoever plays it is opening it.
    Opening,
}

/// The current Queue entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NowPlaying {
    pub key: u32,
    pub track: TrackRow,
    /// Whether the Recommender picked it.
    pub autoplay: bool,
    /// Played by itself, outside the Queue: it plays from its one source.
    pub alone: bool,
}

/// Everything about playback but the Queue's rows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerState {
    /// Grows with every change except the passing of time.
    pub revision: u64,
    pub status: PlaybackStatus,
    /// Set while loading or reconnecting only.
    pub loading_stage: Option<LoadingStage>,
    pub current: Option<NowPlaying>,
    /// The service whose audio the engine holds: none while nothing is loaded,
    /// or for a file or a sample.
    pub service: Option<SourceKind>,
    pub position_ms: u32,
    /// 0 while idle.
    pub duration_ms: u32,
    /// From 0 to 100.
    pub volume: u8,
    /// Whether there is an entry to go to, queued or recommendable.
    pub can_next: bool,
    /// Whether there is a Queue to go back in or restart.
    pub can_previous: bool,
    /// How many entries come after the current one.
    pub upcoming: usize,
    /// How many entries came before it.
    pub history: usize,
    /// Grows when the Queue changes.
    pub queue_revision: u64,
    pub shuffle: bool,
    pub repeat: Repeat,
    /// Why playback failed, in words for the user. Set in the error state only.
    pub error: Option<String>,
    /// The latest queued song that could not be played and was passed over.
    pub skipped: Option<Box<Skipped>>,
}

/// What is said of a queued song: that it was skipped because it could not be
/// played, or that it went from a service's web player to its match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Skipped {
    /// The Queue entry it is of, so the UI says it once.
    pub key: u32,
    /// In words for the user: the title, never where the audio came from.
    pub message: String,
}

/// The clock moving on. It belongs to the state with the same revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerPosition {
    pub revision: u64,
    pub position_ms: u32,
}

/// One upcoming Queue entry as a row shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueItem {
    pub key: u32,
    pub track: TrackRow,
    /// Whether the Recommender picked it.
    pub autoplay: bool,
}

/// Some consecutive upcoming entries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueSlice {
    pub queue_revision: u64,
    pub offset: usize,
    /// How many upcoming entries there are in all.
    pub total: usize,
    pub items: Vec<QueueItem>,
}

/// Something to announce.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayerEvent {
    Changed(Box<PlayerState>),
    Position(PlayerPosition),
}
