//! The Discover page: one command in, its sections out. The rules live in
//! `recs`. Nothing here asks a service for anything.

use std::sync::Arc;

use serde::Serialize;
use tauri::State;

use super::IpcError;
use super::account::AccountHandle;
use super::blocking;
use super::home::BecauseRow;
use super::library::LibraryHandle;
use super::soundcloud::SoundCloudHandle;
use crate::catalog::{SourceKind, TrackRow};
use crate::library::PlaylistSummary;
use crate::recs::{self, Logins};

/// The sections as Discover draws them. Mirrored in `src/lib/ipc/catalog.ts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoverView {
    /// The source these sections are filtered by, or `None` for all of them.
    pub source: Option<SourceKind>,
    pub recent_seeds: Vec<TrackRow>,
    pub because: Vec<BecauseRow>,
    pub for_you: Vec<TrackRow>,
    pub playlists: Vec<PlaylistSummary>,
    pub rediscover: Vec<TrackRow>,
}

/// The sections built from the library, with the radio answers kept for
/// `logins`.
fn discover_view(
    handle: &LibraryHandle,
    logins: &Logins,
    source: Option<SourceKind>,
) -> Result<DiscoverView, IpcError> {
    let library = handle.library()?;
    let found = recs::discover_rows(library, logins, source)?;
    let mut because = Vec::new();
    for row in found.because {
        because.push(BecauseRow {
            seed: row.seed,
            tracks: library.track_rows(&row.songs)?,
        });
    }
    let every = library.playlists()?;
    let playlists = found
        .playlists
        .iter()
        .filter_map(|id| every.iter().find(|list| list.id == *id).cloned())
        .collect();
    Ok(DiscoverView {
        source,
        recent_seeds: library.track_rows(&found.recent_seeds)?,
        because,
        for_you: library.track_rows(&found.for_you)?,
        playlists,
        rediscover: library.track_rows(&found.rediscover)?,
    })
}

/// Asked once for each visit of Discover and for each source chip.
#[tauri::command]
pub async fn get_discover(
    library: State<'_, LibraryHandle>,
    account: State<'_, AccountHandle>,
    soundcloud: State<'_, SoundCloudHandle>,
    source: Option<SourceKind>,
) -> Result<DiscoverView, IpcError> {
    let handle = library.inner().clone();
    let youtube = Arc::clone(account.youtube());
    let soundcloud = Arc::clone(soundcloud.service());
    // The logins are read from Credential Manager, so off the window's thread
    // too.
    blocking(move || {
        let (youtube, soundcloud) = (youtube.radio_login(), soundcloud.shown_login());
        let logins = Logins {
            youtube: youtube.as_deref(),
            soundcloud: soundcloud.as_deref(),
        };
        discover_view(&handle, &logins, source)
    })
    .await
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::library::testing::{memory, song};

    #[test]
    fn the_sections_reach_the_ui_in_camel_case() {
        let library = Arc::new(memory().0);
        let handle = LibraryHandle::available(Arc::clone(&library), None);
        library.begin_play(1, &song(1), library.now_ms()).unwrap();
        let list = library.create_playlist("Mix").unwrap();
        library.add_to_playlist(&list.id, &song(2)).unwrap();

        let view = discover_view(&handle, &Logins::default(), Some(SourceKind::YouTube)).unwrap();

        let sent = serde_json::to_value(&view).unwrap();
        assert_eq!(sent["source"], json!("youtube"));
        assert_eq!(sent["recentSeeds"][0]["title"], json!("Song 1"));
        assert_eq!(sent["playlists"][0]["name"], json!("Mix"));
        assert_eq!(sent["forYou"], json!([]));
        assert_eq!(sent["because"], json!([]));
    }

    #[test]
    fn a_library_that_cannot_be_used_says_so() {
        let handle = LibraryHandle::unavailable("damaged".to_owned());

        let error = discover_view(&handle, &Logins::default(), None).unwrap_err();

        assert!(matches!(error, IpcError::LibraryUnavailable(_)));
    }
}
