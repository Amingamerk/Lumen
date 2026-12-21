//! Lyrics IPC command: resolves track metadata, checks SQLite cache on a
//! blocking thread, fetches from LRCLIB over HTTPS on miss, caches the result,
//! and returns parsed synced/plain lyrics to the webview.

use std::sync::Arc;

use tauri::{AppHandle, Manager, Runtime, State};
use uuid::Uuid;

use super::library::LibraryHandle;
use super::player::PlayerHandle;
use super::{IpcError, SharedState, blocking, lock};
use crate::catalog::Track;
use crate::library::CachedLyricsStatus;
use crate::lyrics::{
    LrclibClient, LyricsProvider, LyricsQuery, TrackLyrics, build_track_lyrics, to_cached,
};

/// Shared LRCLIB HTTP client owned by Tauri state.
#[derive(Clone)]
pub struct LyricsHandle {
    client: Option<Arc<LrclibClient>>,
}

/// Initializes the shared LRCLIB HTTP client at app startup.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    let client = match LrclibClient::new() {
        Ok(client) => Some(Arc::new(client)),
        Err(error) => {
            tracing::warn!("lyrics client could not start: {error}");
            None
        }
    };
    app.manage(LyricsHandle { client });
}

/// Returns synced or plain lyrics for `track_id`, using the SQLite cache first
/// and fetching anonymously from LRCLIB on miss.
#[tauri::command]
pub async fn get_lyrics(
    state: State<'_, SharedState>,
    player: State<'_, PlayerHandle>,
    library: State<'_, LibraryHandle>,
    lyrics: State<'_, LyricsHandle>,
    track_id: Uuid,
) -> Result<TrackLyrics, IpcError> {
    let known = player
        .current_track()
        .filter(|track| track.id == track_id)
        .or_else(|| lock(&state).acted_on(track_id));

    let lib_handle = library.inner().clone();
    let (track, cached): (Option<Track>, Option<_>) = blocking(move || {
        let lib = lib_handle.library().ok();
        let cached = lib.and_then(|l| l.cached_lyrics(track_id).ok().flatten());
        let track = match known {
            Some(t) => Some(t),
            None => lib.and_then(|l| l.track(track_id).ok().flatten()),
        };
        Ok((track, cached))
    })
    .await?;

    if let Some(cached) = cached {
        return Ok(build_track_lyrics(
            track_id,
            cached.status,
            cached.synced_lrc.as_deref(),
            cached.plain_lyrics.as_deref(),
        ));
    }

    let Some(track) = track else {
        return Ok(build_track_lyrics(
            track_id,
            CachedLyricsStatus::NotFound,
            None,
            None,
        ));
    };

    let Some(query) = LyricsQuery::from_track(&track) else {
        return Ok(build_track_lyrics(
            track_id,
            CachedLyricsStatus::NotFound,
            None,
            None,
        ));
    };

    let Some(client) = lyrics.client.as_ref().map(Arc::clone) else {
        return Err(IpcError::Lyrics(crate::lyrics::LyricsError::Network));
    };
    let lookup = client.lookup(&query).await?;

    let lib_handle = library.inner().clone();
    let result = blocking(move || {
        let now_ms = lib_handle.library().ok().map_or(0, |lib| lib.now_ms());
        let entry = to_cached(lookup, now_ms);
        if let Ok(lib) = lib_handle.library()
            && let Err(error) = lib.store_lyrics(track_id, &entry)
        {
            tracing::warn!("could not cache lyrics for {track_id}: {error}");
        }
        Ok(build_track_lyrics(
            track_id,
            entry.status,
            entry.synced_lrc.as_deref(),
            entry.plain_lyrics.as_deref(),
        ))
    })
    .await?;

    Ok(result)
}
