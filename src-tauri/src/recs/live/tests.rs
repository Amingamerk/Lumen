//! The Recommender over a real library, alone and behind the player.

use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use uuid::Uuid;

use super::*;
use crate::audio::{EngineEvent, FakeEngine, Media, Player, TrackLookup};
use crate::catalog::{Catalog, Track};
use crate::library::testing::{memory, song};
use crate::queue::Repeat;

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
    let recommender = LibraryRecommender::new(Arc::clone(library));
    recommender.refresh();
    recommender
}

/// Waits for the pick the recommender's own thread should come to.
fn picks(recommender: &LibraryRecommender, wanted: Option<Uuid>) {
    let started = Instant::now();
    while recommender.recommend(&[], id(999_999), &[]) != wanted {
        assert!(started.elapsed() < Duration::from_secs(20), "never picked");
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn it_reads_the_library_when_it_starts_and_again_after_a_change() {
    let library = library(1);
    let recommender = LibraryRecommender::start(Arc::clone(&library)).unwrap();
    picks(&recommender, Some(id(1)));

    let liked = Track {
        artists: vec!["New".to_owned()],
        ..song(2)
    };
    library.like(&liked).unwrap();

    picks(&recommender, Some(id(2)));
}

#[test]
fn a_pick_does_not_wait_for_the_library() {
    let library = library(1);
    let recommender = ready(&library);
    let (done, heard) = mpsc::channel();
    let busy = library.hold();

    thread::scope(|scope| {
        scope.spawn(|| {
            let pick = recommender.recommend(&[], id(999_999), &[]);
            done.send(pick).unwrap();
        });
        let pick = heard.recv_timeout(Duration::from_secs(10));
        // Let go before the check, so a pick that waits cannot hang the test.
        drop(busy);
        assert_eq!(pick, Ok(Some(id(1))));
    });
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
    let mut player = Player::new(engine.clone(), Arc::new(Catalog::empty()), recommender);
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
fn autoplay_appends_library_songs_from_outside_the_list() {
    let library = library(8);
    let (mut player, engine) = player(&library);
    player.play_list(vec![id(1), id(2)], 1).unwrap();
    open(&mut player, &engine);
    assert!(player.state().can_next);

    let state = player.next_track().expect("a pick");

    let current = state.current.unwrap();
    assert!(current.autoplay);
    assert!(current.track.id.as_u128() > 2, "{:?}", current.track.id);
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
