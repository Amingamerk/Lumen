//! What a library import tells the UI, the same for every service that reads
//! likes and playlists. The wire shape is mirrored in `src/lib/ipc.ts`.

use serde::Serialize;

/// Where an import stands.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ImportState {
    Idle,
    Importing,
    /// An earlier run left it unfinished.
    Paused,
    /// A fixed text says why.
    Stopped {
        message: String,
    },
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct PlaylistProgress {
    pub done: usize,
    pub total: usize,
}

/// All the UI may know.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportStatus {
    /// Rises with every change, so an older one can be dropped.
    pub revision: u64,
    #[serde(flatten)]
    pub state: ImportState,
    /// How many songs the imported list holds.
    pub imported: usize,
    /// How many likes the latest import has read.
    pub read: usize,
    /// How far the playlists have come, once all of them are known.
    pub playlists: Option<PlaylistProgress>,
}
