use std::sync::Arc;

use tauri::{AppHandle, Manager, Runtime, State};
use uuid::Uuid;

use super::super::library::{LibraryHandle, blocking, find_track};
use super::super::playback::{play_stream, resolve_in_background};
use super::super::{EventSink, IpcError, SharedState, lock};
use super::AppPlayer;
use super::handle::{PlayerHandle, command};
use crate::audio::{Placement, PlayerError, PlayerState, QueueSlice};
use crate::catalog::{SourceKind, Track};
use crate::library::Library;

#[tauri::command]
pub fn get_player_state(player: State<'_, PlayerHandle>) -> PlayerState {
    player.state()
}

#[tauri::command]
pub fn play_collection<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    id: String,
    index: usize,
) -> Result<(), IpcError> {
    command(&player, &app, |p| p.play_collection(&id, index).map(Some))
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
        (picked, row, state.known_track(track_id))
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
pub fn toggle_play<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
) -> Result<(), IpcError> {
    if let Some((source, pending)) = player.toggle(&app)? {
        resolve_in_background(&app, pending, source);
    }
    Ok(())
}

/// Goes on with the current song from another of its sources.
#[tauri::command]
pub fn switch_source<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    source: SourceKind,
) -> Result<(), IpcError> {
    command(&player, &app, |p| p.switch_source(source))
}

#[tauri::command]
pub fn next_track<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
) -> Result<(), IpcError> {
    player.next(&app)
}

#[tauri::command]
pub fn previous_track<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
) -> Result<(), IpcError> {
    player.previous(&app)
}

#[tauri::command]
pub fn seek<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    position_ms: i64,
) -> Result<(), IpcError> {
    player.seek(&app, position_ms)
}

#[tauri::command]
pub fn seek_by<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    delta_ms: i64,
) -> Result<(), IpcError> {
    command(&player, &app, |p| Ok(p.seek_by(delta_ms)))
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
    let player = Arc::clone(&player.player);
    blocking(move || Ok(lock(&player).queue_slice(offset, limit))).await
}

/// The visible window of the entries played before the current one, the latest
/// first.
#[tauri::command]
pub async fn get_queue_history(
    player: State<'_, PlayerHandle>,
    offset: usize,
    limit: usize,
) -> Result<QueueSlice, IpcError> {
    let player = Arc::clone(&player.player);
    blocking(move || Ok(lock(&player).history_slice(offset, limit))).await
}

#[tauri::command]
pub fn move_queue_entry<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    key: u32,
    before: Option<u32>,
) -> Result<(), IpcError> {
    command(&player, &app, |p| p.move_queue_entry(key, before))
}

/// Adds a song to the Queue: one of the results on show, a catalog song, what
/// plays now or one the library holds. The song is kept in the library first,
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
    let (known, is_sample) = {
        let state = lock(&state);
        (
            state.acted_on(track_id),
            state.catalog().track(track_id).is_some(),
        )
    };
    let current = player.current_track();
    let known = known.or_else(|| current.clone().filter(|track| track.id == track_id));
    let handle = library.inner().clone();
    let (id, kept) = blocking(move || {
        if is_sample {
            return Ok((track_id, None));
        }
        let track = find_track(&handle, known, track_id)?;
        let library = handle.library()?;
        // A stand-alone song that plays now becomes the first entry, under the
        // id the library keeps it as.
        let kept = match current {
            Some(current) => Some((current.id, library.keep(&current)?)),
            None => None,
        };
        Ok((library.keep(&track)?, kept))
    })
    .await?;
    player.enqueue(&app, id, placement, kept)
}

/// Plays an entry of the queue panel now: an upcoming one, with those before
/// it passed over, or a played one again.
#[tauri::command]
pub fn jump_to_queue_entry<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    key: u32,
) -> Result<(), IpcError> {
    command(&player, &app, |p| p.jump_to_entry(key))
}

#[tauri::command]
pub fn remove_queue_entry<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    key: u32,
) -> Result<(), IpcError> {
    command(&player, &app, |p| p.remove_queue_entry(key).map(Some))
}

/// Drops the upcoming entries. The current song keeps playing.
#[tauri::command]
pub fn clear_queue<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
) -> Result<(), IpcError> {
    command(&player, &app, |p| Ok(p.clear_queue()))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::super::lock;
    use super::super::super::tests::RecordingSink;
    use super::super::handle::{LibraryTracks, command};
    use super::*;
    use crate::audio::{
        FakeEngine, FakeTracks, Media, NowPlaying, PlaybackStatus, PlayerPosition, PlayerState,
        QueueItem, QueueSlice, SimulatedEngine, Skipped, SystemClock,
    };
    use crate::catalog::{Catalog, SourceKind, SourceRef, SourceTag, TrackRow};
    use crate::library::testing::memory;
    use crate::queue::Repeat;

    /// A player that can play the catalog's samples.
    fn handle() -> PlayerHandle {
        let engine = SimulatedEngine::new(SystemClock::default());
        PlayerHandle::new(Arc::default(), Box::new(engine))
    }

    /// A player over an engine like libmpv: real audio only.
    fn real() -> (PlayerHandle, FakeEngine) {
        let engine = FakeEngine::default();
        let handle = PlayerHandle::new(Arc::default(), Box::new(engine.clone()));
        (handle, engine)
    }

    fn play(handle: &PlayerHandle, sink: &RecordingSink) -> Result<(), IpcError> {
        command(handle, sink, |p| {
            p.play_collection("night-shift", 0).map(Some)
        })
    }
    #[test]
    fn a_command_announces_the_new_state_once() {
        let handle = handle();
        let sink = RecordingSink::default();

        play(&handle, &sink).unwrap();

        assert_eq!(*sink.states.borrow(), [lock(&handle.player).state()]);
        assert_eq!(sink.states.borrow()[0].revision, 1);
    }
    #[test]
    fn a_no_op_stays_quiet() {
        let handle = handle();
        let sink = RecordingSink::default();

        command(&handle, &sink, |p| Ok(p.toggle_play())).unwrap();

        assert!(sink.states.borrow().is_empty());
    }
    #[test]
    fn a_failed_command_stays_quiet() {
        let handle = handle();
        let sink = RecordingSink::default();

        let error = command(&handle, &sink, |p| p.play_collection("nope", 0).map(Some))
            .expect_err("there is no such collection");

        assert_eq!(
            serde_json::to_value(&error).unwrap(),
            json!("no playlist or album has the id “nope”")
        );
        assert!(sink.states.borrow().is_empty());
    }
    #[test]
    fn a_sample_track_is_refused_in_words_and_changes_nothing() {
        let (handle, _) = real();
        let sink = RecordingSink::default();

        let error = play(&handle, &sink).expect_err("samples have no audio");

        assert_eq!(
            serde_json::to_value(&error).unwrap(),
            json!("sample track, cannot be played")
        );
        assert!(sink.states.borrow().is_empty());
    }
    #[test]
    fn a_spotify_hit_is_kept_and_plays_by_itself_in_the_web_player() {
        let library = Arc::new(memory().0);
        let engine = FakeEngine::default();
        let handle = PlayerHandle::with_tracks(
            Arc::new(Catalog::empty()),
            Box::new(engine.clone()),
            Box::new(LibraryTracks::new(
                Arc::clone(&library),
                Box::new(|| true),
                Box::new(|| true),
            )),
        );
        let sink = RecordingSink::default();
        let mut hit = FakeTracks::track(1);
        hit.sources = vec![SourceRef {
            kind: SourceKind::Spotify,
            id: "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
        }];

        play_on_spotify(&handle, &library, &sink, &hit, handle.claim_press()).unwrap();

        assert_eq!(library.track(hit.id).unwrap(), Some(hit.clone()));
        let state = handle.state();
        assert_eq!((state.history, state.upcoming), (0, 0));
        assert_eq!(state.current.unwrap().track.title, hit.title);
        let loaded: Vec<Media> = engine.fake().loads.iter().map(|l| l.0.clone()).collect();
        assert_eq!(
            loaded,
            [Media::Spotify {
                track_id: "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
                title: hit.title,
            }]
        );
        assert_eq!(sink.states.borrow().len(), 1);
    }
    #[test]
    fn a_spotify_song_another_track_holds_plays_as_that_track() {
        let library = Arc::new(memory().0);
        let engine = FakeEngine::default();
        let handle = PlayerHandle::with_tracks(
            Arc::new(Catalog::empty()),
            Box::new(engine.clone()),
            Box::new(LibraryTracks::new(
                Arc::clone(&library),
                Box::new(|| true),
                Box::new(|| true),
            )),
        );
        let sink = RecordingSink::default();
        let spotify = SourceRef {
            kind: SourceKind::Spotify,
            id: "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
        };
        let mut held = FakeTracks::track(2);
        held.sources = vec![spotify.clone()];
        library.keep(&held).unwrap();
        // A row of two services, of which the library knows each apart.
        let mut row = FakeTracks::track(1);
        library.keep(&row).unwrap();
        row.sources.push(spotify.clone());

        play_on_spotify(&handle, &library, &sink, &row, handle.claim_press()).unwrap();

        let loaded: Vec<Media> = engine.fake().loads.iter().map(|l| l.0.clone()).collect();
        assert_eq!(
            loaded,
            [Media::Spotify {
                track_id: spotify.id,
                title: held.title,
            }]
        );
    }
    /// A player over `library` whose web player is ready.
    fn web_player(library: &Arc<Library>) -> (PlayerHandle, FakeEngine) {
        let engine = FakeEngine::default();
        let handle = PlayerHandle::with_tracks(
            Arc::new(Catalog::empty()),
            Box::new(engine.clone()),
            Box::new(LibraryTracks::new(
                Arc::clone(library),
                Box::new(|| true),
                Box::new(|| true),
            )),
        );
        (handle, engine)
    }

    fn spotify_ref() -> SourceRef {
        SourceRef {
            kind: SourceKind::Spotify,
            id: "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
        }
    }

    /// What the web player was told to play, with the title it is to show.
    fn on_the_web(engine: &FakeEngine) -> Vec<(String, String)> {
        let loads = engine.fake().loads.clone();
        loads
            .into_iter()
            .filter_map(|load| match load.0 {
                Media::Spotify { track_id, title } => Some((track_id, title)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_result_the_library_chose_a_source_for_plays_as_it_does_queued() {
        let library = Arc::new(memory().0);
        let (handle, engine) = web_player(&library);
        let sink = RecordingSink::default();
        // Nothing the library knows better: the search's own hit is to play.
        let plain = FakeTracks::track(3);
        assert!(!play_as_kept(&handle, &library, &sink, &plain, handle.claim_press()).unwrap());
        assert!(handle.state().current.is_none());
        let mut held = FakeTracks::track(2);
        held.sources = vec![spotify_ref()];
        library.keep(&held).unwrap();
        library.keep_spotify(held.id).unwrap();
        // A row with a Spotify hit reads as Spotify names it.
        let mut row = FakeTracks::track(1);
        row.title = held.title.clone();
        row.sources.push(spotify_ref());

        assert!(play_as_kept(&handle, &library, &sink, &row, handle.claim_press()).unwrap());

        assert_eq!(on_the_web(&engine), [(spotify_ref().id, held.title)]);
    }

    #[test]
    fn a_row_whose_refs_two_tracks_hold_plays_what_the_one_it_is_kept_as_plays() {
        let library = Arc::new(memory().0);
        let (handle, _) = web_player(&library);
        let sink = RecordingSink::default();
        let video = FakeTracks::track(1);
        library.keep(&video).unwrap();
        let mut liked = FakeTracks::track(2);
        liked.sources = vec![SourceRef::soundcloud("22")];
        library.like(&liked).unwrap();
        // The row shows the liked Track's id and leads with the video.
        let mut row = liked.clone();
        row.sources = vec![video.sources[0].clone(), liked.sources[0].clone()];

        assert!(play_as_kept(&handle, &library, &sink, &row, handle.claim_press()).unwrap());

        let current = handle.state().current.unwrap();
        assert_eq!(current.track.id, liked.id);
        let kept = library.track(liked.id).unwrap().unwrap();
        assert_eq!(kept.sources, liked.sources);
    }

    #[test]
    fn the_web_player_is_told_spotifys_title_whatever_else_was_kept_since() {
        let library = Arc::new(memory().0);
        let (handle, engine) = web_player(&library);
        let sink = RecordingSink::default();
        let mut row = FakeTracks::track(1);
        row.title = "Code Zwart".to_owned();
        row.sources.push(spotify_ref());
        library.keep(&row).unwrap();
        // The same video, as YouTube Music names it.
        let mut video = FakeTracks::track(1);
        video.title = "Brainkick - Code Zwart (Official Audio)".to_owned();
        library.like(&video).unwrap();

        play_on_spotify(&handle, &library, &sink, &row, handle.claim_press()).unwrap();

        let told = [(spotify_ref().id, "Code Zwart".to_owned())];
        assert_eq!(on_the_web(&engine), told);
    }
    #[test]
    fn a_track_that_only_spotify_has_and_the_user_chose_nothing_for_leaves_the_row_to_play() {
        let library = Arc::new(memory().0);
        let (handle, engine) = web_player(&library);
        let sink = RecordingSink::default();
        // Imported, and still waiting for matching.
        let mut waiting = FakeTracks::track(2);
        waiting.sources = vec![spotify_ref()];
        library.keep(&waiting).unwrap();
        // A row whose YouTube Music hit has no length makes no Match.
        let mut row = FakeTracks::track(1);
        row.title = waiting.title.clone();
        row.duration_ms = 0;
        row.sources.push(spotify_ref());

        let press = handle.claim_press();
        assert!(!play_as_kept(&handle, &library, &sink, &row, press).unwrap());

        assert!(handle.state().current.is_none());
        assert!(engine.fake().loads.is_empty());
    }

    #[test]
    fn a_press_a_later_one_overtook_plays_nothing() {
        let library = Arc::new(memory().0);
        let (handle, engine) = web_player(&library);
        let sink = RecordingSink::default();
        let mut hit = FakeTracks::track(1);
        hit.sources = vec![spotify_ref()];
        let first = handle.claim_press();
        handle.claim_press();

        play_on_spotify(&handle, &library, &sink, &hit, first).unwrap();

        assert!(engine.fake().loads.is_empty());
        assert!(sink.states.borrow().is_empty());
    }

    #[test]
    fn with_web_playback_off_a_spotify_hit_is_refused_and_the_queue_stays() {
        let library = Arc::new(memory().0);
        let engine = FakeEngine::default();
        let handle = PlayerHandle::with_tracks(
            Arc::new(Catalog::empty()),
            Box::new(engine.clone()),
            Box::new(
                LibraryTracks::new(Arc::clone(&library), Box::new(|| false), Box::new(|| false))
                    .with_web_off(Box::new(|| true)),
            ),
        );
        let sink = RecordingSink::default();
        let mut hit = FakeTracks::track(1);
        hit.sources = vec![SourceRef {
            kind: SourceKind::Spotify,
            id: "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
        }];

        let refused =
            play_on_spotify(&handle, &library, &sink, &hit, handle.claim_press()).unwrap_err();

        assert_eq!(refused.to_string(), "Spotify playback is off in Settings");
        assert!(engine.fake().loads.is_empty());
        assert!(handle.state().current.is_none());
        assert!(sink.states.borrow().is_empty());
        assert_eq!(library.track(hit.id).unwrap(), None);
    }

    /// The songs `1..=count`, as the page of a hit lists them.
    fn page_songs(count: u128) -> Vec<Track> {
        (1..=count).map(FakeTracks::track).collect()
    }

    fn pick(tracks: &[Track], position: usize) -> PagePick {
        PagePick {
            position,
            track_id: tracks[position].id,
            source: None,
        }
    }

    #[test]
    fn the_start_of_a_page_is_the_row_that_was_pressed() {
        let mut tracks = page_songs(3);
        tracks.push(tracks[0].clone());
        let first = tracks[0].id;

        // A song listed twice plays from the row it was pressed on.
        assert_eq!(start_of_tracks(&tracks, 3, first).unwrap(), 3);
        // A row that has moved is found by its song.
        assert_eq!(start_of_tracks(&tracks, 2, tracks[1].id).unwrap(), 1);
        assert_eq!(start_of_tracks(&tracks, 99, tracks[2].id).unwrap(), 2);
        let id = Uuid::from_u128(999);
        assert!(matches!(
            start_of_tracks(&tracks, 0, id),
            Err(IpcError::Player(PlayerError::UnknownTrack { id: unknown })) if unknown == id
        ));
    }

    #[test]
    fn a_song_of_a_page_plays_with_the_rest_of_the_page_as_its_queue() {
        let library = Arc::new(memory().0);
        let (handle, _) = web_player(&library);
        let sink = RecordingSink::default();
        let tracks = page_songs(12);
        let press = handle.claim_press();

        play_page_tracks(&handle, &library, &sink, &tracks, pick(&tracks, 3), press).unwrap();

        let state = handle.state();
        assert_eq!(state.current.unwrap().track.title, tracks[3].title);
        assert_eq!((state.history, state.upcoming), (3, 8));
        let upcoming: Vec<Uuid> = lock(&handle.player)
            .queue_slice(0, 20)
            .items
            .into_iter()
            .map(|item| item.track.id)
            .collect();
        let after: Vec<Uuid> = tracks[4..].iter().map(|track| track.id).collect();
        assert_eq!(upcoming, after);
        assert_eq!(sink.states.borrow().len(), 1);
        handle.open_song();
        assert_eq!(handle.state().status, PlaybackStatus::Playing);
        assert_eq!(lock(&handle.player).due_refill(), None);
    }

    #[test]
    fn a_song_of_a_page_the_library_holds_under_another_id_plays_as_that_track() {
        let library = Arc::new(memory().0);
        let (handle, _) = web_player(&library);
        let sink = RecordingSink::default();
        let tracks = page_songs(8);
        let mut held = tracks[2].clone();
        held.id = Uuid::from_u128(777);
        library.keep(&held).unwrap();
        let press = handle.claim_press();

        play_page_tracks(&handle, &library, &sink, &tracks, pick(&tracks, 2), press).unwrap();

        let state = handle.state();
        assert_eq!(state.current.unwrap().track.id, held.id);
        assert_eq!((state.history, state.upcoming), (2, 5));
    }

    #[test]
    fn a_page_press_a_later_one_overtook_changes_nothing() {
        let library = Arc::new(memory().0);
        let (handle, engine) = web_player(&library);
        let sink = RecordingSink::default();
        let tracks = page_songs(4);
        let first = handle.claim_press();
        handle.claim_press();

        play_page_tracks(&handle, &library, &sink, &tracks, pick(&tracks, 1), first).unwrap();

        assert!(handle.state().current.is_none());
        assert!(engine.fake().loads.is_empty());
        assert!(sink.states.borrow().is_empty());
        assert_eq!(library.track(tracks[1].id).unwrap(), None);
    }

    #[test]
    fn a_song_that_is_not_on_the_page_is_refused_and_the_queue_stays() {
        let library = Arc::new(memory().0);
        let (handle, _) = web_player(&library);
        let sink = RecordingSink::default();
        let tracks = page_songs(4);
        let press = handle.claim_press();
        play_page_tracks(&handle, &library, &sink, &tracks, pick(&tracks, 1), press).unwrap();
        let before = handle.state();
        let id = Uuid::from_u128(999);
        let unknown = PagePick {
            position: 1,
            track_id: id,
            source: None,
        };
        let press = handle.claim_press();

        let error = play_page_tracks(&handle, &library, &sink, &tracks, unknown, press);

        assert!(matches!(
            error,
            Err(IpcError::Player(PlayerError::UnknownTrack { id: refused })) if refused == id
        ));
        assert_eq!(handle.state(), before);
        assert_eq!(sink.states.borrow().len(), 1);
    }

    #[test]
    fn player_payloads_serialize_for_the_ui() {
        let track = TrackRow {
            id: Uuid::from_u128(7),
            title: "Harbor Lights".to_owned(),
            artists: vec!["Mira Sol".to_owned()],
            album: None,
            duration_ms: 201_000,
            has_art: true,
            unmatched: false,
            unplayable: None,
            sources: vec![SourceTag {
                source: SourceKind::YouTube,
                badge: "YT",
                unplayable: false,
            }],
            added_at: None,
        };
        let wire_track = serde_json::to_value(&track).unwrap();
        let state = PlayerState {
            revision: 4,
            status: PlaybackStatus::Playing,
            current: Some(NowPlaying {
                key: 2,
                track: track.clone(),
                autoplay: false,
                alone: false,
            }),
            service: Some(SourceKind::Spotify),
            position_ms: 1_000,
            duration_ms: 201_000,
            volume: 80,
            can_next: true,
            can_previous: true,
            upcoming: 5,
            history: 2,
            queue_revision: 3,
            shuffle: true,
            repeat: Repeat::One,
            error: None,
            skipped: Some(Box::new(Skipped {
                key: 1,
                message: "Lumen skipped “Harbor Lights”.".to_owned(),
            })),
        };

        assert_eq!(
            serde_json::to_value(&state).unwrap(),
            json!({
                "revision": 4,
                "status": "playing",
                "current": { "key": 2, "track": wire_track, "autoplay": false, "alone": false },
                "service": "spotify",
                "positionMs": 1_000,
                "durationMs": 201_000,
                "volume": 80,
                "canNext": true,
                "canPrevious": true,
                "upcoming": 5,
                "history": 2,
                "queueRevision": 3,
                "shuffle": true,
                "repeat": "one",
                "error": null,
                "skipped": { "key": 1, "message": "Lumen skipped “Harbor Lights”." }
            })
        );
        assert_eq!(
            serde_json::to_value(PlayerPosition {
                revision: 4,
                position_ms: 2_000
            })
            .unwrap(),
            json!({ "revision": 4, "positionMs": 2_000 })
        );
        let slice = QueueSlice {
            queue_revision: 3,
            offset: 0,
            total: 5,
            items: vec![QueueItem {
                key: 8,
                track,
                autoplay: true,
            }],
        };
        assert_eq!(
            serde_json::to_value(&slice).unwrap(),
            json!({
                "queueRevision": 3,
                "offset": 0,
                "total": 5,
                "items": [{ "key": 8, "track": wire_track, "autoplay": true }]
            })
        );
        for (status, wire) in [
            (PlaybackStatus::Idle, "idle"),
            (PlaybackStatus::Loading, "loading"),
            (PlaybackStatus::Paused, "paused"),
            (PlaybackStatus::Reconnecting, "reconnecting"),
            (PlaybackStatus::Ended, "ended"),
            (PlaybackStatus::Error, "error"),
        ] {
            assert_eq!(serde_json::to_value(status).unwrap(), json!(wire));
        }
    }
}
