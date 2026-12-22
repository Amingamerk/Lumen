//! Start radio from the press to the Queue, over a real library, a fake engine
//! and YouTube Music behind a fake network.

use std::sync::Arc;
use std::time::Duration;

use tokio::task::yield_now;

use super::*;
use crate::audio::{FakeEngine, Media, NoStream, PlaybackStatus, TrackLookup};
use crate::catalog::{SourceRef, TrackRow};
use crate::library::testing::{memory, song};
use crate::library::{Match, MatchScores};
use crate::secrets::fake::MemoryStore;
use crate::sources::soundcloud::testing::{self as cloud, ok as cloud_ok, status as cloud_status};
use crate::sources::youtube::testing::{
    FakeClock, FakeTransport, TempDir, music_page, signed_in_cookies,
};
use crate::sources::youtube::{Account, Response, Session, TransportError, YouTube};

use super::super::tests::RecordingSink;

type Service = YouTube<MemoryStore, FakeTransport, FakeClock>;

const RADIO: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../crates/lumen-core/src/sources/youtube/fixtures/radio.json"
));
const RELATED: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../crates/lumen-core/src/sources/soundcloud/fixtures/related.json"
));
/// What the fixtures' replies queue.
const YOUTUBE_SONGS: [&str; 4] = ["Paper Lanterns", "Salt Road", "Low Orbit", "Long Tide"];
const CLOUD_SONGS: [&str; 3] = ["Harbour Lights", "Glass Garden", "Slow Ferry"];
/// How long a test's slow service is waited for.
const GRACE: Duration = Duration::from_millis(30);
/// A grace no fake answer can outrun: a failing service is reported by the
/// failure it was given whatever order the answers settle in.
const LONG_GRACE: Duration = Duration::from_secs(60);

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
    cloud_transport: FakeTransport,
    soundcloud: Arc<cloud::Service>,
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
    let cloud_transport = FakeTransport::default();
    let soundcloud = cloud::connected(
        &dir,
        &FakeClock::at(1_700_000_000_000),
        cloud_transport.clone(),
    );
    soundcloud.keep_radios_in(Arc::clone(&library));
    let player = PlayerHandle::with_tracks(
        Box::new(FakeEngine::default()),
        Box::new(Kept(Arc::clone(&library))),
    );
    Rig {
        _dir: dir,
        transport,
        youtube,
        cloud_transport,
        soundcloud,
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

fn cloud_answer(body: &str) -> Result<Response, TransportError> {
    Ok(cloud_ok(body.to_owned()))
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
        self.press_with_grace(n, GRACE).await
    }

    /// A press of Start radio whose services get no shorter a grace than
    /// `grace`.
    async fn press_with_grace(&self, n: u128, grace: Duration) -> Option<String> {
        let ticket = self.player.with(|p| p.claim_radio());
        let seed = self.library.track(Uuid::from_u128(n)).unwrap().unwrap();
        assert!(
            self.player
                .start_radio(&self.sink, ticket, seed.id, seed.id)
                .unwrap()
        );
        self.resolve_song();
        self.tune_with_grace(ticket, &seed, grace).await
    }

    /// Answers the fetch the current song waits for, if it waits for one, as
    /// the watcher does once yt-dlp has run.
    fn resolve_song(&self) {
        self.answer_song(Ok(Media::Stream {
            url: "https://a.googlevideo.com/seed".to_owned(),
            headers: Vec::new(),
            expires_at: None,
        }));
    }

    fn answer_song(&self, outcome: Result<Media, NoStream>) {
        self.player.with(|p| {
            if let Some(fetch) = p.due_fetch() {
                p.finish_fetch(fetch.ticket, outcome);
            }
        });
    }

    /// A press whose song is still waiting for its stream.
    fn start(&self, n: u128) -> (RadioTicket, Track) {
        let ticket = self.player.with(|p| p.claim_radio());
        let seed = self.library.track(Uuid::from_u128(n)).unwrap().unwrap();
        assert!(
            self.player
                .start_radio(&self.sink, ticket, seed.id, seed.id)
                .unwrap()
        );
        (ticket, seed)
    }

    async fn tune(&self, ticket: RadioTicket, seed: &Track) -> Option<String> {
        self.tune_with_grace(ticket, seed, GRACE).await
    }

    async fn tune_with_grace(
        &self,
        ticket: RadioTicket,
        seed: &Track,
        grace: Duration,
    ) -> Option<String> {
        let services = Services {
            youtube: Arc::clone(&self.youtube),
            soundcloud: Arc::clone(&self.soundcloud),
            grace,
        };
        tune(
            services,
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

    /// The song 10, known to the services these refs name.
    fn seed(&self, youtube: bool, soundcloud: bool) {
        let mut sources = Vec::new();
        if youtube {
            sources.push(SourceRef::youtube("ownSeedVid1"));
        }
        if soundcloud {
            sources.push(SourceRef {
                kind: SourceKind::SoundCloud,
                id: "123".to_owned(),
            });
        }
        let seed = Track {
            sources,
            ..other(10)
        };
        self.library.keep(&seed).unwrap();
    }

    fn sent(&self) -> (usize, usize) {
        (self.transport.sent(), self.cloud_transport.sent())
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
                "No YouTube Music radio: {why}. These songs come from your library."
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
             These songs come from your library."
        )
    );
    assert_eq!(rig.upcoming(), ["Song 2"]);
    assert_eq!(rig.transport.sent(), 0);
}

#[tokio::test]
async fn a_seed_neither_service_knows_gets_the_history_without_a_notice() {
    let rig = rig(2);
    let seed = Track {
        sources: vec![SourceRef {
            kind: SourceKind::Spotify,
            id: "sp".to_owned(),
        }],
        ..other(10)
    };
    rig.library.keep(&seed).unwrap();

    let notice = rig.press(10).await;

    assert_eq!(notice, None);
    assert_eq!(rig.upcoming().len(), 2);
    assert_eq!(rig.sent(), (0, 0));
}

#[tokio::test]
async fn a_soundcloud_seed_gets_soundclouds_related_songs_with_one_request() {
    let rig = rig(1);
    rig.seed(false, true);
    rig.cloud_transport.answer(cloud_answer(RELATED));

    let notice = rig.press(10).await;

    assert_eq!(notice, None);
    assert_eq!(rig.upcoming(), CLOUD_SONGS);
    assert_eq!(rig.sent(), (0, 1));
}

#[tokio::test]
async fn a_song_known_on_both_services_asks_each_once_and_mixes_their_songs() {
    let rig = rig(1);
    rig.seed(true, true);
    rig.transport.answer(ok(RADIO));
    rig.cloud_transport.answer(cloud_answer(RELATED));

    let notice = rig.press(10).await;

    assert_eq!(notice, None);
    let first = rig.upcoming();
    assert_eq!(
        first,
        [
            "Paper Lanterns",
            "Salt Road",
            "Harbour Lights",
            "Low Orbit",
            "Long Tide",
            "Glass Garden",
            "Slow Ferry"
        ]
    );
    assert_eq!(rig.sent(), (1, 1));

    // Both answers are kept.
    rig.press(10).await;

    assert_eq!(rig.upcoming(), first);
    assert_eq!(rig.sent(), (1, 1));
}

/// The failure a service gave is reported whatever order the answers settle
/// in: whichever side `hear` hears first, the other is still awaited under a
/// grace no fake answer can outrun, so a loaded machine cannot turn it into
/// "took too long".
#[tokio::test]
async fn one_service_failing_leaves_the_others_songs_and_says_which() {
    let rig_of = || {
        let rig = rig(1);
        rig.seed(true, true);
        rig
    };
    let youtube_fails = rig_of();
    youtube_fails.transport.answer(status(429));
    youtube_fails.cloud_transport.answer(cloud_answer(RELATED));

    let notice = youtube_fails.press_with_grace(10, LONG_GRACE).await;

    assert_eq!(
        notice.as_deref(),
        Some(
            "No YouTube Music radio: YouTube Music asked Lumen to slow down. \
             The radio goes on without it."
        )
    );
    assert_eq!(youtube_fails.upcoming(), CLOUD_SONGS);

    let cloud_fails = rig_of();
    cloud_fails.transport.answer(ok(RADIO));
    cloud_fails.cloud_transport.answer(Ok(cloud_status(429)));

    let notice = cloud_fails.press_with_grace(10, LONG_GRACE).await;

    assert_eq!(
        notice.as_deref(),
        Some(
            "No SoundCloud related songs: SoundCloud asked Lumen to slow down. \
             The radio goes on without it."
        )
    );
    assert_eq!(cloud_fails.upcoming(), YOUTUBE_SONGS);
    assert_eq!(cloud_fails.sent(), (1, 1));
}

#[tokio::test]
async fn both_services_failing_leaves_a_radio_from_the_history_alone() {
    let rig = rig(3);
    rig.seed(true, true);
    rig.transport.answer(Err(TransportError::Connect));
    rig.cloud_transport.answer(Err(TransportError::Connect));

    let notice = rig.press(10).await;

    assert_eq!(
        notice.as_deref(),
        Some(
            "No YouTube Music radio: could not reach YouTube Music. \
             No SoundCloud related songs: could not reach SoundCloud. \
             These songs come from your library."
        )
    );
    assert_eq!(rig.upcoming(), ["Song 1", "Song 2", "Song 3"]);
    assert_eq!(rig.sent(), (1, 1));
}

#[tokio::test]
async fn soundcloud_signed_out_sends_nothing_and_holds_nothing_back() {
    let rig = rig(1);
    rig.seed(true, true);
    rig.soundcloud.disconnect().unwrap();
    rig.transport.answer(ok(RADIO));

    let notice = rig.press(10).await;

    assert_eq!(
        notice.as_deref(),
        Some(
            "No SoundCloud related songs: not signed in to SoundCloud. \
             The radio goes on without it."
        )
    );
    assert_eq!(rig.upcoming(), YOUTUBE_SONGS);
    assert_eq!(rig.sent(), (1, 0));
}

#[tokio::test]
async fn a_slow_service_is_not_waited_for_once_another_has_given_songs() {
    let rig = rig(1);
    rig.seed(true, true);
    rig.transport.answer(ok(RADIO));
    let held = rig.cloud_transport.hold();

    let notice = rig.press(10).await;

    assert_eq!(
        notice.as_deref(),
        Some(
            "No SoundCloud related songs: SoundCloud took too long. \
             The radio goes on without it."
        )
    );
    assert_eq!(rig.upcoming(), YOUTUBE_SONGS);

    // The request that is out is let finish, and its answer is kept.
    held.send(cloud_answer(RELATED)).unwrap();
    for _ in 0..10 {
        yield_now().await;
    }
    rig.press(10).await;

    assert_eq!(rig.upcoming().len(), 7);
    assert_eq!(rig.sent(), (1, 1));
}

#[tokio::test]
async fn a_slow_service_is_waited_for_while_there_are_no_songs_yet() {
    let rig = rig(1);
    rig.seed(true, true);
    rig.transport.answer(status(500));
    let held = rig.cloud_transport.hold();
    let late = async {
        tokio::time::sleep(GRACE * 3).await;
        held.send(cloud_answer(RELATED)).unwrap();
    };

    let (_, ()) = tokio::join!(rig.press(10), late);

    assert_eq!(rig.upcoming(), CLOUD_SONGS);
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
             and your library has no other song."
        )
    );
    assert_eq!(rig.current(), "Song 1");
    assert!(rig.upcoming().is_empty());
}

#[tokio::test]
async fn a_radio_replaced_before_its_turn_sends_nothing() {
    let rig = rig(2);
    let ticket = rig.player.with(|p| p.claim_radio());
    let seed = other(1);
    rig.player
        .start_radio(&rig.sink, ticket, seed.id, seed.id)
        .unwrap();
    rig.player
        .play_list(&rig.sink, vec![Uuid::from_u128(2)], 0, None)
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
    let old = rig.player.with(|p| p.claim_radio());
    rig.player
        .start_radio(&rig.sink, old, first.id, first.id)
        .unwrap();
    rig.resolve_song();

    let answer = async {
        // Fail rather than spin forever should the radio send nothing.
        tokio::time::timeout(Duration::from_secs(10), async {
            while rig.transport.sent() == 0 {
                yield_now().await;
            }
        })
        .await
        .expect("the first radio never sent its request");
        let new = rig.player.with(|p| p.claim_radio());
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

/// Long enough for whatever is on its way to have been sent.
async fn settle() {
    tokio::time::sleep(GRACE * 3).await;
}

#[tokio::test]
async fn the_songs_run_goes_before_the_related_songs_request() {
    let rig = rig(1);
    rig.transport.answer(ok(RADIO));
    let (ticket, seed) = rig.start(1);
    let run = async {
        settle().await;
        assert_eq!(rig.transport.sent(), 0, "sent ahead of the song's run");
        rig.resolve_song();
    };

    let (notice, ()) = tokio::join!(rig.tune(ticket, &seed), run);

    assert_eq!(notice, None);
    assert_eq!(rig.transport.sent(), 1);
    assert_eq!(rig.upcoming(), YOUTUBE_SONGS);
}

#[tokio::test]
async fn soundclouds_request_is_not_held_back_nor_youtube_given_up_on_meanwhile() {
    let rig = rig(1);
    rig.seed(true, true);
    rig.transport.answer(ok(RADIO));
    rig.cloud_transport.answer(cloud_answer(RELATED));
    let (ticket, seed) = rig.start(10);
    // Longer than the grace a slow service gets.
    let run = async {
        settle().await;
        assert_eq!(rig.sent(), (0, 1));
        rig.resolve_song();
    };

    let (notice, ()) = tokio::join!(rig.tune(ticket, &seed), run);

    assert_eq!(notice, None);
    assert_eq!(rig.upcoming().len(), 7);
}

/// A radio that waits for nothing ends well within this.
async fn at_once<F: std::future::Future>(work: F) -> F::Output {
    let waited = tokio::time::timeout(Duration::from_secs(10), work).await;
    waited.expect("the radio waited for a song")
}

#[tokio::test]
async fn a_radio_on_a_song_that_already_plays_answers_at_once() {
    let rig = rig(1);
    rig.player
        .play_list(&rig.sink, vec![Uuid::from_u128(1)], 0, None)
        .unwrap();
    rig.resolve_song();
    rig.transport.answer(ok(RADIO));
    let (ticket, seed) = rig.start(1);

    assert_eq!(at_once(rig.tune(ticket, &seed)).await, None);

    assert_eq!(rig.upcoming(), YOUTUBE_SONGS);
}

#[tokio::test]
async fn a_kept_answer_does_not_wait_for_the_song() {
    let rig = rig(2);
    rig.transport.answer(ok(RADIO));
    rig.press(1).await;
    rig.player
        .play_list(&rig.sink, vec![Uuid::from_u128(2)], 0, None)
        .unwrap();
    let (ticket, seed) = rig.start(1);

    assert_eq!(at_once(rig.tune(ticket, &seed)).await, None);

    assert_eq!(rig.transport.sent(), 1);
    assert_eq!(rig.upcoming()[..4], YOUTUBE_SONGS);
}

#[tokio::test]
async fn a_song_that_cannot_be_resolved_does_not_hold_the_radio_back() {
    let rig = rig(1);
    rig.transport.answer(ok(RADIO));
    let (ticket, seed) = rig.start(1);
    let fail = async {
        settle().await;
        rig.answer_song(Err(NoStream {
            reason: "no stream".to_owned(),
            retry: false,
            skip: false,
            counts: false,
        }));
    };

    let both = async { tokio::join!(rig.tune(ticket, &seed), fail) };
    at_once(both).await;

    assert_eq!(rig.upcoming(), YOUTUBE_SONGS);
}

#[tokio::test]
async fn a_picked_song_that_is_unavailable_gives_way_to_its_radio() {
    let rig = rig(1);
    rig.transport.answer(ok(RADIO));
    let (ticket, seed) = rig.start(1);
    let fail = async {
        settle().await;
        rig.answer_song(Err(NoStream {
            reason: "this song is unavailable".to_owned(),
            retry: false,
            skip: true,
            counts: true,
        }));
    };

    let both = async { tokio::join!(rig.tune(ticket, &seed), fail) };
    at_once(both).await;

    assert_eq!(rig.current(), YOUTUBE_SONGS[0]);
    assert_eq!(rig.upcoming(), YOUTUBE_SONGS[1..]);
    assert_eq!(rig.player.state().status, PlaybackStatus::Loading);
}

#[tokio::test]
async fn a_radio_is_not_kept_waiting_while_the_song_is_tried_again() {
    let rig = rig(1);
    rig.seed(true, true);
    rig.transport.answer(ok(RADIO));
    rig.cloud_transport.answer(cloud_answer(RELATED));
    let (ticket, seed) = rig.start(10);
    let fail = async {
        settle().await;
        rig.answer_song(Err(NoStream {
            reason: "the network is down".to_owned(),
            retry: true,
            skip: true,
            counts: false,
        }));
    };

    let both = async { tokio::join!(rig.tune(ticket, &seed), fail) };
    at_once(both).await;

    assert_eq!(rig.sent(), (1, 1));
    assert_eq!(rig.upcoming().len(), 7);
    assert_eq!(rig.player.state().status, PlaybackStatus::Reconnecting);
}

#[tokio::test]
async fn pausing_lets_a_held_request_go_and_the_song_stays_paused() {
    let rig = rig(1);
    rig.transport.answer(ok(RADIO));
    let (ticket, seed) = rig.start(1);
    let pause = async {
        settle().await;
        assert_eq!(rig.transport.sent(), 0);
        rig.player.toggle(&rig.sink).unwrap();
    };

    let both = async { tokio::join!(rig.tune(ticket, &seed), pause) };
    at_once(both).await;

    assert_eq!(rig.transport.sent(), 1);
    assert_eq!(rig.upcoming(), YOUTUBE_SONGS);
    assert_eq!(rig.player.state().status, PlaybackStatus::Paused);
}

#[tokio::test]
async fn a_newer_radio_ends_a_held_request_without_sending_it() {
    let rig = rig(2);
    rig.transport.answer(ok(RADIO));
    let (old, first) = rig.start(1);
    let newer = async {
        settle().await;
        rig.start(2)
    };

    let both = async { tokio::join!(rig.tune(old, &first), newer) };
    let (notice, (ticket, seed)) = at_once(both).await;

    assert_eq!(notice, None);
    assert_eq!(rig.transport.sent(), 0);
    assert!(rig.upcoming().is_empty());

    rig.resolve_song();
    assert_eq!(at_once(rig.tune(ticket, &seed)).await, None);
    assert_eq!(rig.transport.sent(), 1);
    assert_eq!(rig.current(), "Song 2");
    assert_eq!(rig.upcoming(), YOUTUBE_SONGS);
}

#[tokio::test]
async fn a_new_list_ends_a_held_request_without_sending_it() {
    let rig = rig(2);
    let (ticket, seed) = rig.start(1);
    let replace = async {
        settle().await;
        rig.player
            .play_list(&rig.sink, vec![Uuid::from_u128(2)], 0, None)
            .unwrap();
    };

    let both = async { tokio::join!(rig.tune(ticket, &seed), replace) };
    let (notice, ()) = at_once(both).await;

    assert_eq!(notice, None);
    assert_eq!(rig.transport.sent(), 0);
    assert_eq!(rig.current(), "Song 2");
    assert!(rig.upcoming().is_empty());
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

impl Rig {
    /// The Related tab opened on the song 10.
    async fn related(&self) -> Vec<TrackRow> {
        let services = Services {
            youtube: Arc::clone(&self.youtube),
            soundcloud: Arc::clone(&self.soundcloud),
            grace: GRACE,
        };
        let seed = self.library.track(Uuid::from_u128(10)).unwrap().unwrap();
        related_of(services, Arc::clone(&self.library), seed, || true)
            .await
            .unwrap()
    }
}

fn related_titles(rows: &[TrackRow]) -> Vec<&str> {
    rows.iter().map(|row| row.title.as_str()).collect()
}

#[tokio::test]
async fn the_services_songs_are_listed_and_kept_without_touching_the_queue() {
    let rig = rig(1);
    rig.seed(true, false);
    rig.transport.answer(ok(RADIO));

    let rows = rig.related().await;

    assert_eq!(related_titles(&rows), YOUTUBE_SONGS);
    assert_eq!(rig.sent(), (1, 0));
    assert!(rig.upcoming().is_empty());
    assert!(rig.player.state().current.is_none());
    for row in &rows {
        assert!(
            rig.library.track(row.id).unwrap().is_some(),
            "{}",
            row.title
        );
    }
}

#[tokio::test]
async fn a_kept_answer_is_listed_again_with_no_request_at_all() {
    let rig = rig(1);
    rig.seed(true, true);
    rig.transport.answer(ok(RADIO));
    rig.cloud_transport.answer(cloud_answer(RELATED));
    let first = rig.related().await;
    assert_eq!(rig.sent(), (1, 1));

    let again = rig.related().await;

    assert_eq!(related_titles(&again), related_titles(&first));
    assert_eq!(rig.sent(), (1, 1));
}

#[tokio::test]
async fn one_kept_answer_is_enough_to_send_nothing() {
    let rig = rig(1);
    rig.seed(true, false);
    rig.transport.answer(ok(RADIO));
    rig.related().await;
    // The seed is matched to SoundCloud afterwards.
    rig.seed(true, true);

    let rows = rig.related().await;

    assert_eq!(related_titles(&rows), YOUTUBE_SONGS);
    assert_eq!(rig.sent(), (1, 0));
}

#[tokio::test]
async fn both_services_songs_are_blended_and_the_seed_is_left_out() {
    let rig = rig(1);
    rig.seed(true, true);
    rig.transport.answer(ok(RADIO));
    rig.cloud_transport.answer(cloud_answer(RELATED));

    let rows = rig.related().await;

    let titles = related_titles(&rows);
    for song in YOUTUBE_SONGS.iter().chain(&CLOUD_SONGS) {
        assert!(titles.contains(song), "{song} is missing from {titles:?}");
    }
    assert!(rows.iter().all(|row| row.id != Uuid::from_u128(10)));
}

#[tokio::test]
async fn a_service_that_is_offline_leaves_picks_from_the_library() {
    let rig = rig(3);
    rig.seed(true, false);
    rig.transport.answer(Err(TransportError::Connect));

    let rows = rig.related().await;

    assert!(!rows.is_empty());
    for row in &rows {
        assert!(row.id != Uuid::from_u128(10));
        assert!(row.title.starts_with("Song "), "{}", row.title);
    }
    assert!(rig.upcoming().is_empty());
}

#[tokio::test]
async fn signed_out_of_youtube_the_library_answers_and_nothing_is_sent() {
    let rig = signed_out(3);
    rig.seed(true, false);

    let rows = rig.related().await;

    assert!(!rows.is_empty());
    assert_eq!(rig.sent(), (0, 0));
}

#[tokio::test]
async fn a_stale_related_request_sends_nothing() {
    let rig = rig(1);
    rig.seed(true, true);
    rig.transport.answer(ok(RADIO));
    rig.cloud_transport.answer(cloud_answer(RELATED));
    let services = Services {
        youtube: Arc::clone(&rig.youtube),
        soundcloud: Arc::clone(&rig.soundcloud),
        grace: GRACE,
    };
    let seed = rig.library.track(Uuid::from_u128(10)).unwrap().unwrap();

    related_of(services, Arc::clone(&rig.library), seed, || false)
        .await
        .unwrap();

    assert_eq!(rig.sent(), (0, 0));
}
