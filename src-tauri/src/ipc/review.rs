//! The review list: its rows, and what the user does about a doubtful or
//! missing match. A replacement is only taken from what Lumen itself searched,
//! and the Spotify version of a song can be kept or played instead.

use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Runtime, State};
use uuid::Uuid;

use super::account::AccountHandle;
use super::blocking;
use super::library::LibraryHandle;
use super::player::PlayerHandle;
use super::{IpcError, lock, matching, playback};
use crate::catalog::{Candidate, ReviewSlice, SearchKind, SourceKind, SourceRef, Track, TrackRow};
use crate::library::{Library, LibraryError};
use crate::matching::{WEIGHTS, review_limits};
use crate::sources::youtube::Parsed;

/// The songs of the last replacement search, which a replacement is taken from.
#[derive(Default)]
pub struct ReviewHandle(Mutex<Vec<Track>>);

fn video_of(track: &Track) -> Option<&str> {
    let youtube = track.sources.iter().find(|s| s.kind == SourceKind::YouTube);
    youtube.map(|source| source.id.as_str())
}

/// The songs a replacement search found, as the webview shows them.
fn candidates(found: &[Track]) -> Vec<Candidate> {
    let candidate = |track: &Track| {
        Some(Candidate {
            source: SourceKind::YouTube,
            video: video_of(track)?.to_owned(),
            title: track.title.clone(),
            artists: track.artists.clone(),
            duration_ms: track.duration_ms,
        })
    };
    found.iter().filter_map(candidate).collect()
}

/// Makes the video, one of those the last search found, what plays the song.
fn replace(library: &Library, found: &[Track], track: Uuid, video: &str) -> Result<(), IpcError> {
    let item = found.iter().find(|item| video_of(item) == Some(video));
    let item = item.ok_or(IpcError::NotOffered)?;
    Ok(library.correct_match(track, item)?)
}

/// The candidate a review row shows, and the row to play it under.
fn shown(library: &Library, track: Uuid, video: &str) -> Result<(SourceRef, TrackRow), IpcError> {
    let source = library
        .match_ref(track, video)?
        .ok_or(IpcError::NotOffered)?;
    let found = library.track(track)?.ok_or(IpcError::NotOffered)?;
    Ok((source, TrackRow::from(&found)))
}

/// Says that what plays some songs has changed.
fn changed<R: Runtime>(app: &AppHandle<R>, player: &PlayerHandle) -> Result<(), IpcError> {
    player.matches_changed(app)?;
    matching::corrected(app);
    Ok(())
}

/// The visible window of the review list.
#[tauri::command]
pub async fn get_review_slice(
    library: State<'_, LibraryHandle>,
    offset: usize,
    limit: usize,
) -> Result<ReviewSlice, IpcError> {
    let handle = library.inner().clone();
    blocking(move || {
        let limits = review_limits(&WEIGHTS);
        Ok(handle.library()?.review_slice(limits, offset, limit)?)
    })
    .await
}

/// Plays the candidate a review row shows. Like a live search result, it plays
/// by itself and empties the Queue.
#[tauri::command]
pub async fn play_match<R: Runtime>(
    app: AppHandle<R>,
    library: State<'_, LibraryHandle>,
    player: State<'_, PlayerHandle>,
    track_id: Uuid,
    video: String,
) -> Result<(), IpcError> {
    // Claimed before anything is awaited, so presses keep their order.
    let press = player.claim_press();
    let handle = library.inner().clone();
    let (source, row) = blocking(move || shown(handle.library()?, track_id, &video)).await?;
    playback::play_stream(&app, &player, press, source, row)
}

/// Plays the Spotify version of a review row's song in Spotify's web player,
/// by itself like a candidate.
#[tauri::command]
pub async fn play_spotify_match<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    track_id: Uuid,
) -> Result<(), IpcError> {
    let press = player.claim_press();
    let player = player.inner().clone();
    // The player reads the song from the library.
    blocking(move || player.if_latest(&app, press, |p| p.play_spotify(track_id))).await
}

/// Takes the song's match away and leaves it to Spotify for good.
#[tauri::command]
pub async fn keep_spotify_match<R: Runtime>(
    app: AppHandle<R>,
    library: State<'_, LibraryHandle>,
    player: State<'_, PlayerHandle>,
    track_id: Uuid,
) -> Result<(), IpcError> {
    let handle = library.inner().clone();
    blocking(move || Ok(handle.library()?.keep_spotify(track_id)?)).await?;
    changed(&app, &player)
}

#[tauri::command]
pub async fn accept_match<R: Runtime>(
    app: AppHandle<R>,
    library: State<'_, LibraryHandle>,
    player: State<'_, PlayerHandle>,
    track_id: Uuid,
    video: String,
) -> Result<(), IpcError> {
    let handle = library.inner().clone();
    blocking(move || {
        let library = handle.library()?;
        let shown = library
            .match_ref(track_id, &video)?
            .ok_or(LibraryError::NotImported)?;
        Ok(library.accept_match(track_id, &shown)?)
    })
    .await?;
    changed(&app, &player)
}

/// Searches YouTube Music songs for a replacement: one request through the
/// gate, none if the answer is cached.
#[tauri::command]
pub async fn search_replacements(
    account: State<'_, AccountHandle>,
    review: State<'_, ReviewHandle>,
    query: String,
) -> Result<Vec<Candidate>, IpcError> {
    let youtube = Arc::clone(account.youtube());
    let parsed = youtube
        .search_results(&query, SearchKind::Songs, || true)
        .await?;
    let found = match parsed {
        Parsed::Found(found) => found.songs,
        Parsed::NoResults => Vec::new(),
    };
    let offered = candidates(&found);
    *lock(&review.0) = found;
    Ok(offered)
}

#[tauri::command]
pub async fn replace_match<R: Runtime>(
    app: AppHandle<R>,
    library: State<'_, LibraryHandle>,
    player: State<'_, PlayerHandle>,
    review: State<'_, ReviewHandle>,
    track_id: Uuid,
    video: String,
) -> Result<(), IpcError> {
    let handle = library.inner().clone();
    let found = lock(&review.0).clone();
    blocking(move || replace(handle.library()?, &found, track_id, &video)).await?;
    changed(&app, &player)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{SourceKind, SourceRef};
    use crate::library::testing::{memory, song};

    fn imported() -> Track {
        Track {
            sources: vec![SourceRef {
                kind: SourceKind::Spotify,
                id: "spotify000000000000001".to_owned(),
            }],
            ..song(1)
        }
    }

    #[test]
    fn a_search_offers_each_youtube_song_with_its_length() {
        let offered = candidates(&[song(2), imported()]);

        assert_eq!(
            offered,
            [Candidate {
                source: SourceKind::YouTube,
                video: "video000002".to_owned(),
                title: "Song 2".to_owned(),
                artists: vec!["Mira Sol".to_owned()],
                duration_ms: 200_000,
            }]
        );
    }

    #[test]
    fn the_candidate_shown_is_what_plays_also_beside_an_own_video() {
        let (library, _) = memory();
        let both = Track {
            sources: vec![imported().sources.remove(0), song(1).sources.remove(0)],
            ..imported()
        };
        let id = library.keep(&both).unwrap();
        let import = library.begin_spotify_import().unwrap();
        library.store_spotify_page(&[(0, both)], import).unwrap();
        library.correct_match(id, &song(2)).unwrap();

        let (source, row) = shown(&library, id, "video000002").unwrap();

        assert_eq!((source, row.id), (SourceRef::youtube("video000002"), id));
        assert!(shown(&library, id, "video000001").is_err());
    }

    #[test]
    fn only_a_song_the_search_found_can_replace_a_match() {
        let (library, _) = memory();
        let id = library.keep(&imported()).unwrap();
        let import = library.begin_spotify_import().unwrap();
        library
            .store_spotify_page(&[(0, imported())], import)
            .unwrap();
        let found = [song(2)];

        let refused = replace(&library, &found, id, "somethingElse");
        assert!(refused.is_err());
        replace(&library, &found, id, "video000002").unwrap();

        let sources = library.track(id).unwrap().unwrap().sources;
        assert_eq!(sources.last().unwrap().id, "video000002");
    }
}
