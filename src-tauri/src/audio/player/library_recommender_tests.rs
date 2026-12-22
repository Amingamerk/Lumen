//! The library's Recommender behind the player: what plays when the Queue runs
//! out. The Recommender itself is tested in `lumen-core`.

use std::sync::Arc;
use std::time::Duration;

use uuid::Uuid;

use super::Player;
use crate::audio::{EngineEvent, FakeEngine, Media, TrackLookup};
use crate::catalog::Track;
use crate::library::Library;
use crate::library::testing::{START_MS, memory, song};
use crate::queue::Repeat;
use crate::recs::{LibraryRecommender, SharedCopy};

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

/// The songs 1 to `count`, each by an artist of its own.
fn library(count: u128) -> Arc<Library> {
    let (library, _) = memory();
    for n in 1..=count {
        let track = Track {
            artists: vec![format!("Artist {n}")],
            ..song(n)
        };
        library.keep(&track).unwrap();
    }
    Arc::new(library)
}

fn ready(library: &Arc<Library>) -> LibraryRecommender {
    let recommender = LibraryRecommender::new(Arc::clone(library), SharedCopy::default());
    recommender.refresh();
    recommender
}

struct Kept(Arc<Library>);

impl TrackLookup for Kept {
    fn track(&self, id: Uuid) -> Option<Track> {
        self.0.track(id).unwrap()
    }
}

fn player(library: &Arc<Library>) -> (Player<FakeEngine>, FakeEngine) {
    let engine = FakeEngine::default();
    let recommender = Box::new(ready(library));
    let mut player = Player::new(engine.clone(), recommender);
    player.set_tracks(Box::new(Kept(Arc::clone(library))));
    (player, engine)
}

/// The current song's stream arrives and its audio starts.
fn open(player: &mut Player<FakeEngine>, engine: &FakeEngine) {
    let fetch = player.due_fetch().expect("a fetch is due");
    let stream = Media::Stream {
        url: "https://a.googlevideo.com/x".to_owned(),
        headers: Vec::new(),
        expires_at: None,
    };
    player.finish_fetch(fetch.ticket, Ok(stream)).unwrap();
    engine.fake().duration = Duration::from_secs(200);
    player.on_engine_event(EngineEvent::Loaded);
}

#[test]
fn unplayed_rows_before_the_current_track_are_not_held_back() {
    let library = library(4);
    library.like(&crate::library::testing::song(1)).unwrap();
    let (mut player, _) = player(&library);
    player.play_list(vec![id(1), id(2), id(3)], 2).unwrap();

    let state = player.next_track().expect("a recommendation");

    assert_eq!(state.current.unwrap().track.id, id(1));
}

#[test]
fn a_played_list_entry_is_still_held_back() {
    let library = library(3);
    library.like(&crate::library::testing::song(1)).unwrap();
    let (mut player, engine) = player(&library);
    player.play_list(vec![id(1), id(2)], 0).unwrap();
    open(&mut player, &engine);
    player.next_track();

    let state = player.next_track().expect("a recommendation");

    assert_eq!(state.current.unwrap().track.id, id(3));
}

#[test]
fn a_played_track_stays_held_back_after_a_new_list_replaces_the_queue() {
    let library = library(3);
    library.like(&crate::library::testing::song(1)).unwrap();
    let (mut player, engine) = player(&library);
    player.play_list(vec![id(1)], 0).unwrap();
    open(&mut player, &engine);
    player.play_list(vec![id(2)], 0).unwrap();

    let state = player.next_track().expect("a recommendation");

    assert_eq!(state.current.unwrap().track.id, id(3));
}

#[test]
fn autoplay_can_pick_an_unplayed_row_before_the_list_start() {
    let library = library(8);
    let (mut player, engine) = player(&library);
    player.play_list(vec![id(1), id(2)], 1).unwrap();
    open(&mut player, &engine);
    assert!(player.state().can_next);

    let state = player.next_track().expect("a pick");

    let current = state.current.unwrap();
    assert!(current.autoplay);
    assert_eq!(current.track.id, id(1));
    assert_eq!(state.upcoming, 5);
    let waiting = player.queue_slice(0, 10).items;
    assert!(waiting.iter().all(|item| item.autoplay));
    assert!(waiting.iter().all(|item| item.track.id != current.track.id));
}

#[test]
fn repeat_still_adds_nothing() {
    for repeat in [Repeat::All, Repeat::One] {
        let library = library(8);
        let (mut player, engine) = player(&library);
        player.set_repeat(repeat);
        player.play_list(vec![id(1)], 0).unwrap();
        open(&mut player, &engine);

        player.next_track();

        assert_eq!(player.state().upcoming, 0);
        assert_eq!(player.state().current.unwrap().track.id, id(1));
    }
}

#[test]
fn an_empty_library_leaves_playback_working_with_no_picks() {
    let library = library(0);
    let (mut player, engine) = player(&library);
    // A song the Queue holds but the Recommender has not read.
    library.keep(&song(1)).unwrap();
    player.play_list(vec![id(1)], 0).unwrap();
    open(&mut player, &engine);

    assert!(!player.state().can_next);
    assert_eq!(player.next_track(), None);
    assert!(player.toggle_play().is_some());
    assert_eq!(player.state().upcoming, 0);
}

#[test]
fn a_song_that_sounded_since_the_library_was_read_does_not_come_straight_back() {
    let library = library(3);
    for n in 1..=3 {
        let track = library.track(id(n.into())).unwrap().unwrap();
        library.begin_play(n, &track, START_MS + n * 1_000).unwrap();
    }
    // It reads now, and the plays below are written nowhere.
    let (mut player, engine) = player(&library);
    player.play_list(vec![id(1)], 0).unwrap();
    open(&mut player, &engine);
    player.play_list(vec![id(3)], 0).unwrap();
    open(&mut player, &engine);

    let state = player.next_track().expect("a recommendation");

    // All were played lately: 2 is the one heard longest ago.
    assert_eq!(state.current.unwrap().track.id, id(2));
}
