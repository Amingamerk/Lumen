use std::sync::Arc;

use tauri::{AppHandle, Manager, Runtime, State};
use uuid::Uuid;

use super::super::blocking;
use super::super::library::{LibraryHandle, find_track};
use super::super::playback::{play_stream, resolve_in_background};
use super::super::{EventSink, IpcError, SharedState, lock};
use super::AppPlayer;
use super::handle::{PlayerHandle, command};
use crate::audio::{Placement, PlayerError, PlayerState, QueueSlice};
use crate::catalog::{SourceKind, Track};
use crate::library::Library;

/// Runs a command of `player` on a blocking thread, so that its lock, mpv and
/// SQLite are never waited for on the window's thread. Such commands take turns
/// in the order they came.
async fn off_thread<S: EventSink + Send + 'static, T: Send + 'static>(
    player: &PlayerHandle,
    sink: S,
    act: impl FnOnce(&PlayerHandle, &S) -> Result<T, IpcError> + Send + 'static,
) -> Result<T, IpcError> {
    let _turn = player.turn.lock().await;
    let player = player.clone();
    blocking(move || act(&player, &sink)).await
}

#[tauri::command]
pub async fn get_player_state(player: State<'_, PlayerHandle>) -> Result<PlayerState, IpcError> {
    let player = player.inner().clone();
    blocking(move || Ok(player.state())).await
}

/// Plays a result of the Search, from `source` if the user picked one. Without
/// a pick it plays what queueing the result would ([`play_as_kept`]). Nothing
/// plays if a later play command was made while the library was written.
#[tauri::command]
pub async fn play_search_result<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, SharedState>,
    player: State<'_, PlayerHandle>,
    library: State<'_, LibraryHandle>,
    track_id: Uuid,
    source: Option<SourceKind>,
) -> Result<(), IpcError> {
    // Claimed before anything is awaited, so presses keep their order.
    let press = player.claim_press();
    // The app's lock is released before the player's is taken.
    if source.is_none() {
        let known = lock(&state).result_track(track_id);
        if let (Some(track), Ok(shared)) = (known, library.library()) {
            let (player, shared, app) = (player.inner().clone(), Arc::clone(shared), app.clone());
            let work = move || play_as_kept(&player, &shared, &app, &track, press);
            if blocking(work).await? {
                return Ok(());
            }
        }
    }
    // The wait is over: a later press has the say, whatever the Search shows now.
    if !player.is_latest_press(press) {
        return Ok(());
    }
    let on_spotify = {
        let state = lock(&state);
        match source {
            Some(SourceKind::Spotify) => state.spotify_pick(track_id),
            Some(_) => None,
            None => state.web_pick(track_id),
        }
    };
    if let Some(track) = on_spotify {
        let (player, library) = (player.inner().clone(), library.inner().clone());
        let work = move || play_on_spotify(&player, library.library()?, &app, &track, press);
        return blocking(work).await;
    }
    let (picked, row, track) = {
        let state = lock(&state);
        let (picked, row) = state.search_pick(track_id, source)?;
        (picked, row, state.result_track(track_id))
    };
    play_stream(&app, &player, press, picked, row)?;
    // Kept as the results show it, picture included, so a restart can bring it
    // back and autoplay can follow it: a press that picked a source has not
    // kept it yet, and keeping it twice changes nothing. Off the way of the
    // playback, which a failure here leaves alone.
    let (player, library) = (player.inner().clone(), library.inner().clone());
    tauri::async_runtime::spawn_blocking(move || {
        if let (Some(track), Ok(library)) = (track, library.library()) {
            player.follow_alone(&app, library, &track, press);
        }
    });
    Ok(())
}

/// Plays the Track `row` is kept as, as a queued song plays, if that streams
/// from elsewhere than the row: it may have a Match or a Source choice, or the
/// library may hold the row's refs in two Tracks. One that streams nothing is
/// followed only if the user chose Spotify for it. `false` leaves the press to
/// the row's own source.
fn play_as_kept(
    player: &PlayerHandle,
    library: &Library,
    sink: &impl EventSink,
    row: &Track,
    press: u64,
) -> Result<bool, IpcError> {
    let own = row.playable_source();
    // A row only Spotify has is kept by the web player's own path, which keeps
    // nothing while web playback is off.
    if own.is_none() {
        let kept = library.kept_track(row).ok().flatten();
        if kept.is_none_or(|track| track.playable_source().is_none()) {
            return Ok(false);
        }
    }
    // A library that fails costs this and not the playback.
    let Ok(kept) = library.keep(row) else {
        return Ok(false);
    };
    let Ok(Some(track)) = library.track(kept) else {
        return Ok(false);
    };
    let usual = track.playable_source();
    // A song still waiting for its Match, or without one, is not a choice
    // against the stream the row has.
    let streamless = |kept| !library.kept_on_spotify(kept).unwrap_or(false);
    if usual == own || (usual.is_none() && streamless(kept)) {
        return Ok(false);
    }
    if usual.is_none() && player.web_off() {
        return Err(PlayerError::WebPlaybackOff.into());
    }
    player.if_latest(sink, press, |p| p.play_list_from(vec![kept], 0, None))?;
    Ok(true)
}

/// Keeps a search hit for the web player, and plays it there as a Queue of its
/// own. With web playback off nothing changes.
fn play_on_spotify(
    player: &PlayerHandle,
    library: &Library,
    sink: &impl EventSink,
    track: &Track,
    press: u64,
) -> Result<(), IpcError> {
    if player.web_off() {
        return Err(PlayerError::WebPlaybackOff.into());
    }
    let mut kept = library.keep(track)?;
    // Another Track may have held the Spotify song already: it is the one to
    // play, as no ref is taken from it.
    let spotify = track.sources.iter().find(|s| s.kind == SourceKind::Spotify);
    if let Some(spotify) = spotify {
        let owners = library.owners(std::slice::from_ref(spotify))?;
        kept = owners.get(spotify).map_or(kept, |owner| owner.track);
    }
    let spotify = Some(SourceKind::Spotify);
    player.if_latest(sink, press, |p| p.play_list_from(vec![kept], 0, spotify))
}

/// Plays a song from the page of the hit `id`, with the page's songs as the
/// Queue, or those of one `album` on it. `position` is the row that was pressed
/// and `track_id` the song it showed.
#[tauri::command]
pub async fn play_hit_page<R: Runtime>(
    app: AppHandle<R>,
    id: Uuid,
    position: usize,
    track_id: Uuid,
    source: Option<SourceKind>,
    album: Option<String>,
) -> Result<(), IpcError> {
    // The app's lock is released before the player's is taken.
    let tracks = lock(&app.state::<SharedState>()).page_tracks(id, album.as_deref())?;
    // A press on a song the page does not list overtakes nothing.
    start_of_tracks(&tracks, position, track_id)?;
    let player = app.state::<PlayerHandle>().inner().clone();
    // Claimed before anything is awaited, so presses keep their order.
    let press = player.claim_press();
    let library = app.state::<LibraryHandle>().inner().clone();
    let pick = PagePick {
        position,
        track_id,
        source,
    };
    blocking(move || play_page_tracks(&player, library.library()?, &app, &tracks, pick, press))
        .await
}

/// The song of a page that was pressed, and the source it was asked from.
struct PagePick {
    position: usize,
    track_id: Uuid,
    source: Option<SourceKind>,
}

/// The row of `tracks` that plays first: `position` if the song is there, as a
/// page may list one twice, and the song's first row otherwise.
fn start_of_tracks(tracks: &[Track], position: usize, track_id: Uuid) -> Result<usize, IpcError> {
    if tracks.get(position).is_some_and(|t| t.id == track_id) {
        return Ok(position);
    }
    let found = tracks.iter().position(|t| t.id == track_id);
    found.ok_or(IpcError::Player(PlayerError::UnknownTrack { id: track_id }))
}

/// Keeps the songs of a page and plays them as the Queue from the one picked,
/// unless a later play command was made.
fn play_page_tracks(
    player: &PlayerHandle,
    library: &Library,
    sink: &impl EventSink,
    tracks: &[Track],
    pick: PagePick,
    press: u64,
) -> Result<(), IpcError> {
    // Found by the page's own ids: a song the library holds already is kept
    // under another. The kept ids are in the same order.
    let start = start_of_tracks(tracks, pick.position, pick.track_id)?;
    if !player.is_latest_press(press) {
        return Ok(());
    }
    let ids = library.keep_all(tracks)?;
    player.if_latest(sink, press, |p| p.play_list_from(ids, start, pick.source))
}

#[tauri::command]
pub async fn toggle_play<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
) -> Result<(), IpcError> {
    off_thread(&player, app, |player, app| {
        if let Some((source, pending)) = player.toggle(app)? {
            resolve_in_background(app, pending, source);
        }
        Ok(())
    })
    .await
}

/// Goes on with the current song from another of its sources.
#[tauri::command]
pub async fn switch_source<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    source: SourceKind,
) -> Result<(), IpcError> {
    off_thread(&player, app, move |player, app| {
        command(player, app, |p| p.switch_source(source))
    })
    .await
}

#[tauri::command]
pub async fn next_track<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
) -> Result<(), IpcError> {
    off_thread(&player, app, |player, app| player.next(app)).await
}

#[tauri::command]
pub async fn previous_track<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
) -> Result<(), IpcError> {
    off_thread(&player, app, |player, app| player.previous(app)).await
}

#[tauri::command]
pub async fn seek<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    position_ms: i64,
) -> Result<(), IpcError> {
    off_thread(&player, app, move |player, app| {
        player.seek(app, position_ms)
    })
    .await
}

#[tauri::command]
pub async fn seek_by<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    delta_ms: i64,
) -> Result<(), IpcError> {
    off_thread(&player, app, move |player, app| {
        command(player, app, |p| Ok(p.seek_by(delta_ms)))
    })
    .await
}

#[tauri::command]
pub async fn set_volume<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    library: State<'_, LibraryHandle>,
    volume: i64,
) -> Result<(), IpcError> {
    let (player, library) = (player.inner().clone(), library.inner().clone());
    blocking(move || {
        let library = library.library().ok().map(Arc::as_ref);
        player.change_volume_kept(&app, library, |p| p.set_volume(volume))
    })
    .await
}

#[tauri::command]
pub async fn change_volume<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    library: State<'_, LibraryHandle>,
    delta: i64,
) -> Result<(), IpcError> {
    let (player, library) = (player.inner().clone(), library.inner().clone());
    blocking(move || {
        let library = library.library().ok().map(Arc::as_ref);
        player.change_volume_kept(&app, library, |p| p.change_volume(delta))
    })
    .await
}

#[tauri::command]
pub async fn toggle_shuffle<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    library: State<'_, LibraryHandle>,
) -> Result<(), IpcError> {
    let (player, library) = (player.inner().clone(), library.inner().clone());
    blocking(move || {
        let library = library.library().ok().map(Arc::as_ref);
        player.change_modes(&app, library, AppPlayer::toggle_shuffle)
    })
    .await
}

/// Moves the repeat mode on: off, all, one.
#[tauri::command]
pub async fn cycle_repeat<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    library: State<'_, LibraryHandle>,
) -> Result<(), IpcError> {
    let (player, library) = (player.inner().clone(), library.inner().clone());
    blocking(move || {
        let library = library.library().ok().map(Arc::as_ref);
        player.change_modes(&app, library, AppPlayer::cycle_repeat)
    })
    .await
}

/// The visible window of the upcoming entries. Their rows come from the library,
/// so this waits on a blocking thread.
#[tauri::command]
pub async fn get_queue(
    player: State<'_, PlayerHandle>,
    offset: usize,
    limit: usize,
) -> Result<QueueSlice, IpcError> {
    let player = player.inner().clone();
    blocking(move || Ok(player.queue_slice(offset, limit))).await
}

/// The visible window of the entries played before the current one, the latest
/// first.
#[tauri::command]
pub async fn get_queue_history(
    player: State<'_, PlayerHandle>,
    offset: usize,
    limit: usize,
) -> Result<QueueSlice, IpcError> {
    let player = player.inner().clone();
    blocking(move || Ok(player.history_slice(offset, limit))).await
}

#[tauri::command]
pub async fn move_queue_entry<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    key: u32,
    before: Option<u32>,
) -> Result<(), IpcError> {
    off_thread(&player, app, move |player, app| {
        command(player, app, |p| p.move_queue_entry(key, before))
    })
    .await
}

/// Keeps the song to be queued in the library, and what plays now. The second
/// is its id in the player and the one the library keeps it as. The player is
/// read on a blocking thread, so its lock is never waited for on the caller's.
async fn keep_for_queue(
    player: &PlayerHandle,
    library: LibraryHandle,
    known: Option<Track>,
    track_id: Uuid,
) -> Result<(Uuid, Option<(Uuid, Uuid)>), IpcError> {
    let player = player.clone();
    blocking(move || {
        let current = player.current_track();
        let known = known.or_else(|| current.clone().filter(|track| track.id == track_id));
        let track = find_track(&library, known, track_id)?;
        let library = library.library()?;
        // A stand-alone song that plays now becomes the first entry, under the
        // id the library keeps it as.
        let kept = match current {
            Some(current) => Some((current.id, library.keep(&current)?)),
            None => None,
        };
        Ok((library.keep(&track)?, kept))
    })
    .await
}

/// Adds a song to the Queue: one of the results on show, what plays now or one
/// the library holds. The song is kept in the library first,
/// so the Queue finds it by id, and nothing is asked of any service.
#[tauri::command]
pub async fn queue_track<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, SharedState>,
    player: State<'_, PlayerHandle>,
    library: State<'_, LibraryHandle>,
    track_id: Uuid,
    placement: Placement,
) -> Result<(), IpcError> {
    // The app's lock is released before the player's is taken.
    let known = lock(&state).acted_on(track_id);
    let (id, kept) = keep_for_queue(&player, library.inner().clone(), known, track_id).await?;
    off_thread(&player, app, move |player, app| {
        player.enqueue(app, id, placement, kept)
    })
    .await
}

/// Plays an entry of the queue panel now: an upcoming one, with those before
/// it passed over, or a played one again.
#[tauri::command]
pub async fn jump_to_queue_entry<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    key: u32,
) -> Result<(), IpcError> {
    off_thread(&player, app, move |player, app| {
        command(player, app, |p| p.jump_to_entry(key))
    })
    .await
}

#[tauri::command]
pub async fn remove_queue_entry<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    key: u32,
) -> Result<(), IpcError> {
    off_thread(&player, app, move |player, app| {
        command(player, app, |p| p.remove_queue_entry(key).map(Some))
    })
    .await
}

/// Drops the upcoming entries. The current song keeps playing. Gives the
/// number to undo it by, if something was dropped.
#[tauri::command]
pub async fn clear_queue<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
) -> Result<Option<u64>, IpcError> {
    off_thread(&player, app, |player, app| player.clear_queue(app)).await
}

/// Puts back what the latest Clear queue dropped. `false` when the Queue has
/// moved on since, and nothing was changed.
#[tauri::command]
pub async fn undo_clear_queue<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    number: u64,
) -> Result<bool, IpcError> {
    off_thread(&player, app, move |player, app| {
        player.undo_clear_queue(app, number)
    })
    .await
}

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
