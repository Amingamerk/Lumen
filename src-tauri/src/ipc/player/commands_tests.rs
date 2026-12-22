use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use serde_json::json;

use super::super::super::lock;
use super::super::super::tests::RecordingSink;
use super::super::handle::{LibraryTracks, command};
use super::*;
use crate::audio::{
    FakeEngine, FakeTracks, Media, NowPlaying, PlaybackStatus, PlayerPosition, PlayerState,
    QueueItem, QueueSlice, Skipped, TrackLookup,
};
use crate::catalog::{SourceKind, SourceRef, SourceTag, Track, TrackRow};
use crate::library::testing::{mark_soundcloud, memory};
use crate::queue::Repeat;

fn handle() -> PlayerHandle {
    PlayerHandle::with_tracks(Box::new(FakeEngine::default()), Box::new(FakeTracks::of(3)))
}

fn play(handle: &PlayerHandle, sink: &RecordingSink, start: usize) -> Result<(), IpcError> {
    handle.play_list(sink, FakeTracks::ids(3), start, None)
}

#[test]
fn a_command_announces_the_new_state_once() {
    let handle = handle();
    let sink = RecordingSink::default();

    play(&handle, &sink, 0).unwrap();

    assert_eq!(*sink.states.borrow(), [lock(&handle.player).state()]);
    assert_eq!(sink.states.borrow()[0].revision, 1);
}
#[tokio::test]
// Held on purpose: the command must not need it where it is first polled.
#[expect(clippy::await_holding_lock)]
async fn a_player_command_never_waits_for_the_player_on_the_thread_that_asked() {
    let handle = handle();
    play(&handle, &RecordingSink::default(), 0).unwrap();
    // What a long write or mpv call would do.
    let busy = lock(&handle.player);
    let mut next = std::pin::pin!(off_thread(
        &handle,
        RecordingSink::default(),
        |player, sink| player.next(sink),
    ));

    let first = std::future::poll_fn(|context| {
        std::task::Poll::Ready(next.as_mut().poll(context).is_pending())
    })
    .await;
    assert!(first, "the command waits elsewhere");
    drop(busy);
    next.await.unwrap();

    let current = handle.current_track().expect("a song");
    assert_eq!(current.id, FakeTracks::ids(3)[1]);
}

#[tokio::test]
// Held on purpose: queueing must not need it where it is first polled.
#[expect(clippy::await_holding_lock)]
async fn queueing_never_waits_for_the_player_on_the_thread_that_asked() {
    let handle = handle();
    play(&handle, &RecordingSink::default(), 0).unwrap();
    let playing = handle.current_track().expect("a song").id;
    let library = LibraryHandle::available(Arc::new(memory().0), None);
    let busy = lock(&handle.player);
    let mut keep = std::pin::pin!(keep_for_queue(&handle, library, None, playing));

    let first = std::future::poll_fn(|context| {
        std::task::Poll::Ready(keep.as_mut().poll(context).is_pending())
    })
    .await;
    assert!(first, "the player is read elsewhere");
    drop(busy);

    let (id, kept) = keep.await.unwrap();
    assert_eq!(kept, Some((playing, id)), "the song that plays is queued");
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

    let error = play(&handle, &sink, 3).expect_err("there is no fourth song");

    assert!(matches!(error, IpcError::Player(PlayerError::Queue(_))));
    assert!(sink.states.borrow().is_empty());
}
#[test]
fn a_spotify_hit_is_kept_and_plays_by_itself_in_the_web_player() {
    let library = Arc::new(memory().0);
    let engine = FakeEngine::default();
    let handle = PlayerHandle::with_tracks(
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

/// A library that looks at the player while it reads a list, and empties the
/// Queue if it can.
#[derive(Clone, Default)]
struct ClearsWhileRead {
    player: Arc<OnceLock<PlayerHandle>>,
    free_reads: Arc<AtomicUsize>,
}

impl TrackLookup for ClearsWhileRead {
    fn track(&self, id: Uuid) -> Option<Track> {
        FakeTracks::of(3).track(id)
    }

    fn rows(&self, ids: &[Uuid]) -> Vec<Option<TrackRow>> {
        let handle = self.player.get().expect("the player");
        if let Ok(mut player) = handle.player.try_lock() {
            self.free_reads.fetch_add(1, Ordering::Relaxed);
            player.clear_queue();
        }
        ids.iter().map(|&id| self.row(id)).collect()
    }
}

#[test]
fn a_slice_is_read_without_the_player_and_shows_the_queue_it_was_taken_from() {
    let library = ClearsWhileRead::default();
    let handle =
        PlayerHandle::with_tracks(Box::new(FakeEngine::default()), Box::new(library.clone()));
    play(&handle, &RecordingSink::default(), 1).unwrap();
    assert!(library.player.set(handle.clone()).is_ok());
    let before = handle.state().queue_revision;
    let [first, _, third] = [0, 1, 2].map(|n| FakeTracks::ids(3)[n]);
    let shown = |slice: &QueueSlice| -> Vec<Uuid> {
        slice.items.iter().map(|item| item.track.id).collect()
    };

    let upcoming = handle.queue_slice(0, 10);
    let played = handle.history_slice(0, 10);

    assert_eq!(library.free_reads.load(Ordering::Relaxed), 2);
    assert_eq!((upcoming.queue_revision, upcoming.total), (before, 1));
    assert_eq!(shown(&upcoming), [third]);
    assert_ne!(played.queue_revision, before);
    assert_eq!(shown(&played), [first]);
}

#[test]
fn the_library_reads_a_list_as_it_reads_each_song() {
    let library = Arc::new(memory().0);
    library.keep(&FakeTracks::track(1)).unwrap();
    let barred = mark_soundcloud(&library, 2);
    let mut spotify = FakeTracks::track(3);
    spotify.sources = vec![spotify_ref()];
    library.keep(&spotify).unwrap();
    let tracks = LibraryTracks::new(library, Box::new(|| true), Box::new(|| true));
    let ids = [1, 2, 3, 9, 1].map(Uuid::from_u128);
    assert_eq!(barred.id, ids[1]);

    let one_by_one: Vec<Option<TrackRow>> = ids.iter().map(|&id| tracks.row(id)).collect();

    assert_eq!(tracks.rows(&ids), one_by_one);
    assert!(one_by_one[3].is_none());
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
        loading_stage: None,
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
            "loadingStage": null,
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
