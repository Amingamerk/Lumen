use std::time::Duration;

use tokio::sync::oneshot;

use super::*;
use crate::catalog::{SourceKind, SourceRef, Track};
use crate::library::testing::{library_at, song};
use crate::library::{Match, MatchScores};
use crate::secrets::fake::MemoryStore;
use crate::sources::soundcloud::SoundCloud;
use crate::sources::soundcloud::testing as soundcloud_fake;
use crate::sources::spotify::testing as spotify_fake;
use crate::sources::youtube::testing::{
    FakeClock, FakeTransport, TempDir, music_page, signed_in_cookies, song_reply,
};
use crate::sources::youtube::{Account, Response, Session, TransportError};

const NOW: u64 = 1_700_000_000_000;
const ISRC: &str = "USUM71703861";

type Service = Matcher<MemoryStore, FakeTransport, FakeClock>;
type Heard = Arc<Mutex<Vec<MatchStatus>>>;

struct Fixture {
    _dir: TempDir,
    clock: FakeClock,
    spotify_http: FakeTransport,
    youtube_http: FakeTransport,
    soundcloud_http: FakeTransport,
    library: Arc<Library>,
    spotify: Arc<Spotify<MemoryStore, FakeTransport, FakeClock>>,
    youtube: Arc<YouTube<MemoryStore, FakeTransport, FakeClock>>,
    soundcloud: Arc<SoundCloud<MemoryStore, FakeTransport, FakeClock>>,
    heard: Heard,
    matcher: Service,
}

/// Song `n` as the import stores it, 200 s long.
fn imported(n: u32) -> Track {
    Track {
        title: "Paper Lanterns".to_owned(),
        artists: vec!["Ada Brook".to_owned()],
        sources: vec![SourceRef {
            kind: SourceKind::Spotify,
            id: format!("{n:022}"),
        }],
        ..song(u128::from(n))
    }
}

/// Signed in to both services, with `songs` imported and nothing sent.
fn fixture(songs: u32) -> Fixture {
    let fixture = signed_out(songs);
    fixture.sign_in();
    fixture
}

/// As [`fixture`], with SoundCloud connected too.
fn with_soundcloud(songs: u32) -> Fixture {
    let mut f = fixture(songs);
    f.soundcloud = soundcloud_fake::connected(&f._dir, &f.clock, f.soundcloud_http.clone());
    f.matcher = f.restarted_matcher();
    f
}

/// As [`fixture`], without a YouTube Music session.
fn signed_out(songs: u32) -> Fixture {
    let dir = TempDir::new();
    let clock = FakeClock::at(NOW);
    let (spotify_http, youtube_http) = (FakeTransport::default(), FakeTransport::default());
    let library = Arc::new(library_at(&dir.path().join("lumen.db")).0);
    let spotify = Arc::new(Spotify::new(
        MemoryStore::default(),
        spotify_http.clone(),
        clock.clone(),
        Arc::clone(&library),
        dir.path().join("spotify-gate.json"),
        |_| {},
    ));
    let youtube = Arc::new(YouTube::new(
        Account::new(MemoryStore::default()),
        youtube_http.clone(),
        clock.clone(),
        dir.path().join("youtube-gate.json"),
        |_| {},
    ));
    let soundcloud_http = FakeTransport::default();
    let soundcloud = SoundCloud::new(
        MemoryStore::default(),
        soundcloud_http.clone(),
        clock.clone(),
        dir.path().join("soundcloud-signed-out-gate.json"),
        |_| {},
    );
    let attempt = spotify.begin_login();
    let session = spotify_fake::session("fake-sp-dc");
    assert!(spotify.complete_login(attempt, &session).unwrap());
    let import = library.begin_spotify_import().unwrap();
    let page: Vec<_> = (1..=songs).map(|n| (n as usize, imported(n))).collect();
    let finished = crate::library::SpotifyImport {
        finished: true,
        ..import
    };
    library.store_spotify_page(&page, finished).unwrap();
    let heard = Heard::default();
    let sink = Arc::clone(&heard);
    let matcher = Matcher::new(
        Arc::clone(&library),
        Arc::clone(&spotify),
        Arc::clone(&youtube),
        Arc::clone(&soundcloud),
        clock.clone(),
        move |status| sink.lock().unwrap().push(status),
    );
    Fixture {
        _dir: dir,
        clock,
        spotify_http,
        youtube_http,
        soundcloud_http,
        library,
        spotify,
        youtube,
        soundcloud,
        heard,
        matcher,
    }
}

fn ok(body: impl Into<String>) -> Result<Response, TransportError> {
    Ok(Response {
        status: 200,
        body: body.into(),
        ..Response::default()
    })
}

fn status(status: u16) -> Result<Response, TransportError> {
    Ok(Response {
        status,
        ..Response::default()
    })
}

impl Fixture {
    /// The matching queue of the same app started again.
    fn restarted_matcher(&self) -> Service {
        Matcher::new(
            Arc::clone(&self.library),
            Arc::clone(&self.spotify),
            Arc::clone(&self.youtube),
            Arc::clone(&self.soundcloud),
            self.clock.clone(),
            |_| {},
        )
    }

    fn sign_in(&self) {
        let session = Session::capture(music_page(), signed_in_cookies()).unwrap();
        let attempt = self.youtube.account().begin_login();
        let stored = self.youtube.complete_login(attempt, &session, |_| {});
        assert!(stored.unwrap());
    }

    /// The token flow, which one run of lookups asks for once.
    fn tokens(&self) {
        for body in spotify_fake::token_flow(NOW) {
            self.spotify_http.answer(ok(body));
        }
    }

    fn metadata(&self, isrc: Option<&str>) {
        let ids = isrc.map(|id| format!(r#"{{"type":"isrc","id":"{id}"}}"#));
        let body = format!(
            r#"{{"gid":"00","external_id":[{}]}}"#,
            ids.unwrap_or_default()
        );
        self.spotify_http.answer(ok(body));
    }

    /// A search reply of official songs: video, title and artist.
    fn songs(&self, rows: &[(&str, &str, &str)]) {
        let rows = rows
            .iter()
            .map(|(video, title, artist)| song_reply::row(video, title, artist))
            .collect();
        self.youtube_http.answer(ok(song_reply::reply(rows)));
    }

    fn found(&self, video: &str) {
        self.songs(&[(video, "Paper Lanterns", "Ada Brook")]);
    }

    fn queries(&self) -> Vec<String> {
        self.youtube_http
            .bodies()
            .iter()
            .map(|body| {
                let body: serde_json::Value = serde_json::from_str(body).unwrap();
                body["query"].as_str().unwrap().to_owned()
            })
            .collect()
    }

    fn matched(&self, n: u32) -> Option<Match> {
        self.library.match_for(&imported(n).sources[0]).unwrap()
    }

    fn video(&self, n: u32) -> Option<String> {
        self.matched(n).map(|found| found.to.id)
    }

    fn state(&self) -> MatchState {
        self.matcher.status().state
    }
}

const TEXT: &str = "Paper Lanterns Ada Brook";

#[tokio::test]
async fn an_isrc_hit_wins() {
    let f = fixture(1);
    f.tokens();
    f.metadata(Some(ISRC));
    // Another title altogether: the one verified hit of an ISRC search wins.
    f.songs(&[("videoisrc01", "Lanternes de papier", "Ada Brook")]);

    f.matcher.run().await;

    assert_eq!(f.queries(), [ISRC]);
    let found = f.matched(1).unwrap();
    assert_eq!(found.to.id, "videoisrc01");
    assert_eq!(found.to.kind, SourceKind::YouTube);
    assert_eq!(found.scores.artist, 100.0);
    assert_eq!(found.scores.duration, 100.0);
    assert_eq!(f.state(), MatchState::Done);
    // What its row said is kept for review: here every match is asked for.
    let limits = crate::library::ReviewLimits {
        min_duration: 0.0,
        min_overall: 101.0,
    };
    let review = f.library.review_slice(limits, 0, 10).unwrap();
    let candidate = review.tracks[0].candidate.clone().unwrap();
    assert_eq!(candidate.title, "Lanternes de papier");
}

#[tokio::test]
async fn without_one_verified_isrc_hit_the_title_and_artists_are_searched() {
    for isrc_rows in [
        vec![],
        vec![
            ("videoisrc01", "Paper Lanterns", "Ada Brook"),
            ("videoisrc02", "Paper Lanterns", "Ada Brook"),
        ],
    ] {
        let f = fixture(1);
        f.tokens();
        f.metadata(Some(ISRC));
        f.songs(&isrc_rows);
        f.songs(&[
            ("videolive01", "Paper Lanterns (Live)", "Ada Brook"),
            ("videocover1", "Paper Lanterns", "Nils Harbor"),
            ("videosong01", "Paper Lanterns", "Ada Brook"),
        ]);

        f.matcher.run().await;

        assert_eq!(f.queries(), [ISRC, TEXT]);
        assert_eq!(f.video(1).as_deref(), Some("videosong01"));
    }
}

#[tokio::test]
async fn a_song_without_an_isrc_is_matched_by_title_and_artists() {
    let f = fixture(1);
    f.tokens();
    f.metadata(None);
    f.found("videosong01");

    f.matcher.run().await;

    assert_eq!(f.queries(), [TEXT]);
    assert_eq!(f.video(1).as_deref(), Some("videosong01"));
}

#[tokio::test]
async fn a_cached_match_starts_no_request() {
    let f = fixture(1);
    let kept = Match {
        from: imported(1).sources.remove(0),
        to: SourceRef {
            kind: SourceKind::YouTube,
            id: "videokept01".to_owned(),
        },
        scores: MatchScores {
            artist: 100.0,
            title: 100.0,
            duration: 100.0,
            overall: 100.0,
        },
    };
    f.library.keep_match(&kept).unwrap();

    f.matcher.run().await;

    assert_eq!((f.spotify_http.sent(), f.youtube_http.sent()), (0, 0));
    assert_eq!(f.state(), MatchState::Done);
}

#[tokio::test]
async fn a_song_asked_for_at_its_turn_gets_one_search_and_keeps_the_match() {
    let f = fixture(2);
    f.found("videosong01");

    assert!(f.matcher.match_now(imported(2).id, || true).await);

    assert_eq!(f.queries(), [TEXT]);
    assert_eq!(f.spotify_http.sent(), 0);
    assert_eq!(f.video(2).as_deref(), Some("videosong01"));
    assert_eq!(f.video(1), None);
    assert_eq!(f.heard.lock().unwrap().last().unwrap().matched, 1);
}

#[tokio::test]
async fn a_search_at_its_turn_that_finds_nothing_leaves_the_song_to_the_queue() {
    let f = fixture(1);
    f.songs(&[("videocover1", "Another Song", "Nils Harbor")]);

    assert!(!f.matcher.match_now(imported(1).id, || true).await);

    assert_eq!(f.queries(), [TEXT]);
    assert_eq!(f.video(1), None);
    assert!(f.library.spotify_waiting(imported(1).id).unwrap());
    let next = f.library.next_to_match().unwrap().unwrap();
    assert!(!next.isrc_missed);
}

#[tokio::test]
async fn a_search_at_its_turn_that_fails_is_not_counted_against_the_song() {
    let f = fixture(1);
    for _ in 0..MAX_SONG_TRIES {
        f.youtube_http.answer(status(500));
        assert!(!f.matcher.match_now(imported(1).id, || true).await);
        f.clock.advance(Duration::from_secs(7_200));
        f.youtube.resume();
    }

    assert_eq!(f.youtube_http.sent(), MAX_SONG_TRIES);
    assert!(f.library.spotify_waiting(imported(1).id).unwrap());
}

#[tokio::test]
async fn a_search_nobody_waits_for_any_more_is_not_sent() {
    let f = fixture(1);

    assert!(!f.matcher.match_now(imported(1).id, || false).await);

    assert_eq!(f.youtube_http.sent(), 0);
}

#[tokio::test]
async fn nothing_is_asked_at_a_songs_turn_while_youtube_music_is_signed_out() {
    let f = signed_out(1);

    assert!(!f.matcher.match_now(imported(1).id, || true).await);

    assert_eq!(f.youtube_http.sent(), 0);
}

#[tokio::test]
async fn a_song_that_had_its_turn_is_not_asked_about_again() {
    let f = fixture(2);
    f.found("videosong01");
    assert!(f.matcher.match_now(imported(1).id, || true).await);
    f.library
        .give_up_matching(&imported(2).sources[0].id)
        .unwrap();

    // One has its match by now, the other none to be had.
    assert!(f.matcher.match_now(imported(1).id, || true).await);
    assert!(!f.matcher.match_now(imported(2).id, || true).await);

    assert_eq!(f.youtube_http.sent(), 1);
}

const ALMOST_AN_HOUR: Duration = Duration::from_secs(60 * 60 - 1);

impl Fixture {
    /// An answered search for a song's turn that finds nothing usable.
    fn misses(&self) {
        self.songs(&[("videocover1", "Another Song", "Nils Harbor")]);
    }

    async fn turn(&self) -> bool {
        self.matcher.match_now(imported(1).id, || true).await
    }
}

#[tokio::test]
async fn a_song_that_was_missed_is_not_searched_again_for_an_hour() {
    for nothing in [
        search_reply(&[]),
        ok(song_reply::reply(vec![song_reply::row(
            "videocover1",
            "Another Song",
            "Nils Harbor",
        )])),
    ] {
        let f = fixture(1);
        let answer = f.youtube_http.hold();
        let (matched, ()) = tokio::join!(f.turn(), async {
            while f.youtube_http.sent() == 0 {
                tokio::task::yield_now().await;
            }
            // The hour starts at the answer, not when the search went out.
            f.clock.advance(Duration::from_secs(600));
            assert!(answer.send(nothing).is_ok());
        });
        assert!(!matched);

        f.clock.advance(ALMOST_AN_HOUR);
        let slept = f.clock.slept().len();
        assert!(!f.turn().await);
        assert_eq!(f.youtube_http.sent(), 1);
        // Nothing waited at the gate either.
        assert_eq!(f.clock.slept().len(), slept);

        f.clock.advance(Duration::from_secs(1));
        f.found("videosong01");
        assert!(f.turn().await);
        assert_eq!(f.youtube_http.sent(), 2);
    }
}

#[tokio::test]
async fn a_search_that_got_no_answer_is_not_remembered_as_a_miss() {
    for failure in [status(500), status(429), Err(TransportError::Connect)] {
        let f = fixture(1);
        f.youtube_http.answer(failure);
        assert!(!f.turn().await);

        // Past the cool-down, well within the hour.
        f.clock.advance(Duration::from_secs(120));
        f.found("videosong01");

        assert!(f.turn().await);
        assert_eq!(f.youtube_http.sent(), 2);
    }
}

#[tokio::test]
async fn a_search_that_was_never_sent_is_not_remembered_as_a_miss() {
    let f = signed_out(1);
    assert!(!f.turn().await);
    f.sign_in();
    assert!(!f.matcher.match_now(imported(1).id, || false).await);
    f.found("videosong01");

    assert!(f.turn().await);
    assert_eq!(f.youtube_http.sent(), 1);
}

#[tokio::test]
async fn a_match_made_after_a_miss_plays_at_once() {
    let f = fixture(1);
    f.misses();
    assert!(!f.turn().await);

    f.library.keep_match(&kept(1, "videokept01")).unwrap();

    assert!(f.turn().await);
    assert_eq!(f.youtube_http.sent(), 1);
}

#[tokio::test]
async fn the_queue_gives_a_missed_song_its_full_turn() {
    let f = fixture(1);
    f.misses();
    assert!(!f.turn().await);
    f.tokens();
    f.metadata(None);
    f.found("videosong01");

    f.matcher.run().await;

    assert_eq!(f.queries(), [TEXT, TEXT]);
    assert_eq!(f.video(1).as_deref(), Some("videosong01"));
    assert!(f.turn().await);
}

#[tokio::test]
async fn a_forgotten_miss_is_searched_again() {
    let f = fixture(1);
    f.misses();
    assert!(!f.turn().await);
    f.found("videosong01");

    f.matcher.forget_miss(imported(1).id);

    assert!(f.turn().await);
    assert_eq!(f.youtube_http.sent(), 2);
}

#[tokio::test]
async fn a_miss_answered_while_another_search_for_the_song_waits_drops_that_one() {
    let f = fixture(1);
    let answer = f.youtube_http.hold();

    let (first, second, ()) = tokio::join!(f.turn(), f.turn(), async {
        while f.youtube_http.sent() == 0 {
            tokio::task::yield_now().await;
        }
        assert!(answer.send(search_reply(&[])).is_ok());
    });

    assert!(!first && !second);
    assert_eq!(f.youtube_http.sent(), 1);
}

#[test]
fn only_so_many_misses_are_remembered_and_the_oldest_goes_first() {
    let f = fixture(1);
    let track = |n: usize| Uuid::from_u128(n as u128);

    for n in 0..MAX_MISSES {
        f.matcher.keep_miss(track(n));
    }
    // Missed again, so it is the newest.
    f.matcher.keep_miss(track(0));
    f.matcher.keep_miss(track(MAX_MISSES));

    assert!(!f.matcher.missed(track(1)));
    assert!(f.matcher.missed(track(0)));
    assert!(f.matcher.missed(track(2)) && f.matcher.missed(track(MAX_MISSES)));
    assert_eq!(f.matcher.lock().misses.len(), MAX_MISSES);
}

/// A match of song `n` that something else kept meanwhile.
fn kept(n: u32, video: &str) -> Match {
    Match {
        from: imported(n).sources.remove(0),
        to: SourceRef {
            kind: SourceKind::YouTube,
            id: video.to_owned(),
        },
        scores: MatchScores {
            artist: 100.0,
            title: 100.0,
            duration: 100.0,
            overall: 100.0,
        },
    }
}

/// Keeps another match of song 1 while the request held back by `answer` is
/// under way, then answers it with `reply`.
async fn matched_meanwhile(
    f: &Fixture,
    http: &FakeTransport,
    answer: oneshot::Sender<Result<Response, TransportError>>,
    reply: Result<Response, TransportError>,
) {
    while http.sent() == 0 {
        tokio::task::yield_now().await;
    }
    f.library.keep_match(&kept(1, "videokept01")).unwrap();
    assert!(answer.send(reply).is_ok());
}

fn search_reply(videos: &[&str]) -> Result<Response, TransportError> {
    let row = |video: &&str| song_reply::row(video, "Paper Lanterns", "Ada Brook");
    ok(song_reply::reply(videos.iter().map(row).collect()))
}

/// Whether the queue has given up on song `n`.
fn given_up(f: &Fixture, n: u32) -> bool {
    f.library.spotify_given_up(&imported(n).sources[0].id)
}

#[tokio::test]
async fn a_song_matched_while_its_search_waits_at_the_gate_is_not_searched() {
    let f = fixture(1);
    // Asked when the gate lets the search go: the queue got there first.
    let wanted = || {
        f.library.keep_match(&kept(1, "videokept01")).unwrap();
        true
    };

    assert!(f.matcher.match_now(imported(1).id, wanted).await);

    assert_eq!(f.youtube_http.sent(), 0);
}

#[tokio::test]
async fn a_song_given_up_while_its_search_waits_at_the_gate_is_not_searched() {
    let f = fixture(1);
    let wanted = || {
        let id = &imported(1).sources[0].id;
        f.library.give_up_matching(id).unwrap();
        true
    };

    assert!(!f.matcher.match_now(imported(1).id, wanted).await);

    assert_eq!(f.youtube_http.sent(), 0);
}

#[tokio::test]
async fn a_match_kept_while_the_search_at_its_turn_is_under_way_stays() {
    for reply in [
        search_reply(&["videosong01"]),
        search_reply(&[]),
        status(500),
    ] {
        let f = fixture(1);
        let answer = f.youtube_http.hold();

        let (matched, ()) = tokio::join!(
            f.matcher.match_now(imported(1).id, || true),
            matched_meanwhile(&f, &f.youtube_http, answer, reply),
        );

        assert!(matched);
        assert_eq!(f.video(1).as_deref(), Some("videokept01"));
    }
}

#[tokio::test]
async fn the_queue_does_not_overwrite_or_give_up_a_song_matched_during_its_search() {
    for reply in [search_reply(&["videosong01"]), search_reply(&[])] {
        let f = fixture(1);
        f.tokens();
        f.metadata(None);
        let answer = f.youtube_http.hold();

        tokio::join!(
            f.matcher.run(),
            matched_meanwhile(&f, &f.youtube_http, answer, reply),
        );

        assert_eq!(f.video(1).as_deref(), Some("videokept01"));
        assert!(!given_up(&f, 1));
    }
}

#[tokio::test]
async fn the_queue_does_not_overwrite_with_an_isrc_hit_a_song_matched_during_the_search() {
    let f = fixture(1);
    f.tokens();
    f.metadata(Some(ISRC));
    let answer = f.youtube_http.hold();
    let reply = search_reply(&["videoisrc01"]);

    tokio::join!(
        f.matcher.run(),
        matched_meanwhile(&f, &f.youtube_http, answer, reply),
    );

    assert_eq!(f.video(1).as_deref(), Some("videokept01"));
}

#[tokio::test]
async fn the_queue_does_not_pass_over_a_song_matched_during_its_last_failing_try() {
    let f = fixture(1);
    f.tokens();
    f.metadata(None);
    let id = imported(1).sources.remove(0).id;
    for _ in 1..MAX_SONG_TRIES {
        f.library.count_failed_match(&id).unwrap();
    }
    let answer = f.youtube_http.hold();

    tokio::join!(
        f.matcher.run(),
        matched_meanwhile(&f, &f.youtube_http, answer, ok("<html></html>")),
    );

    assert_eq!(f.video(1).as_deref(), Some("videokept01"));
    assert!(!given_up(&f, 1));
}

#[tokio::test]
async fn a_soundcloud_hit_does_not_overwrite_a_match_kept_during_its_search() {
    let f = with_soundcloud(1);
    f.library
        .give_up_matching(&imported(1).sources[0].id)
        .unwrap();
    let answer = f.soundcloud_http.hold();
    let song = soundcloud_fake::search_track(42, "Paper Lanterns");
    let reply = ok(soundcloud_fake::search_reply(vec![song]));

    tokio::join!(
        f.matcher.run(),
        matched_meanwhile(&f, &f.soundcloud_http, answer, reply),
    );

    assert_eq!(f.video(1).as_deref(), Some("videokept01"));
}

/// Idle: `run` returns, so there is no loop left to wake.
#[tokio::test]
async fn with_nothing_to_match_no_timer_is_set() {
    let f = fixture(0);

    f.matcher.run().await;

    assert_eq!((f.spotify_http.sent(), f.youtube_http.sent()), (0, 0));
    assert!(f.clock.slept().is_empty(), "{:?}", f.clock.slept());
    assert_eq!(f.state(), MatchState::Idle);
}

#[tokio::test]
async fn songs_are_matched_one_by_one_with_a_pause_and_progress() {
    let f = fixture(3);
    f.tokens();
    for video in ["videosong01", "videosong02", "videosong03"] {
        f.metadata(None);
        f.found(video);
    }

    f.matcher.run().await;

    assert_eq!(f.video(3).as_deref(), Some("videosong03"));
    let heard = f.heard.lock().unwrap();
    let progress: Vec<(usize, usize)> = heard
        .iter()
        .map(|status| (status.matched, status.total))
        .collect();
    for step in [(0, 3), (1, 3), (2, 3), (3, 3)] {
        assert!(progress.contains(&step), "{progress:?}");
    }
    assert!(
        heard
            .windows(2)
            .all(|two| two[0].revision < two[1].revision)
    );
    assert_eq!(heard.last().unwrap().state, MatchState::Done);
    // Each search is followed by a wait.
    let pauses = f
        .clock
        .slept()
        .iter()
        .filter(|&&slept| slept >= Duration::from_secs(2))
        .count();
    assert!(pauses >= 3, "{:?}", f.clock.slept());
}

#[tokio::test]
async fn a_song_nothing_matches_is_given_up_and_not_searched_again() {
    let f = fixture(1);
    f.tokens();
    f.metadata(None);
    f.songs(&[("videoother1", "Harbor Night", "Nils Harbor")]);

    f.matcher.run().await;
    f.matcher.run().await;

    assert_eq!(f.video(1), None);
    assert_eq!(f.youtube_http.sent(), 1);
    let status = f.matcher.status();
    assert_eq!(
        (status.state, status.matched, status.total),
        (MatchState::Done, 0, 1)
    );
}

#[tokio::test]
async fn nothing_is_sent_while_youtube_music_is_signed_out_and_a_login_goes_on() {
    let f = signed_out(1);

    f.matcher.run().await;

    let MatchState::Waiting { message } = f.state() else {
        panic!("{:?}", f.state());
    };
    assert!(message.contains("YouTube Music"), "{message}");
    assert_eq!((f.spotify_http.sent(), f.youtube_http.sent()), (0, 0));
    assert!(!f.matcher.youtube_changed());

    f.sign_in();
    f.tokens();
    f.metadata(None);
    f.found("videosong01");
    assert!(f.matcher.youtube_changed());
    f.matcher.run().await;

    assert_eq!(f.state(), MatchState::Done);
}

#[tokio::test]
async fn a_429_is_waited_out_and_the_isrc_is_not_asked_for_again() {
    let f = fixture(1);
    f.tokens();
    f.metadata(Some(ISRC));
    f.youtube_http.answer(Ok(Response {
        status: 429,
        retry_after: Some("120".to_owned()),
        ..Response::default()
    }));
    f.found("videosong01");

    f.matcher.run().await;

    assert_eq!(f.video(1).as_deref(), Some("videosong01"));
    assert_eq!(f.spotify_http.sent(), 5);
    assert_eq!(f.youtube_http.sent(), 2);
    assert!(f.clock.slept().iter().sum::<Duration>() >= Duration::from_secs(120));
    let heard = f.heard.lock().unwrap();
    assert!(
        heard
            .iter()
            .any(|status| matches!(status.state, MatchState::CoolingDown { .. }))
    );
}

#[tokio::test]
async fn an_isrc_search_that_missed_is_not_repeated_after_a_cool_down() {
    let f = fixture(1);
    f.tokens();
    f.metadata(Some(ISRC));
    f.songs(&[]);
    f.youtube_http.answer(status(429));
    f.found("videosong01");

    f.matcher.run().await;

    assert_eq!(f.queries(), [ISRC, TEXT, TEXT]);
    assert_eq!(f.video(1).as_deref(), Some("videosong01"));
}

#[tokio::test]
async fn a_failure_stops_matching_until_the_user_resumes() {
    let f = fixture(1);
    f.tokens();
    f.metadata(None);
    f.youtube_http.answer(status(500));

    f.matcher.run().await;
    f.matcher.run().await;

    assert!(matches!(f.state(), MatchState::Waiting { .. }));
    assert_eq!(f.youtube_http.sent(), 1);
    assert!(!f.matcher.youtube_changed());
    f.found("videosong01");
    f.matcher.resume();
    f.matcher.run().await;
    assert_eq!(f.video(1).as_deref(), Some("videosong01"));
    // Nothing was given up on the way.
    assert_eq!(f.state(), MatchState::Done);
}

#[tokio::test]
async fn repeated_failures_pause_youtube_music_and_matching_with_it() {
    let f = fixture(2);
    f.tokens();
    f.metadata(None);
    for _ in 0..3 {
        f.youtube_http.answer(status(500));
        f.matcher.resume();
        f.matcher.run().await;
    }
    f.matcher.resume();
    f.matcher.run().await;

    assert_eq!(f.youtube_http.sent(), 3);
    assert!(matches!(f.state(), MatchState::Waiting { .. }));
    // Resuming YouTube Music lets matching go on by itself.
    f.youtube.resume();
    f.metadata(None);
    f.found("videosong02");
    assert!(f.matcher.youtube_changed());
    f.matcher.run().await;
    assert_eq!(f.state(), MatchState::Done);
}

#[tokio::test]
async fn an_expired_spotify_sign_in_waits_and_a_cancel_matches_by_title() {
    let f = fixture(1);
    f.tokens();
    // Refused, and refused again with the new tokens that asks for.
    f.spotify_http.answer(status(401));
    for body in spotify_fake::token_flow(NOW).into_iter().skip(1) {
        f.spotify_http.answer(ok(body));
    }
    f.spotify_http.answer(status(401));

    f.matcher.run().await;

    let MatchState::Waiting { message } = f.state() else {
        panic!("{:?}", f.state());
    };
    assert!(message.contains("Spotify"), "{message}");
    assert_eq!(f.youtube_http.sent(), 0);

    f.spotify.cancel().unwrap();
    f.found("videosong01");
    f.matcher.resume();
    f.matcher.run().await;

    assert_eq!(f.queries(), [TEXT]);
    assert_eq!(f.state(), MatchState::Done);
}

#[tokio::test]
async fn unused_isrc_hits_compete_with_the_title_search() {
    let f = fixture(1);
    f.tokens();
    f.metadata(Some(ISRC));
    // Two hits, so neither wins outright.
    f.songs(&[
        ("videoisrc01", "Paper Lanterns", "Ada Brook"),
        ("videoisrc02", "Paper Lanterns", "Ada Brook"),
    ]);
    f.songs(&[("videoother1", "Harbor Night", "Nils Harbor")]);

    f.matcher.run().await;

    assert_eq!(f.video(1).as_deref(), Some("videoisrc01"));
}

#[tokio::test]
async fn an_isrc_miss_is_not_searched_again_after_a_restart() {
    let f = fixture(1);
    f.tokens();
    f.metadata(Some(ISRC));
    f.songs(&[]);
    f.youtube_http.answer(status(500));
    f.matcher.run().await;

    f.found("videosong01");
    let again = f.restarted_matcher();
    again.run().await;

    assert_eq!(f.queries(), [ISRC, TEXT, TEXT]);
    assert_eq!(f.video(1).as_deref(), Some("videosong01"));
}

#[tokio::test]
async fn a_song_whose_search_keeps_failing_is_passed_over() {
    let f = fixture(2);
    f.tokens();
    f.metadata(None);
    for _ in 0..3 {
        f.youtube_http.answer(status(500));
        f.matcher.user_resumes();
        f.matcher.run().await;
    }
    // The third failure also paused YouTube Music.
    let MatchState::Waiting { message } = f.state() else {
        panic!("{:?}", f.state());
    };
    assert!(message.contains("YouTube Music"), "{message}");

    f.youtube.resume();
    f.metadata(None);
    f.found("videosong02");
    assert!(f.matcher.youtube_changed());
    f.matcher.run().await;

    assert_eq!(f.youtube_http.sent(), 4);
    assert_eq!(
        (f.video(1), f.video(2).as_deref()),
        (None, Some("videosong02"))
    );
    assert_eq!(f.state(), MatchState::Done);
    // Nothing is left to look up, so the sign-in goes.
    assert!(!f.spotify.status().sign_in_kept);
}

#[tokio::test]
async fn a_song_whose_lookup_keeps_failing_is_passed_over() {
    let f = fixture(2);
    for _ in 0..3 {
        f.tokens();
        f.spotify_http.answer(status(500));
        f.matcher.user_resumes();
        f.matcher.run().await;
    }
    // A resume left the count of the gate that was not paused alone, so the
    // third failure paused it.
    let MatchState::Waiting { message } = f.state() else {
        panic!("{:?}", f.state());
    };
    assert!(message.contains("Spotify"), "{message}");
    assert_eq!((f.spotify_http.sent(), f.youtube_http.sent()), (15, 0));

    f.tokens();
    f.metadata(None);
    f.found("videosong02");
    f.matcher.user_resumes();
    f.matcher.run().await;

    assert_eq!(
        (f.video(1), f.video(2).as_deref()),
        (None, Some("videosong02"))
    );
    assert_eq!(f.state(), MatchState::Done);
}

#[tokio::test]
async fn a_song_is_not_passed_over_for_being_offline() {
    let f = fixture(1);
    f.tokens();
    f.metadata(None);
    for _ in 0..4 {
        f.youtube_http.answer(Err(TransportError::Connect));
        f.matcher.user_resumes();
        f.matcher.run().await;
    }

    f.found("videosong01");
    f.matcher.user_resumes();
    f.matcher.run().await;

    assert_eq!(f.video(1).as_deref(), Some("videosong01"));
}

#[tokio::test]
async fn forgetting_the_spotify_sign_in_ends_the_wait_for_its_cool_down() {
    let f = fixture(1);
    f.tokens();
    f.spotify_http.answer(Ok(Response {
        status: 429,
        retry_after: Some("600".to_owned()),
        ..Response::default()
    }));
    f.found("videosong01");
    let spotify = Arc::clone(&f.spotify);
    let matcher = Matcher::new(
        Arc::clone(&f.library),
        Arc::clone(&f.spotify),
        Arc::clone(&f.youtube),
        Arc::clone(&f.soundcloud),
        f.clock.clone(),
        move |status| {
            if matches!(status.state, MatchState::CoolingDown { .. }) {
                spotify.cancel().unwrap();
            }
        },
    );

    matcher.run().await;

    assert_eq!(f.video(1).as_deref(), Some("videosong01"));
    let waited = f.clock.slept().iter().sum::<Duration>();
    assert!(waited < Duration::from_secs(60), "{waited:?}");
}

#[tokio::test]
async fn songs_that_arrive_while_matching_waits_are_counted() {
    let f = signed_out(1);
    f.matcher.run().await;
    let import = f.library.begin_spotify_import().unwrap();
    f.library
        .store_spotify_page(&[(0, imported(1)), (1, imported(2))], import)
        .unwrap();

    f.matcher.run().await;

    let heard = f.heard.lock().unwrap().last().cloned().unwrap();
    assert_eq!(heard.total, 2);
    assert!(matches!(heard.state, MatchState::Waiting { .. }));
}

#[tokio::test]
async fn a_long_cool_down_is_announced_once() {
    let f = fixture(1);
    f.tokens();
    f.metadata(None);
    f.youtube_http.answer(Ok(Response {
        status: 429,
        retry_after: Some("600".to_owned()),
        ..Response::default()
    }));
    f.found("videosong01");

    f.matcher.run().await;

    let heard = f.heard.lock().unwrap();
    let cooling = heard
        .iter()
        .filter(|status| matches!(status.state, MatchState::CoolingDown { .. }))
        .count();
    assert_eq!(cooling, 1);
    assert_eq!(f.youtube_http.sent(), 2);
}

/// YouTube Music has only another song for the one imported.
fn nothing_on_youtube(f: &Fixture) {
    f.tokens();
    f.metadata(None);
    f.songs(&[("videoother1", "Harbor Night", "Nils Harbor")]);
}

/// A SoundCloud search reply with song 42, `off_ms` longer than the imported.
fn on_soundcloud(f: &Fixture, off_ms: u32) {
    let mut song = soundcloud_fake::search_track(42, "Paper Lanterns");
    song["full_duration"] = (200_000 + off_ms).into();
    let body = soundcloud_fake::search_reply(vec![song]);
    f.soundcloud_http.answer(ok(body));
}

fn review(f: &Fixture) -> Vec<(bool, Option<String>)> {
    let limits = crate::matching::review_limits(&crate::matching::WEIGHTS);
    let slice = f.library.review_slice(limits, 0, 10).unwrap();
    slice
        .tracks
        .into_iter()
        .map(|row| {
            let id = row.candidate.map(|candidate| candidate.video);
            (row.track.unmatched, id)
        })
        .collect()
}

#[tokio::test]
async fn an_unmatched_song_takes_a_good_soundcloud_hit() {
    let f = with_soundcloud(1);
    nothing_on_youtube(&f);
    on_soundcloud(&f, 0);

    f.matcher.run().await;

    let found = f.matched(1).expect("a match");
    assert_eq!(
        (found.to.kind, found.to.id.as_str()),
        (SourceKind::SoundCloud, "42")
    );
    assert_eq!(review(&f), []);
    assert_eq!(f.soundcloud_http.sent(), 1);
    let status = f.matcher.status();
    assert_eq!((status.state, status.matched), (MatchState::Done, 1));
}

#[tokio::test]
async fn a_soundcloud_hit_more_than_3_s_off_is_queued_for_review() {
    let f = with_soundcloud(1);
    nothing_on_youtube(&f);
    on_soundcloud(&f, 5_000);

    f.matcher.run().await;

    assert_eq!(f.video(1).as_deref(), Some("42"));
    assert_eq!(review(&f), [(false, Some("42".to_owned()))]);
}

#[tokio::test]
async fn soundcloud_is_not_asked_for_a_song_youtube_music_has() {
    let f = with_soundcloud(1);
    f.tokens();
    f.metadata(None);
    f.found("videosong01");

    f.matcher.run().await;

    assert_eq!(f.soundcloud_http.sent(), 0);
}

#[tokio::test]
async fn a_song_given_up_earlier_gets_one_soundcloud_search() {
    let f = with_soundcloud(1);
    f.library
        .give_up_matching(&imported(1).sources[0].id)
        .unwrap();
    f.soundcloud_http
        .answer(ok(soundcloud_fake::search_reply(vec![])));

    f.matcher.run().await;
    f.restarted_matcher().run().await;

    assert_eq!(f.soundcloud_http.sent(), 1);
    assert_eq!(f.youtube_http.sent(), 0);
    assert_eq!(review(&f), [(true, None)]);
    assert!(!f.matcher.soundcloud_changed());
}

#[tokio::test]
async fn without_a_soundcloud_account_the_search_waits_for_a_login() {
    let f = fixture(1);
    nothing_on_youtube(&f);

    f.matcher.run().await;

    assert_eq!(f.soundcloud_http.sent(), 0);
    assert_eq!(f.state(), MatchState::Done);
    assert!(!f.matcher.soundcloud_changed());

    let attempt = f.soundcloud.begin_login();
    let session = soundcloud_fake::session(soundcloud_fake::TOKEN);
    assert!(f.soundcloud.complete_login(attempt, &session).unwrap());

    assert!(f.matcher.soundcloud_changed());
}

#[tokio::test]
async fn a_soundcloud_hit_that_cannot_be_played_is_not_taken() {
    let f = with_soundcloud(1);
    nothing_on_youtube(&f);
    let mut blocked = soundcloud_fake::search_track(42, "Paper Lanterns");
    blocked["policy"] = "BLOCK".into();
    f.soundcloud_http
        .answer(ok(soundcloud_fake::search_reply(vec![blocked])));

    f.matcher.run().await;

    assert_eq!(f.video(1), None);
    assert_eq!(review(&f), [(true, None)]);
}

#[tokio::test]
async fn a_failing_soundcloud_search_lets_youtube_go_on_and_ends_after_three_tries() {
    let f = with_soundcloud(2);
    nothing_on_youtube(&f);
    f.soundcloud_http.answer(status(500));
    f.metadata(None);
    f.found("videosong02");

    f.matcher.run().await;

    assert_eq!(f.video(2).as_deref(), Some("videosong02"));
    assert_eq!(f.soundcloud_http.sent(), 1);
    assert!(matches!(f.state(), MatchState::Waiting { .. }));
    assert!(!f.matcher.soundcloud_changed());

    for _ in 0..3 {
        f.soundcloud_http.answer(status(500));
        f.soundcloud.resume();
        f.matcher.resume();
        f.matcher.run().await;
    }

    assert_eq!(f.soundcloud_http.sent(), 3);
    assert_eq!(f.state(), MatchState::Done);
}

/// Runs the SoundCloud search more often than a song may fail, and gives what
/// matching says it waits for.
async fn tried_too_often(f: &Fixture, mut answer: impl FnMut()) -> MatchState {
    nothing_on_youtube(f);
    for _ in 0..=MAX_SONG_TRIES {
        answer();
        f.soundcloud.resume();
        f.matcher.resume();
        f.matcher.run().await;
        assert_eq!(f.library.next_to_match().unwrap(), None);
        assert!(f.library.next_soundcloud_search().unwrap().is_some());
    }
    f.state()
}

fn waits(message: &str) -> MatchState {
    MatchState::Waiting {
        message: message.to_owned(),
    }
}

/// SoundCloud answers properly again: the song is still searched, and matched.
/// `unread` says that the web player's id has to be looked up first.
async fn is_matched_after_all(f: &Fixture, unread: bool) {
    if unread {
        for reply in soundcloud_fake::web_player() {
            f.soundcloud_http.answer(Ok(reply));
        }
    }
    on_soundcloud(f, 0);
    f.soundcloud.resume();
    f.matcher.resume();

    f.matcher.run().await;

    assert_eq!(f.video(1).as_deref(), Some("42"));
    assert_eq!(f.state(), MatchState::Done);
}

/// As [`with_soundcloud`], with the web player's id still to be looked up.
fn without_client_id() -> (Fixture, MemoryStore) {
    let mut f = fixture(1);
    let (soundcloud, store) =
        soundcloud_fake::without_client_id(&f._dir, &f.clock, f.soundcloud_http.clone());
    f.soundcloud = soundcloud;
    f.matcher = f.restarted_matcher();
    (f, store)
}

#[tokio::test]
async fn a_missing_client_id_does_not_count_against_the_song() {
    // No script on the home page, a failing home page, a script without an id.
    for replies in [
        vec![ok("<html></html>")],
        vec![status(500)],
        vec![
            Ok(soundcloud_fake::web_player()[0].clone()),
            ok("nothing here"),
        ],
    ] {
        let (f, _) = without_client_id();

        let state = tried_too_often(&f, || {
            for reply in replies.clone() {
                f.soundcloud_http.answer(reply);
            }
        })
        .await;

        assert_eq!(state, waits(SOUNDCLOUD_NO_CLIENT_ID), "{replies:?}");
        is_matched_after_all(&f, true).await;
    }
}

#[tokio::test]
async fn a_client_id_that_cannot_be_renewed_does_not_count_against_the_song() {
    let f = with_soundcloud(1);

    // The search is refused, and then the web player cannot be read.
    let state = tried_too_often(&f, || {
        f.soundcloud_http.answer(status(401));
        f.soundcloud_http.answer(status(500));
    })
    .await;

    assert_eq!(state, waits(SOUNDCLOUD_NO_CLIENT_ID));
    // The old id is still stored.
    is_matched_after_all(&f, false).await;
}

#[tokio::test]
async fn an_unsaved_session_does_not_count_against_the_song() {
    let (f, store) = without_client_id();
    *store.changes_left.lock().unwrap() = Some(0);

    let state = tried_too_often(&f, || {
        for reply in soundcloud_fake::web_player() {
            f.soundcloud_http.answer(Ok(reply));
        }
    })
    .await;

    assert_eq!(state, waits(SOUNDCLOUD_UNSAVED));
    *store.changes_left.lock().unwrap() = None;
    is_matched_after_all(&f, true).await;
}

#[tokio::test]
async fn a_search_reply_that_cannot_be_read_ends_the_search_after_three_tries() {
    let f = with_soundcloud(1);
    nothing_on_youtube(&f);

    for _ in 0..MAX_SONG_TRIES {
        f.soundcloud_http.answer(ok("<html></html>"));
        f.soundcloud.resume();
        f.matcher.resume();
        f.matcher.run().await;
    }

    assert_eq!(f.library.next_soundcloud_search().unwrap(), None);
    assert_eq!(f.state(), MatchState::Done);
}

#[tokio::test]
async fn a_soundcloud_cool_down_does_not_stop_matching() {
    let f = with_soundcloud(2);
    nothing_on_youtube(&f);
    f.soundcloud_http.answer(Ok(Response {
        status: 429,
        retry_after: Some("600".to_owned()),
        ..Response::default()
    }));
    f.metadata(None);
    f.found("videosong02");

    f.matcher.run().await;

    assert_eq!(f.video(2).as_deref(), Some("videosong02"));
    assert_eq!(f.soundcloud_http.sent(), 1);
    assert_eq!(f.state(), MatchState::Done);
}

const SLOWED_DOWN: &str = "the music services asked Lumen to slow down 3 times";

#[tokio::test]
async fn the_third_cool_down_of_a_run_stops_matching_until_the_user_resumes() {
    let f = fixture(1);
    f.tokens();
    f.metadata(None);
    for _ in 0..3 {
        f.youtube_http.answer(status(429));
    }

    f.matcher.run().await;

    assert_eq!(f.state(), waits(SLOWED_DOWN));
    // Nothing that happens by itself starts it again, and nothing is held.
    f.matcher.run().await;
    assert!(!f.matcher.youtube_changed());
    assert!(!f.matcher.soundcloud_changed());
    assert_eq!(f.youtube_http.sent(), 3);
    assert!(f.matcher.turn.try_lock().is_ok());

    f.found("videosong01");
    f.matcher.resume();
    f.matcher.run().await;

    assert_eq!(f.video(1).as_deref(), Some("videosong01"));
    assert_eq!(f.state(), MatchState::Done);
}

#[tokio::test]
async fn a_song_the_user_picks_is_searched_while_matching_is_stopped() {
    let f = fixture(1);
    f.tokens();
    f.metadata(None);
    for _ in 0..3 {
        f.youtube_http.answer(status(429));
    }
    f.matcher.run().await;
    assert_eq!(f.state(), waits(SLOWED_DOWN));
    f.clock.advance(Duration::from_secs(3_600));
    f.found("videosong01");

    assert!(f.matcher.match_now(id(1), || true).await);

    assert_eq!(f.video(1).as_deref(), Some("videosong01"));
}

#[tokio::test]
async fn a_run_that_gets_to_its_end_leaves_the_next_one_its_own_cool_downs() {
    let f = fixture(1);
    f.tokens();
    f.metadata(None);
    let limited_twice = |video: &str| {
        f.youtube_http.answer(status(429));
        f.youtube_http.answer(status(429));
        f.found(video);
    };
    limited_twice("videosong01");
    f.matcher.run().await;
    assert_eq!(f.state(), MatchState::Done);
    let import = f.library.begin_spotify_import().unwrap();
    f.library
        .store_spotify_page(&[(0, imported(1)), (1, imported(2))], import)
        .unwrap();
    limited_twice("videosong02");

    f.matcher.run().await;

    assert_eq!(f.video(2).as_deref(), Some("videosong02"));
    assert_eq!(f.state(), MatchState::Done);
}

#[tokio::test]
async fn resuming_youtube_music_starts_the_count_again() {
    let f = fixture(1);
    f.tokens();
    f.metadata(None);
    f.youtube_http.answer(status(429));
    f.youtube_http.answer(status(429));
    // A bot check, which pauses YouTube Music and starts a cool-down.
    f.youtube_http.answer(ok("please solve the CAPTCHA"));
    f.matcher.run().await;
    assert!(matches!(f.state(), MatchState::Waiting { .. }));
    f.youtube.resume();
    f.clock.advance(Duration::from_secs(3_600));
    assert!(f.matcher.youtube_changed());
    f.youtube_http.answer(status(429));
    f.found("videosong01");

    f.matcher.run().await;

    assert_eq!(f.video(1).as_deref(), Some("videosong01"));
}

#[tokio::test]
async fn soundcloud_cool_downs_stop_matching_rather_than_start_it_over_and_over() {
    let f = with_soundcloud(1);
    nothing_on_youtube(&f);
    for _ in 0..4 {
        f.soundcloud_http.answer(status(429));
    }
    f.matcher.run().await;

    // As the app does: a run whenever SoundCloud can be asked again, and one
    // more may follow while it still cools down.
    for _ in 0..5 {
        f.matcher.run().await;
        f.clock.advance(Duration::from_secs(3_600));
        if f.matcher.soundcloud_changed() {
            f.matcher.run().await;
        }
    }

    assert_eq!(f.soundcloud_http.sent(), 3);
    assert_eq!(f.state(), waits(SLOWED_DOWN));
}

#[test]
fn the_status_has_the_shape_the_ui_expects() {
    let status = MatchStatus {
        revision: 3,
        state: MatchState::CoolingDown { until_ms: 5 },
        matched: 312,
        total: 2_000,
    };

    assert_eq!(
        serde_json::to_value(status).unwrap(),
        serde_json::json!({
            "revision": 3, "state": "coolingDown", "untilMs": 5,
            "matched": 312, "total": 2000
        })
    );
}

#[tokio::test]
async fn youtube_music_coming_back_keeps_a_held_soundcloud_search_held() {
    let f = with_soundcloud(1);
    nothing_on_youtube(&f);
    f.soundcloud_http.answer(status(500));
    f.matcher.run().await;
    assert!(!f.matcher.soundcloud_changed());

    f.matcher.lock().blocked = Some(Block::YouTube);
    assert!(f.matcher.youtube_changed());

    // Only Resume matching asks SoundCloud again.
    assert!(!f.matcher.soundcloud_changed());
}

#[tokio::test]
async fn matching_many_songs_reads_the_whole_library_once_per_batch_not_per_song() {
    const SONGS: u32 = 2_000;
    let f = fixture(SONGS);
    // Without a Spotify sign-in there is nothing to look up first.
    f.spotify.cancel().unwrap();
    for n in 1..=SONGS {
        if n % 2 == 0 {
            f.found(&format!("video{n:06}"));
        } else {
            f.songs(&[("videoother1", "Harbor Night", "Nils Harbor")]);
        }
    }
    let before = f.library.scans();

    f.matcher.run().await;

    let scans = f.library.scans() - before;
    assert_eq!(f.youtube_http.sent(), SONGS as usize);
    let last = f.heard.lock().unwrap().last().cloned().unwrap();
    assert_eq!(last.state, MatchState::Done);
    assert_eq!((last.matched, last.total), (1_000, 2_000));
    // Fifty songs to a batch: one read of the queue and one count for each.
    assert!(scans <= 3 * (SONGS as usize / 50), "{scans} scans");
}

#[tokio::test]
async fn a_song_liked_while_a_batch_is_worked_on_is_matched_next() {
    let f = fixture(3);
    f.spotify.cancel().unwrap();
    let held = f.youtube_http.hold();
    f.found("videosong04");
    f.found("videosong02");
    f.found("videosong03");
    let arrive = async {
        while f.youtube_http.sent() < 1 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        // A newer import's songs come before what is left of the older one.
        let import = f.library.begin_spotify_import().unwrap();
        let finished = crate::library::SpotifyImport {
            finished: true,
            ..import
        };
        f.library
            .store_spotify_page(&[(0, imported(4))], finished)
            .unwrap();
        held.send(ok(song_reply::reply(vec![song_reply::row(
            "videosong01",
            "Paper Lanterns",
            "Ada Brook",
        )])))
        .unwrap();
    };

    tokio::join!(f.matcher.run(), arrive);

    assert_eq!(f.video(1).as_deref(), Some("videosong01"));
    assert_eq!(f.video(4).as_deref(), Some("videosong04"));
    assert_eq!(f.video(2).as_deref(), Some("videosong02"));
    assert_eq!(f.video(3).as_deref(), Some("videosong03"));
}

/// The library ids of the songs matching said it found a match for.
fn told(f: &mut Fixture) -> Arc<Mutex<Vec<Uuid>>> {
    let told = Arc::<Mutex<Vec<Uuid>>>::default();
    let sink = Arc::clone(&told);
    let matcher = f.restarted_matcher();
    f.matcher = matcher.telling_matches(move |track| sink.lock().unwrap().push(track));
    told
}

#[tokio::test]
async fn songs_coming_up_are_matched_first_with_the_same_requests_and_pauses() {
    let mut runs = Vec::new();
    for first in [vec![], vec![id(3), id(4)]] {
        let mut f = fixture(4);
        let told = told(&mut f);
        f.tokens();
        for video in ["videosong01", "videosong02", "videosong03", "videosong04"] {
            f.metadata(None);
            f.found(video);
        }
        f.matcher.match_first(&first);

        f.matcher.run().await;

        let order = told.lock().unwrap().clone();
        let sent = (f.spotify_http.sent(), f.youtube_http.sent());
        runs.push((order, sent, f.clock.slept()));
    }

    let [plain, preferred] = runs.try_into().unwrap();
    assert_eq!(plain.0, [id(1), id(2), id(3), id(4)]);
    assert_eq!(preferred.0, [id(3), id(4), id(1), id(2)]);
    assert_eq!((preferred.1, preferred.2), (plain.1, plain.2));
}

#[tokio::test]
async fn a_song_coming_up_that_matching_would_not_reach_is_not_asked_about() {
    let f = fixture(0);
    // In the Queue, but neither liked nor in a playlist.
    f.library.keep(&imported(7)).unwrap();
    f.matcher.match_first(&[id(7), id(8)]);

    f.matcher.run().await;

    assert_eq!((f.spotify_http.sent(), f.youtube_http.sent()), (0, 0));
}

#[tokio::test]
async fn a_song_coming_up_goes_to_soundcloud_before_the_others_are_searched() {
    let mut f = with_soundcloud(2);
    let told = told(&mut f);
    f.library
        .give_up_matching(&imported(2).sources[0].id)
        .unwrap();
    let hit = soundcloud_fake::search_track(42, "Paper Lanterns");
    f.soundcloud_http
        .answer(ok(soundcloud_fake::search_reply(vec![hit])));
    f.tokens();
    f.metadata(None);
    f.found("videosong01");
    f.matcher.match_first(&[id(2)]);

    f.matcher.run().await;

    assert_eq!(*told.lock().unwrap(), [id(2), id(1)]);
}

#[tokio::test]
async fn a_song_that_steps_in_does_not_lose_another_songs_isrc_hits() {
    let f = fixture(2);
    f.tokens();
    f.metadata(Some(ISRC));
    f.songs(&[
        ("videoisrc01", "Paper Lanterns", "Ada Brook"),
        ("videoisrc02", "Paper Lanterns", "Ada Brook"),
    ]);
    f.youtube_http.answer(status(500));
    f.matcher.run().await;

    f.matcher.match_first(&[id(2)]);
    f.matcher.resume();
    f.metadata(None);
    f.found("videosong02");
    f.songs(&[("videoother1", "Harbor Night", "Nils Harbor")]);
    f.matcher.run().await;

    assert_eq!(f.video(2).as_deref(), Some("videosong02"));
    assert_eq!(f.video(1).as_deref(), Some("videoisrc01"));
}

/// The library id of the imported song `n`.
fn id(n: u32) -> Uuid {
    Uuid::from_u128(u128::from(n))
}

/// The first minute after a start.
mod launch {
    use tokio::time::{Instant, sleep};

    use super::*;
    use crate::sources::launch::LAUNCH_WAIT;

    const SECOND: Duration = Duration::from_secs(1);

    /// As the app starts it.
    fn launched(mut f: Fixture) -> Fixture {
        f.matcher = f.restarted_matcher().waiting_after_launch();
        f
    }

    /// The replies that match the one song.
    fn one_match(f: &Fixture) {
        f.tokens();
        f.metadata(None);
        f.found("videosong01");
    }

    fn nothing_sent(f: &Fixture) {
        let sent = [&f.spotify_http, &f.youtube_http, &f.soundcloud_http];
        assert_eq!(sent.map(FakeTransport::sent), [0, 0, 0]);
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_is_sent_for_the_first_minute() {
        let f = launched(fixture(1));
        one_match(&f);
        let started = Instant::now();

        tokio::join!(f.matcher.run(), async {
            sleep(LAUNCH_WAIT - SECOND).await;
            nothing_sent(&f);
            // The counts are all that is said: nothing is being matched.
            assert_eq!(f.state(), MatchState::Idle);
        });

        assert_eq!(started.elapsed(), LAUNCH_WAIT);
        assert_eq!(f.video(1).as_deref(), Some("videosong01"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_song_the_user_picks_is_searched_at_once_and_not_again() {
        let f = launched(fixture(1));
        f.found("videosong01");
        f.tokens();

        tokio::join!(f.matcher.run(), async {
            sleep(10 * SECOND).await;
            assert!(f.matcher.match_now(id(1), || true).await);
            assert_eq!(f.youtube_http.sent(), 1);
        });

        assert_eq!(f.youtube_http.sent(), 1);
        assert_eq!(f.spotify_http.sent(), 0);
        assert_eq!(f.state(), MatchState::Done);
    }

    #[tokio::test(start_paused = true)]
    async fn resume_matching_or_something_the_user_started_goes_on_at_once() {
        for button in [true, false] {
            let f = launched(fixture(1));
            one_match(&f);
            let started = Instant::now();

            tokio::join!(f.matcher.run(), async {
                sleep(10 * SECOND).await;
                if button {
                    f.matcher.user_resumes();
                } else {
                    f.matcher.end_launch_wait();
                }
            });

            assert_eq!(started.elapsed(), 10 * SECOND, "button {button}");
            assert_eq!(f.video(1).as_deref(), Some("videosong01"));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn what_needs_a_sign_in_is_said_at_once_and_the_sign_in_goes_on_at_once() {
        let f = launched(signed_out(1));
        let started = Instant::now();
        f.matcher.run().await;
        assert_eq!(started.elapsed(), Duration::ZERO);
        assert_eq!(f.state(), waits(SIGN_IN));

        sleep(10 * SECOND).await;
        one_match(&f);
        f.sign_in();
        assert!(f.matcher.youtube_changed());
        f.matcher.run().await;

        assert_eq!(started.elapsed(), 10 * SECOND);
        assert_eq!(f.video(1).as_deref(), Some("videosong01"));
    }

    #[tokio::test(start_paused = true)]
    async fn what_goes_on_without_a_forgotten_spotify_sign_in_still_waits() {
        let f = launched(fixture(1));
        f.found("videosong01");
        let started = Instant::now();

        tokio::join!(f.matcher.run(), async {
            sleep(10 * SECOND).await;
            f.spotify.cancel().unwrap();
            f.matcher.resume();
            sleep(LAUNCH_WAIT - 11 * SECOND).await;
            nothing_sent(&f);
        });

        assert_eq!(started.elapsed(), LAUNCH_WAIT);
        assert_eq!(f.video(1).as_deref(), Some("videosong01"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_soundcloud_search_waits_too_also_without_youtube_music() {
        let f = with_soundcloud(1);
        f.library
            .give_up_matching(&imported(1).sources[0].id)
            .unwrap();
        f.youtube.account().disconnect(|_| {}).unwrap();
        f.soundcloud_http
            .answer(ok(soundcloud_fake::search_reply(vec![])));
        let f = launched(f);

        tokio::join!(f.matcher.run(), async {
            sleep(LAUNCH_WAIT - SECOND).await;
            nothing_sent(&f);
        });

        assert_eq!(f.soundcloud_http.sent(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn with_nothing_to_match_the_run_ends_at_once() {
        let f = launched(fixture(0));
        let started = Instant::now();

        f.matcher.run().await;

        assert_eq!(started.elapsed(), Duration::ZERO);
        nothing_sent(&f);
    }

    #[tokio::test(start_paused = true)]
    async fn closing_within_the_minute_leaves_the_songs_for_the_next_start_to_wait_for() {
        let f = launched(fixture(1));
        tokio::select! {
            () = f.matcher.run() => unreachable!("closed before it ran"),
            () = sleep(30 * SECOND) => {}
        }
        let f = launched(f);
        one_match(&f);
        let started = Instant::now();

        tokio::join!(f.matcher.run(), async {
            sleep(LAUNCH_WAIT - SECOND).await;
            nothing_sent(&f);
        });

        assert_eq!(started.elapsed(), LAUNCH_WAIT);
        assert_eq!(f.video(1).as_deref(), Some("videosong01"));
    }
}
