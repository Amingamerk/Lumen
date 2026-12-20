//! Home's recommendation rows: one command in, the rows out. The rules live in
//! `recs`. Nothing here asks a service for anything.

use std::sync::Arc;

use serde::Serialize;
use tauri::State;

use super::IpcError;
use super::account::AccountHandle;
use super::blocking;
use super::library::LibraryHandle;
use super::soundcloud::SoundCloudHandle;
use crate::catalog::TrackRow;
use crate::recs::{self, Logins};

/// The three rows as Home draws them. Mirrored in `src/lib/ipc.ts`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct HomeRecs {
    pub because: Option<BecauseRow>,
    pub more: Vec<TrackRow>,
    pub rediscover: Vec<TrackRow>,
}

/// "Because you played X".
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BecauseRow {
    /// The title of X.
    pub seed: String,
    pub tracks: Vec<TrackRow>,
}

/// The rows built from the library, with the radio answers kept for `logins`.
fn home_rows(handle: &LibraryHandle, logins: &Logins) -> Result<HomeRecs, IpcError> {
    let library = handle.library()?;
    let copy = handle.copy().current(library)?;
    let rows = recs::home_rows(library, &copy, logins)?;
    let because = match rows.because {
        Some(because) => Some(BecauseRow {
            seed: because.seed,
            tracks: library.track_rows(&because.songs)?,
        }),
        None => None,
    };
    Ok(HomeRecs {
        because,
        more: library.track_rows(&rows.more)?,
        rediscover: library.track_rows(&rows.rediscover)?,
    })
}

/// Asked once for each visit of Home.
#[tauri::command]
pub async fn get_home_recs(
    library: State<'_, LibraryHandle>,
    account: State<'_, AccountHandle>,
    soundcloud: State<'_, SoundCloudHandle>,
) -> Result<HomeRecs, IpcError> {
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
        home_rows(&handle, &logins)
    })
    .await
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::catalog::SourceKind;
    use crate::library::testing::{memory, song};
    use crate::library::{EndReason, Library};

    fn handle() -> (LibraryHandle, Arc<Library>) {
        let library = Arc::new(memory().0);
        (
            LibraryHandle::available(Arc::clone(&library), None),
            library,
        )
    }

    #[test]
    fn the_rows_reach_the_ui_as_song_rows() {
        let (handle, library) = handle();
        library.begin_play(1, &song(1), library.now_ms()).unwrap();
        library
            .end_play(1, std::time::Duration::from_secs(200), EndReason::Finished)
            .unwrap();
        library.like(&song(2)).unwrap();
        let video = &song(1).sources[0].id;
        library
            .keep_radio(SourceKind::YouTube, "login-a", video, &[song(3)])
            .unwrap();

        let logins = Logins {
            youtube: Some("login-a"),
            soundcloud: None,
        };
        let rows = home_rows(&handle, &logins).unwrap();

        let sent = serde_json::to_value(&rows).unwrap();
        assert_eq!(sent["because"]["seed"], json!("Song 1"));
        assert_eq!(sent["because"]["tracks"][0]["title"], json!("Song 3"));
        assert_eq!(sent["rediscover"][0]["title"], json!("Song 2"));
        // The one other song by a liked artist, though it played just now.
        assert_eq!(sent["more"][0]["title"], json!("Song 1"));
    }

    #[test]
    fn a_library_that_cannot_be_used_says_so() {
        let handle = LibraryHandle::unavailable("damaged".to_owned());

        let error = home_rows(&handle, &Logins::default()).unwrap_err();

        assert!(matches!(error, IpcError::LibraryUnavailable(_)));
    }
}
