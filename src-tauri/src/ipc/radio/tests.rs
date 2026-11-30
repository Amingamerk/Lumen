//! Start radio from the press to the Queue, over a real library, a fake engine
//! and YouTube Music behind a fake network.

use std::sync::Arc;

use tokio::task::yield_now;

use super::*;
use crate::audio::{FakeEngine, TrackLookup};
use crate::catalog::{Catalog, SourceRef};
use crate::library::testing::{memory, song};
use crate::library::{Match, MatchScores};
use crate::secrets::fake::MemoryStore;
use crate::sources::youtube::testing::{
    FakeClock, FakeTransport, TempDir, music_page, signed_in_cookies,
};
use crate::sources::youtube::{Account, Response, Session, TransportError, YouTube};

use super::super::tests::RecordingSink;

type Service = YouTube<MemoryStore, FakeTransport, FakeClock>;

const RADIO: &str = include_str!("../../sources/youtube/fixtures/radio.json");

struct Kept(Arc<Library>);

impl TrackLookup for Kept {
    fn track(&self, id: Uuid) -> Option<Track> {
        self.0.track(id).unwrap()
    }
}

struct Rig {
    _dir: TempDir,
    transport: FakeTransport,
    youtube: Arc<Service>,
    library: Arc<Library>,
    player: PlayerHandle,
    sink: RecordingSink,
}

/// A song nothing else here is by.
fn other(n: u128) -> Track {
    Track {
        artists: vec![format!("Artist {n}")],
        ..song(n)
    }
}

/// A signed-in service and a library holding the songs 1 to `count`.
fn rig(count: u128) -> Rig {
    let rig = signed_out(count);
    let session = Session::capture(music_page(), signed_in_cookies()).unwrap();
    let attempt = rig.youtube.account().begin_login();
    rig.youtube
        .complete_login(attempt, &session, |_| {})
        .unwrap();
    rig
}

fn signed_out(count: u128) -> Rig {
    let dir = TempDir::new();
    let transport = FakeTransport::default();
    let youtube = Arc::new(Service::new(
        Account::new(MemoryStore::default()),
        transport.clone(),
        FakeClock::at(1_700_000_000_000),
        dir.path().join("youtube-gate.json"),
        |_| {},
    ));
    let library = Arc::new(memory().0);
    for n in 1..=count {
        library.keep(&other(n)).unwrap();
    }
    youtube.keep_radios_in(Arc::clone(&library));
    let player = PlayerHandle::with_tracks(
        Arc::new(Catalog::empty()),
        Box::new(FakeEngine::default()),
        Box::new(Kept(Arc::clone(&library))),
    );
    Rig {
        _dir: dir,
        transport,
        youtube,
        library,
        player,
        sink: RecordingSink::default(),
    }
}

fn ok(body: &str) -> Result<Response, TransportError> {
    Ok(Response {
        status: 200,
        body: body.to_owned(),
        ..Response::default()
    })
}

fn status(status: u16) -> Result<Response, TransportError> {
    Ok(Response {
        status,
        ..Response::default()
    })
}

impl Rig {
    /// A press of Start radio on the library's song `n`.
    async fn press(&self, n: u128) -> Option<String> {
        let ticket = self.player.claim_radio();
        let seed = self.library.track(Uuid::from_u128(n)).unwrap().unwrap();
        assert!(
            self.player
                .start_radio(&self.sink, ticket, seed.id, seed.id)
                .unwrap()
        );
        self.tune(ticket, &seed).await
    }

    async fn tune(&self, ticket: RadioTicket, seed: &Track) -> Option<String> {
        tune(
            self.youtube.as_ref(),
            &self.player,
            Arc::clone(&self.library),
            ticket,
            seed,
            &self.sink,
        )
        .await
        .unwrap()
    }

    fn upcoming(&self) -> Vec<String> {
        let slice = self.player.queue_slice(0, 50);
        slice.items.into_iter().map(|i| i.track.title).collect()
    }

    fn current(&self) -> String {
        self.player.state().current.unwrap().track.title
    }
}

#[tokio::test]
async fn a_radio_plays_the_seed_and_queues_the_services_songs() {
    let rig = rig(1);
    rig.transport.answer(ok(RADIO));

    let notice = rig.press(1).await;

    assert_eq!(notice, None);
    assert_eq!(rig.current(), "Song 1");
    assert_eq!(
        rig.upcoming(),
        ["Paper Lanterns", "Salt Road", "Low Orbit", "Long Tide"]
    );
    assert_eq!(rig.transport.sent(), 1);
    let last = rig.sink.states.borrow().last().cloned().unwrap();
    assert_eq!(last.upcoming, 4);
}

#[tokio::test]
async fn the_same_radio_again_sends_nothing() {
    let rig = rig(1);
    rig.transport.answer(ok(RADIO));
    rig.press(1).await;
    let first = rig.upcoming();

    rig.press(1).await;

    assert_eq!(rig.upcoming(), first);
    assert_eq!(rig.transport.sent(), 1);
}

#[tokio::test]
async fn a_service_that_fails_leaves_a_radio_from_the_history_and_a_notice() {
    for (reply, why) in [
        (status(429), "YouTube Music asked Lumen to slow down"),
        (status(401), "YouTube Music refused the session"),
        (
            ok("<html></html>"),
            "YouTube Music gave an unexpected answer",
        ),
        (
            Err(TransportError::Connect),
            "could not reach YouTube Music",
        ),
    ] {
        let rig = rig(3);
        rig.transport.answer(reply);

        let notice = rig.press(1).await;

        assert_eq!(
            notice,
            Some(format!(
                "No YouTube Music radio: {why}. These songs come from your own history."
            ))
        );
        assert_eq!(rig.upcoming(), ["Song 2", "Song 3"], "{why}");
        assert_eq!(rig.transport.sent(), 1, "{why}");
    }
}

#[tokio::test]
async fn signed_out_sends_nothing_and_says_so() {
    let rig = signed_out(2);

    let notice = rig.press(1).await;

    assert_eq!(
        notice.as_deref(),
        Some(
            "No YouTube Music radio: not signed in to YouTube Music. \
             These songs come from your own history."
        )
    );
    assert_eq!(rig.upcoming(), ["Song 2"]);
    assert_eq!(rig.transport.sent(), 0);
}

#[tokio::test]
async fn a_seed_youtube_music_does_not_know_gets_the_history_without_a_notice() {
    let rig = rig(2);
    let cloud = Track {
        sources: vec![SourceRef {
            kind: SourceKind::SoundCloud,
            id: "77".to_owned(),
        }],
        ..other(10)
    };
    rig.library.keep(&cloud).unwrap();

    let notice = rig.press(10).await;

    assert_eq!(notice, None);
    assert_eq!(rig.upcoming().len(), 2);
    assert_eq!(rig.transport.sent(), 0);
}

#[tokio::test]
async fn a_made_up_sample_is_asked_about_nowhere() {
    let rig = rig(2);
    let sample = Track {
        sources: vec![SourceRef::youtube("fixture-12")],
        ..other(10)
    };
    rig.library.keep(&sample).unwrap();

    rig.press(10).await;

    assert_eq!(rig.transport.sent(), 0);
}

#[tokio::test]
async fn an_empty_answer_gets_the_history_without_a_notice() {
    let rig = rig(2);
    rig.transport.answer(ok(r#"{
        "responseContext": { "serviceTrackingParams": [
            { "params": [{ "key": "logged_in", "value": "1" }] } ]},
        "contents": { "singleColumnMusicWatchNextResultsRenderer": { "tabbedRenderer": {
            "watchNextTabbedResultsRenderer": { "tabs": [{ "tabRenderer": { "content": {
                "musicQueueRenderer": { "content": {
                    "playlistPanelRenderer": { "contents": [] } }}}}}]}}}}
    }"#));

    assert_eq!(rig.press(1).await, None);

    assert_eq!(rig.upcoming(), ["Song 2"]);
}

#[tokio::test]
async fn with_nothing_to_queue_the_queue_is_left_and_a_notice_says_so() {
    let rig = signed_out(1);

    let notice = rig.press(1).await;

    assert_eq!(
        notice.as_deref(),
        Some(
            "No radio from “Song 1”: not signed in to YouTube Music, \
             and your history has no other song."
        )
    );
    assert_eq!(rig.current(), "Song 1");
    assert!(rig.upcoming().is_empty());
}

#[tokio::test]
async fn a_radio_replaced_before_its_turn_sends_nothing() {
    let rig = rig(2);
    let ticket = rig.player.claim_radio();
    let seed = other(1);
    rig.player
        .start_radio(&rig.sink, ticket, seed.id, seed.id)
        .unwrap();
    rig.player
        .play_list(&rig.sink, vec![Uuid::from_u128(2)], 0)
        .unwrap();
    let announced = rig.sink.states.borrow().len();

    assert_eq!(rig.tune(ticket, &seed).await, None);

    assert_eq!(rig.transport.sent(), 0);
    assert_eq!(rig.sink.states.borrow().len(), announced);
    assert!(rig.upcoming().is_empty());
}

#[tokio::test]
async fn a_newer_radio_leaves_the_older_ones_answer_out_of_the_queue() {
    let rig = rig(2);
    let held = rig.transport.hold();
    let (first, second) = (other(1), other(2));
    let old = rig.player.claim_radio();
    rig.player
        .start_radio(&rig.sink, old, first.id, first.id)
        .unwrap();

    let answer = async {
        yield_now().await;
        let new = rig.player.claim_radio();
        rig.player
            .start_radio(&rig.sink, new, second.id, second.id)
            .unwrap();
        held.send(ok(RADIO)).unwrap();
    };
    let (notice, ()) = tokio::join!(rig.tune(old, &first), answer);

    assert_eq!(notice, None);
    assert_eq!(rig.current(), "Song 2");
    assert!(rig.upcoming().is_empty());
    assert_eq!(rig.transport.sent(), 1);
}

#[test]
fn the_seed_is_kept_and_read_back_with_its_match() {
    let library = Arc::new(memory().0);
    let spotify = Track {
        sources: vec![SourceRef {
            kind: SourceKind::Spotify,
            id: "sp".to_owned(),
        }],
        ..other(5)
    };
    library.keep(&spotify).unwrap();
    let matched = Match {
        from: spotify.sources[0].clone(),
        to: SourceRef::youtube("matchedVid1"),
        scores: MatchScores {
            artist: 100.0,
            title: 100.0,
            duration: 100.0,
            overall: 100.0,
        },
    };
    library.keep_match(&matched).unwrap();
    let handle = LibraryHandle::available(Arc::clone(&library), None);

    let seed = seed_of(&handle, None, spotify.id).unwrap();

    assert_eq!(seed.sources.len(), 2);
    assert_eq!(seed.sources[1], SourceRef::youtube("matchedVid1"));
}

#[test]
fn a_live_result_is_kept_so_the_queue_finds_it() {
    let library = Arc::new(memory().0);
    let handle = LibraryHandle::available(Arc::clone(&library), None);
    let live = other(9);

    let seed = seed_of(&handle, Some(live.clone()), live.id).unwrap();

    assert_eq!(seed, live);
    assert_eq!(library.track(live.id).unwrap(), Some(live));
}

#[test]
fn a_song_nobody_knows_is_refused() {
    let handle = LibraryHandle::available(Arc::new(memory().0), None);

    assert!(seed_of(&handle, None, Uuid::from_u128(1)).is_err());
}
