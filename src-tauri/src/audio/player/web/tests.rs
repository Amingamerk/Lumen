//! Queued Spotify songs over a fake engine: when they play in Spotify's own web
//! player, and when their match does.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;
use crate::audio::{FakeEngine, FakeTracks};
use crate::catalog::{SourceKind, SourceRef, Track, Unplayable};
use crate::library::{EndReason, PlayId, PlayLog};
use crate::sources::youtube::testing::FakeClock;

const NOW_S: u64 = 1_700_000_000;

struct Silent;

impl Recommender for Silent {
    fn recommend(&self, _: &[Uuid], _: Uuid, _: &[Uuid]) -> Option<Uuid> {
        None
    }
}

/// The library, with a web player that may or may not start a song.
#[derive(Clone)]
struct Library {
    tracks: FakeTracks,
    ready: Arc<AtomicBool>,
    /// Whether the playback account is connected.
    connected: Arc<AtomicBool>,
    /// Whether the user has turned web playback off.
    off: Arc<AtomicBool>,
    /// The songs matching has yet to have its turn with.
    waiting: Arc<Mutex<Vec<Uuid>>>,
    /// The sources their service will not stream.
    barred: Arc<Mutex<Vec<SourceRef>>>,
    /// The reads made of it by the player.
    reads: Arc<AtomicUsize>,
}

fn spotify_id(n: u128) -> String {
    format!("{n:022}")
}

fn web(n: u128) -> Media {
    Media::Spotify {
        track_id: spotify_id(n),
        title: format!("Track {n}"),
    }
}

impl TrackLookup for Library {
    fn track(&self, id: Uuid) -> Option<Track> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.tracks.track(id)
    }

    fn web_media(&self, track: &Track) -> Option<Media> {
        let song = track
            .sources
            .iter()
            .find(|s| s.kind == SourceKind::Spotify)?;
        Some(Media::Spotify {
            track_id: song.id.clone(),
            title: track.title.clone(),
        })
    }

    fn web_ready(&self) -> bool {
        self.ready.load(Ordering::SeqCst)
    }

    fn web_connected(&self) -> bool {
        self.connected.load(Ordering::SeqCst)
    }

    fn web_off(&self) -> bool {
        self.off.load(Ordering::SeqCst)
    }

    fn waiting(&self, id: Uuid) -> bool {
        self.waiting.lock().unwrap().contains(&id)
    }

    fn unplayable(&self, track: &Track) -> Option<Unplayable> {
        let barred = self.barred.lock().unwrap();
        let source = track.playable_source()?;
        barred.contains(source).then_some(Unplayable::Refused)
    }
}

struct Rig {
    player: Player<FakeEngine>,
    engine: FakeEngine,
    library: Library,
}

impl Library {
    /// Track `n` as a Spotify song, matched to the video `v<n>` or not at all.
    fn spotify(&self, n: u128, matched: bool) {
        let mut track = FakeTracks::track(n);
        let spotify = SourceRef {
            kind: SourceKind::Spotify,
            id: spotify_id(n),
        };
        if !matched {
            track.sources.clear();
        }
        track.sources.insert(0, spotify);
        self.tracks.add(track);
    }

    /// The reads made of the library so far.
    fn reads(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }
}

/// A queue of `count` songs, those in `matched` and `unmatched` from Spotify,
/// with a web player that is ready.
fn rig(count: u128, matched: &[u128], unmatched: &[u128]) -> Rig {
    let engine = FakeEngine::default();
    let library = Library {
        tracks: FakeTracks::of(count),
        ready: Arc::new(AtomicBool::new(true)),
        connected: Arc::new(AtomicBool::new(true)),
        off: Arc::default(),
        waiting: Arc::default(),
        barred: Arc::default(),
        reads: Arc::default(),
    };
    for &n in matched {
        library.spotify(n, true);
    }
    for &n in unmatched {
        library.spotify(n, false);
    }
    let mut player =
        Player::new(engine.clone(), Box::new(Silent)).with_clock(FakeClock::at(NOW_S * 1_000));
    player.set_tracks(Box::new(library.clone()));
    Rig {
        player,
        engine,
        library,
    }
}

fn stream(video: &str) -> Media {
    Media::Stream {
        url: format!("https://a.googlevideo.com/{video}"),
        headers: Vec::new(),
        expires_at: Some(NOW_S + 21_600),
    }
}

fn title(state: &PlayerState) -> &str {
    &state.current.as_ref().unwrap().track.title
}

fn changed(event: Option<PlayerEvent>) -> PlayerState {
    match event {
        Some(PlayerEvent::Changed(state)) => *state,
        other => panic!("expected a change, got {other:?}"),
    }
}

impl Rig {
    fn play(&mut self, count: u128, start: usize) -> PlayerState {
        self.player
            .play_list(FakeTracks::ids(count), start)
            .unwrap()
    }

    /// As [`Self::play`], with the song pressed on its Spotify badge.
    fn play_spotify(&mut self, count: u128, start: usize) -> PlayerState {
        let ids = FakeTracks::ids(count);
        let source = Some(SourceKind::Spotify);
        self.player.play_list_from(ids, start, source).unwrap()
    }

    /// The user turns web playback off: the account counts as not there.
    fn switch_off(&self) {
        self.library.off.store(true, Ordering::SeqCst);
        self.library.connected.store(false, Ordering::SeqCst);
        self.ready(false);
    }

    fn ready(&self, ready: bool) {
        self.library.ready.store(ready, Ordering::SeqCst);
    }

    fn event(&mut self, event: EngineEvent) -> PlayerState {
        changed(self.player.on_engine_event(event))
    }

    /// The loaded song opens, `secs` long.
    fn opens(&mut self, secs: u64) -> PlayerState {
        self.engine.fake().duration = Duration::from_secs(secs);
        self.event(EngineEvent::Loaded)
    }

    fn at(&mut self, secs: u64) {
        self.engine.fake().position = Duration::from_secs(secs);
    }

    fn due(&mut self) -> Option<(u32, String)> {
        self.player.due_fetch().map(|f| (f.ticket, f.source.id))
    }

    /// The due fetch resolves.
    fn resolve(&mut self) -> String {
        let (ticket, video) = self.due().expect("a fetch is due");
        self.player
            .finish_fetch(ticket, Ok(stream(&video)))
            .unwrap();
        video
    }

    fn loads(&self) -> Vec<(Media, Duration)> {
        self.engine.fake().loads.clone()
    }

    fn last_load(&self) -> (Media, u64) {
        let (media, start) = self.loads().pop().expect("a load");
        (media, start.as_secs())
    }
}

#[test]
fn a_spotify_only_song_plays_in_the_web_player_and_asks_for_no_stream() {
    let mut rig = rig(1, &[], &[1]);

    let state = rig.play(1, 0);

    assert_eq!(state.status, PlaybackStatus::Loading);
    assert!(!state.current.unwrap().track.unmatched);
    assert_eq!(rig.loads(), [(web(1), Duration::ZERO)]);
    assert!(rig.engine.fake().playing);
    assert_eq!(rig.due(), None);
    assert_eq!(rig.opens(200).status, PlaybackStatus::Playing);
}

#[test]
fn a_matched_spotify_song_plays_its_match_though_the_web_player_is_ready() {
    let mut rig = rig(1, &[1], &[]);

    rig.play(1, 0);

    assert_eq!(rig.loads(), []);
    assert_eq!(rig.resolve(), "v1");
    assert_eq!(rig.last_load(), (stream("v1"), 0));
    assert_eq!(rig.opens(200).service, Some(SourceKind::YouTube));
}

#[test]
fn a_spotify_only_song_that_may_not_start_is_passed_over_as_paused() {
    let mut rig = rig(2, &[], &[1]);
    rig.ready(false);

    let state = rig.play(2, 0);

    assert_eq!(title(&state), "Track 2");
    assert_eq!(
        state.skipped.unwrap().message,
        "Spotify playback is paused for “Track 1”."
    );
}

#[test]
fn with_nothing_after_it_a_paused_spotify_song_stops_with_that_reason() {
    let mut rig = rig(1, &[], &[1]);
    rig.ready(false);

    let state = rig.play(1, 0);

    assert_eq!(state.status, PlaybackStatus::Error);
    assert_eq!(
        state.error.as_deref(),
        Some("Spotify playback is paused for “Track 1”.")
    );
}

#[test]
fn without_the_playback_account_a_spotify_only_song_has_no_match() {
    let mut rig = rig(2, &[], &[1]);
    rig.ready(false);
    rig.library.connected.store(false, Ordering::SeqCst);

    let state = rig.play(2, 0);

    assert_eq!(state.skipped.unwrap().message, "No match for “Track 1”.");
}

#[test]
fn a_refusal_by_the_engine_falls_back_to_the_match() {
    let mut rig = rig(1, &[1], &[]);
    rig.engine.fake().refuse = Some(EngineError::Unplayable);

    let state = rig.play_spotify(1, 0);

    assert_eq!(state.status, PlaybackStatus::Loading);
    rig.engine.fake().refuse = None;
    assert_eq!(rig.resolve(), "v1");
    assert_eq!(rig.last_load(), (stream("v1"), 0));
}

#[test]
fn a_failure_plays_the_match_from_where_the_song_had_come_to() {
    let mut rig = rig(1, &[1], &[]);
    rig.play_spotify(1, 0);
    rig.opens(200);
    rig.at(50);
    let stops = rig.engine.fake().stops;

    let state = rig.event(EngineEvent::Failed);

    assert_eq!(state.status, PlaybackStatus::Loading);
    assert_eq!(state.position_ms, 50_000);
    assert_eq!(state.error, None);
    let told = state.skipped.expect("a notice").message;
    assert_eq!(
        told,
        "Spotify's player stopped on “Track 1”, so Lumen plays its match."
    );
    assert!(rig.engine.fake().stops > stops, "the window is let go of");
    rig.resolve();
    assert_eq!(rig.last_load(), (stream("v1"), 50));
    assert!(rig.engine.fake().playing);
}

#[test]
fn the_web_player_is_not_tried_again_for_a_song_that_fell_back() {
    let mut rig = rig(1, &[1], &[]);
    rig.play_spotify(1, 0);
    rig.event(EngineEvent::Failed);
    rig.resolve();
    rig.opens(200);

    // The match fails too: its own recovery asks for a new stream.
    rig.event(EngineEvent::Failed);

    let web_loads = rig.loads().iter().filter(|(m, _)| *m == web(1)).count();
    assert_eq!(web_loads, 1);
}

#[test]
fn a_failure_while_paused_leaves_the_match_paused() {
    let mut rig = rig(1, &[1], &[]);
    rig.play_spotify(1, 0);
    rig.opens(200);
    rig.player.toggle_play();
    rig.at(20);

    let state = rig.event(EngineEvent::Failed);

    assert_eq!(state.status, PlaybackStatus::Paused);
    rig.resolve();
    assert_eq!(rig.last_load(), (stream("v1"), 20));
    assert!(!rig.engine.fake().playing);
}

#[test]
fn a_failed_song_without_a_match_is_passed_over_with_a_notice() {
    let mut rig = rig(2, &[], &[1]);
    rig.play(2, 0);

    let state = rig.event(EngineEvent::Failed);

    assert_eq!(title(&state), "Track 2");
    assert_eq!(state.skipped.unwrap().message, "No match for “Track 1”.");
    assert_eq!(rig.due().unwrap().1, "v2");
}

#[test]
fn a_paused_song_without_a_match_stays_current_and_can_be_asked_for_again() {
    let mut rig = rig(2, &[], &[1]);
    rig.play(2, 0);
    rig.opens(200);
    rig.player.toggle_play();

    let state = rig.event(EngineEvent::Failed);

    assert_eq!(title(&state), "Track 1");
    assert_eq!(state.status, PlaybackStatus::Error);
    assert_eq!(
        state.error.as_deref(),
        Some("Lumen could not play “Track 1”: Spotify's player stopped and it has no match.")
    );
    assert_eq!(rig.due(), None);
    // The user asks again: the web player may be tried once more.
    rig.player.toggle_play().unwrap();
    assert_eq!(rig.last_load(), (web(1), 0));
}

#[test]
fn a_song_that_ends_goes_on_to_the_next_spotify_song_in_the_same_window() {
    let mut rig = rig(2, &[], &[1, 2]);
    rig.play(2, 0);
    rig.opens(200);
    let stops = rig.engine.fake().stops;
    rig.at(200);

    let state = rig.event(EngineEvent::Ended);

    assert_eq!(title(&state), "Track 2");
    assert_eq!(rig.last_load(), (web(2), 0));
    assert_eq!(rig.engine.fake().stops, stops);
}

#[test]
fn moving_to_another_kind_of_song_lets_go_of_the_web_player() {
    let mut rig = rig(2, &[], &[1]);
    rig.play(2, 0);
    rig.opens(200);
    let stops = rig.engine.fake().stops;

    rig.player.next_track().unwrap();

    assert!(rig.engine.fake().stops > stops);
    assert_eq!(rig.due().unwrap().1, "v2");
}

#[test]
fn a_matched_spotify_song_is_handed_over_ahead_though_the_web_player_is_ready() {
    let mut rig = rig(2, &[2], &[]);
    rig.play(2, 0);
    rig.resolve();
    rig.opens(200);

    hand_over(&mut rig);
}

#[test]
fn nothing_is_resolved_ahead_for_a_spotify_only_song() {
    let mut rig = rig(2, &[], &[2]);
    rig.play(2, 0);
    rig.resolve();
    rig.opens(200);
    let found = rig.player.due_lookup().unwrap().run();
    rig.player.learn(found);
    rig.at(190);

    assert!(rig.player.due_ahead().is_none());
    assert!(rig.player.due_next().is_none());
}

#[test]
fn previous_restarts_a_web_song_without_starting_it_anew() {
    // Well into a song, and early in the first one, which has nothing before it.
    for (position, start) in [(30, 1), (2, 0)] {
        let mut rig = rig(2, &[], &[1, 2]);
        rig.play(2, start);
        rig.opens(200);
        rig.at(position);
        let loads = rig.loads().len();

        let state = rig.player.previous_track().unwrap();

        assert_eq!(rig.loads().len(), loads, "{position} s");
        assert_eq!(rig.engine.fake().position, Duration::ZERO);
        assert_eq!(state.status, PlaybackStatus::Playing);
    }
}

#[test]
fn previous_while_a_web_song_is_still_loading_does_not_load_it_again() {
    let mut rig = rig(1, &[], &[1]);
    rig.play(1, 0);

    rig.player.previous_track().unwrap();

    assert_eq!(rig.loads(), [(web(1), Duration::ZERO)]);
}

#[test]
fn a_replay_the_web_player_refuses_plays_the_match() {
    let mut rig = rig(1, &[1], &[]);
    rig.player.set_repeat(Repeat::One);
    rig.play_spotify(1, 0);
    rig.opens(200);
    rig.engine.fake().refuse = Some(EngineError::Unplayable);
    rig.at(200);

    let state = rig.event(EngineEvent::Ended);

    assert_eq!(state.status, PlaybackStatus::Loading);
    assert_eq!(state.position_ms, 0);
    rig.engine.fake().refuse = None;
    assert_eq!(rig.resolve(), "v1");
}

#[test]
fn a_length_the_web_player_does_not_know_allows_no_seek() {
    let mut rig = rig(1, &[], &[1]);
    rig.play(1, 0);
    rig.opens(0);
    rig.at(30);

    assert_eq!(rig.player.seek(60_000), None);
    assert_eq!(rig.engine.fake().position, Duration::from_secs(30));
}

/// What the play log was told of.
#[derive(Clone, Default)]
struct Plays(Arc<Mutex<Vec<Track>>>);

impl PlayLog for Plays {
    fn started(&self, track: &Track, _: u64) -> PlayId {
        self.0.lock().unwrap().push(track.clone());
        0
    }

    fn ended(&self, _: PlayId, _: Duration, _: EndReason) {}

    fn measured(&self, _: &Track, _: u32) {}
}

#[test]
fn a_play_in_the_web_player_is_logged_as_the_spotify_song() {
    let mut rig = rig(1, &[], &[1]);
    let plays = Plays::default();
    rig.player.set_log(Box::new(plays.clone()));
    rig.play(1, 0);

    rig.opens(200);

    let logged = plays.0.lock().unwrap();
    assert_eq!(logged.len(), 1);
    assert_eq!(logged[0].sources.len(), 1);
    assert_eq!(logged[0].sources[0].kind, SourceKind::Spotify);
}

/// Hands the second song's match to the engine, as in the first song's last
/// seconds.
fn hand_over(rig: &mut Rig) {
    let found = rig.player.due_lookup().unwrap().run();
    rig.player.learn(found);
    let ahead = rig.player.due_ahead().expect("the match is made ready");
    rig.player
        .finish_ahead(ahead.ticket, Ok(Some(NOW_S + 21_600)));
    rig.at(190);
    let next = rig.player.due_next().expect("the match is handed over");
    rig.player.finish_next(next.ticket, Some(stream("v2")));
    assert_eq!(rig.engine.fake().next, Some(stream("v2")));
}

#[test]
fn a_match_handed_over_ahead_is_followed_whether_or_not_a_start_is_allowed() {
    for ready in [true, false] {
        let mut rig = rig(2, &[2], &[]);
        rig.play(2, 0);
        rig.resolve();
        rig.opens(200);
        hand_over(&mut rig);
        rig.ready(ready);
        let loads = rig.loads().len();
        rig.at(200);

        let state = rig.event(EngineEvent::Ended);

        assert_eq!(title(&state), "Track 2", "ready: {ready}");
        assert_eq!(rig.loads().len(), loads, "ready: {ready}");
    }
}

#[test]
fn next_takes_the_stream_resolved_ahead_of_a_matched_song() {
    let mut rig = rig(2, &[2], &[]);
    rig.play(2, 0);
    rig.resolve();
    rig.opens(200);
    let found = rig.player.due_lookup().unwrap().run();
    rig.player.learn(found);
    let ahead = rig.player.due_ahead().unwrap();
    rig.player
        .finish_ahead(ahead.ticket, Ok(Some(NOW_S + 21_600)));

    rig.player.next_track().unwrap();

    assert_eq!(rig.resolve(), "v2");
    assert!(rig.loads().iter().all(|(media, _)| *media != web(2)));
}

/// A matched Spotify song that plays from its match.
fn on_its_match(repeat: Repeat) -> Rig {
    let mut rig = rig(1, &[1], &[]);
    rig.player.set_repeat(repeat);
    rig.play(1, 0);
    rig.resolve();
    rig.opens(200);
    rig
}

#[test]
fn a_repeated_match_stays_on_its_match() {
    let mut rig = on_its_match(Repeat::One);
    rig.at(200);

    rig.event(EngineEvent::Ended);

    assert_eq!(rig.last_load(), (stream("v1"), 0));
}

#[test]
fn playing_a_match_that_ended_again_stays_on_it() {
    let mut rig = on_its_match(Repeat::Off);
    rig.at(200);
    rig.event(EngineEvent::Ended);

    rig.player.toggle_play().unwrap();

    assert_eq!(rig.last_load(), (stream("v1"), 0));
}

#[test]
fn previous_starting_a_match_over_stays_on_it() {
    let mut rig = on_its_match(Repeat::Off);
    rig.at(30);

    rig.player.previous_track().unwrap();

    assert_eq!(rig.last_load(), (stream("v1"), 0));
}

#[test]
fn a_song_that_lost_its_match_goes_to_the_web_player_when_played_again() {
    let mut rig = on_its_match(Repeat::Off);
    rig.at(200);
    rig.event(EngineEvent::Ended);
    rig.library.spotify(1, false);

    rig.player.toggle_play().unwrap();

    assert_eq!(rig.last_load(), (web(1), 0));
}

#[test]
fn a_repeat_does_not_try_the_web_player_again_after_it_failed() {
    let mut rig = rig(1, &[1], &[]);
    rig.player.set_repeat(Repeat::One);
    rig.play_spotify(1, 0);
    rig.event(EngineEvent::Failed);
    rig.resolve();
    rig.opens(200);
    rig.at(200);

    rig.event(EngineEvent::Ended);

    assert_eq!(rig.last_load(), (stream("v1"), 0));
}

#[test]
fn retrying_a_match_that_did_not_resolve_asks_for_it_again() {
    let mut rig = rig(1, &[1], &[]);
    rig.play(1, 0);
    let (ticket, _) = rig.due().expect("a fetch is due");
    let no = NoStream {
        reason: "there is no stream".to_owned(),
        retry: false,
        skip: false,
        counts: true,
    };
    let state = rig.player.finish_fetch(ticket, Err(no)).unwrap();
    assert_eq!(state.status, PlaybackStatus::Error);

    rig.player.toggle_play().unwrap();

    assert_eq!(rig.due().unwrap().1, "v1");
    assert_eq!(rig.loads(), []);
}

#[test]
fn the_state_names_the_service_the_engine_is_playing() {
    let mut rig = rig(1, &[1], &[]);

    // Nothing sounds while it loads.
    assert_eq!(rig.play_spotify(1, 0).service, None);
    assert_eq!(rig.opens(200).service, Some(SourceKind::Spotify));
    assert_eq!(
        rig.player.toggle_play().unwrap().service,
        Some(SourceKind::Spotify)
    );
    rig.player.toggle_play();
    assert_eq!(rig.event(EngineEvent::Failed).service, None);
    rig.resolve();
    assert_eq!(rig.opens(200).service, Some(SourceKind::YouTube));
}

#[test]
fn the_state_names_soundcloud_for_its_stream_and_nothing_for_a_file() {
    let mut rig = rig(1, &[], &[]);
    let mut track = FakeTracks::track(1);
    track.sources[0].kind = SourceKind::SoundCloud;
    rig.library.tracks.add(track.clone());
    rig.play(1, 0);
    rig.resolve();
    assert_eq!(rig.opens(200).service, Some(SourceKind::SoundCloud));

    rig.player.play_media(
        Media::File("a.mp3".into()),
        crate::catalog::TrackRow::untagged("A file".to_owned()),
    );

    assert_eq!(rig.opens(200).service, None);
}

#[test]
fn a_start_that_is_refused_says_nothing_of_a_failure() {
    let mut rig = rig(1, &[1], &[]);
    rig.engine.fake().refuse = Some(EngineError::Unplayable);

    let state = rig.play_spotify(1, 0);

    assert_eq!(state.skipped, None);
}

#[test]
fn a_stop_for_the_account_sends_the_later_songs_to_their_matches() {
    let mut rig = rig(3, &[1, 2, 3], &[]);
    rig.play_spotify(3, 0);
    rig.opens(200);
    // The gate stops, and the song with it.
    rig.ready(false);
    rig.event(EngineEvent::Failed);
    assert_eq!(rig.resolve(), "v1");
    rig.opens(200);

    rig.player.next_track().unwrap();

    assert_eq!(rig.resolve(), "v2");
    assert_eq!(rig.loads().iter().filter(|(m, _)| *m == web(2)).count(), 0);
}

/// The web loads made so far.
fn web_loads(rig: &Rig) -> usize {
    let loads = rig.loads();
    loads
        .iter()
        .filter(|(m, _)| matches!(m, Media::Spotify { .. }))
        .count()
}

const FAILED_IN_A_ROW: &str =
    "Lumen could not play “Track 3”: Spotify's player failed 3 songs in a row.";

#[test]
fn songs_the_web_player_keeps_failing_stop_playback_after_a_few() {
    let unmatched: Vec<u128> = (1..=10).collect();
    let mut rig = rig(10, &[], &unmatched);
    rig.play(10, 0);

    rig.event(EngineEvent::Failed);
    rig.event(EngineEvent::Failed);
    let state = rig.event(EngineEvent::Failed);

    assert_eq!(title(&state), "Track 3");
    assert_eq!(state.status, PlaybackStatus::Error);
    assert_eq!(state.error.as_deref(), Some(FAILED_IN_A_ROW));
    assert_eq!(web_loads(&rig), 3);
    assert!(!rig.engine.fake().playing);
    assert_eq!(rig.due(), None);
}

#[test]
fn a_repeating_queue_the_web_player_keeps_failing_stops_instead_of_going_round() {
    let mut rig = rig(2, &[], &[1, 2]);
    rig.player.set_repeat(Repeat::All);
    rig.play(2, 0);

    rig.event(EngineEvent::Failed);
    rig.event(EngineEvent::Failed);
    let state = rig.event(EngineEvent::Failed);

    assert_eq!(state.status, PlaybackStatus::Error);
    assert_eq!(
        state.error.as_deref(),
        Some("Lumen could not play “Track 1”: Spotify's player failed 3 songs in a row.")
    );
    assert_eq!(web_loads(&rig), 3);
}

#[test]
fn a_song_the_web_player_opens_starts_the_failures_in_a_row_over() {
    let unmatched: Vec<u128> = (1..=6).collect();
    let mut rig = rig(6, &[], &unmatched);
    rig.play(6, 0);
    rig.event(EngineEvent::Failed);
    rig.event(EngineEvent::Failed);
    rig.opens(200);

    rig.event(EngineEvent::Failed);
    let state = rig.event(EngineEvent::Failed);

    assert_eq!(title(&state), "Track 5");
    assert_ne!(state.status, PlaybackStatus::Error);
    assert_eq!(rig.last_load(), (web(5), 0));
}

#[test]
fn playing_again_after_the_web_player_kept_failing_starts_the_count_over() {
    let unmatched: Vec<u128> = (1..=6).collect();
    let mut rig = rig(6, &[], &unmatched);
    rig.play(6, 0);
    for _ in 0..3 {
        rig.event(EngineEvent::Failed);
    }

    rig.player.next_track().unwrap();
    let state = rig.event(EngineEvent::Failed);

    assert_eq!(title(&state), "Track 5");
    assert_ne!(state.status, PlaybackStatus::Error);
}

#[test]
fn a_failure_that_falls_back_to_a_match_is_not_counted_in_a_row() {
    let unmatched: Vec<u128> = (1..=3).collect();
    let mut rig = rig(3, &[], &unmatched);
    rig.play(3, 0);
    rig.event(EngineEvent::Failed);
    rig.event(EngineEvent::Failed);
    // Matching finds song 3 while the web player has it.
    rig.library.spotify(3, true);

    let state = rig.event(EngineEvent::Failed);

    assert_eq!(title(&state), "Track 3");
    assert_ne!(state.status, PlaybackStatus::Error);
    assert_eq!(rig.resolve(), "v3");
}

#[test]
fn a_matched_failure_between_unmatched_ones_is_not_counted_in_a_row() {
    let unmatched: Vec<u128> = (1..=5).collect();
    let mut rig = rig(5, &[], &unmatched);
    rig.play(5, 0);
    rig.event(EngineEvent::Failed);
    // Matching finds song 2 while the web player has it.
    rig.library.spotify(2, true);
    rig.event(EngineEvent::Failed);
    // Its match never starts: song 3 is next.
    let (ticket, video) = rig.due().expect("a fetch for the match");
    assert_eq!(video, "v2");
    let no = NoStream {
        reason: "this song is unavailable".to_owned(),
        retry: false,
        skip: true,
        counts: true,
    };
    let state = rig.player.finish_fetch(ticket, Err(no)).unwrap();
    assert_eq!(title(&state), "Track 3");
    assert_eq!(rig.last_load(), (web(3), 0));

    let state = rig.event(EngineEvent::Failed);

    assert_eq!(title(&state), "Track 4");
    assert_ne!(state.status, PlaybackStatus::Error);
    assert_eq!(rig.last_load(), (web(4), 0));
}

#[test]
fn a_matched_song_the_web_player_keeps_failing_keeps_going_back_to_its_match() {
    let mut rig = rig(1, &[1], &[]);
    rig.play_spotify(1, 0);

    for round in 0..4 {
        if round > 0 {
            rig.player.switch_source(SourceKind::Spotify).unwrap();
            assert_eq!(rig.last_load(), (web(1), 0));
        }
        let state = rig.event(EngineEvent::Failed);
        assert_ne!(state.status, PlaybackStatus::Error, "round {round}");
        assert_eq!(rig.resolve(), "v1");
    }
    assert_eq!(web_loads(&rig), 4);
}

#[test]
fn a_new_play_starts_the_failures_in_a_row_over() {
    let unmatched: Vec<u128> = (1..=6).collect();
    let mut rig = rig(6, &[], &unmatched);
    rig.play(6, 0);
    rig.event(EngineEvent::Failed);
    rig.event(EngineEvent::Failed);

    rig.play(6, 0);
    rig.event(EngineEvent::Failed);
    let state = rig.event(EngineEvent::Failed);
    assert_ne!(state.status, PlaybackStatus::Error);

    let state = rig.event(EngineEvent::Failed);
    assert_eq!(state.error.as_deref(), Some(FAILED_IN_A_ROW));
}

#[test]
fn switching_a_stopped_song_to_spotify_starts_the_failures_in_a_row_over() {
    let unmatched: Vec<u128> = (1..=6).collect();
    let mut rig = rig(6, &[], &unmatched);
    rig.play(6, 0);
    for _ in 0..3 {
        rig.event(EngineEvent::Failed);
    }

    rig.player.switch_source(SourceKind::Spotify).unwrap();
    assert_eq!(rig.last_load(), (web(3), 0));
    let state = rig.event(EngineEvent::Failed);
    assert_eq!(title(&state), "Track 4");
    assert_ne!(state.status, PlaybackStatus::Error);
    rig.event(EngineEvent::Failed);

    let state = rig.event(EngineEvent::Failed);
    assert_eq!(
        state.error.as_deref(),
        Some("Lumen could not play “Track 5”: Spotify's player failed 3 songs in a row.")
    );
}

mod choice;
mod on_demand;
mod window;

/// A queue of two with the second song current, then song 1 asked for by
/// itself.
fn previewing() -> Rig {
    let mut rig = rig(2, &[1], &[]);
    rig.play(2, 1);
    rig.player.play_spotify(Uuid::from_u128(1)).unwrap();
    rig
}

#[test]
fn a_spotify_song_can_play_by_itself_in_the_web_player() {
    let mut rig = previewing();

    let state = rig.player.state();
    assert_eq!(title(&state), "Track 1");
    assert_eq!(state.status, PlaybackStatus::Loading);
    assert!(!state.current.unwrap().track.unmatched);
    assert_eq!((state.upcoming, state.history), (0, 0));
    // The web player plays it, also with a match to play from.
    assert_eq!(rig.last_load(), (web(1), 0));
    assert!(rig.engine.fake().playing);
    assert_eq!(rig.due(), None);
    let state = rig.opens(200);
    assert_eq!(state.status, PlaybackStatus::Playing);
    assert_eq!(state.service, Some(SourceKind::Spotify));
}

#[test]
fn a_song_by_itself_is_told_apart_from_a_queued_one() {
    let mut rig = rig(2, &[1], &[]);
    let state = rig.play(2, 1);
    assert!(!state.current.unwrap().alone);

    rig.player.play_spotify(Uuid::from_u128(1)).unwrap();

    assert!(rig.player.state().current.unwrap().alone);
}

#[test]
fn a_song_by_itself_cannot_be_switched_to_another_source() {
    let mut rig = previewing();
    rig.opens(200);
    let loads = rig.loads().len();

    assert_eq!(rig.player.switch_source(SourceKind::YouTube), Ok(None));

    assert_eq!(rig.loads().len(), loads);
    assert_eq!(rig.due(), None);
}

#[test]
fn a_song_by_itself_stops_at_its_end_and_can_be_played_again() {
    let mut rig = previewing();
    rig.opens(200);

    let state = rig.event(EngineEvent::Ended);

    assert_eq!(state.status, PlaybackStatus::Ended);
    rig.player.toggle_play().unwrap();
    assert_eq!(rig.last_load(), (web(1), 0));
}

#[test]
fn a_song_by_itself_that_fails_says_so_and_asks_for_nothing_else() {
    let mut rig = previewing();
    rig.opens(200);
    let stops = rig.engine.fake().stops;

    let state = rig.event(EngineEvent::Failed);

    assert_eq!(title(&state), "Track 1");
    assert_eq!(state.status, PlaybackStatus::Error);
    assert_eq!(
        state.error.as_deref(),
        Some("Lumen could not play “Track 1”: Spotify's player stopped.")
    );
    assert_eq!(state.skipped, None);
    assert!(rig.engine.fake().stops > stops, "the window is let go of");
    assert_eq!(rig.due(), None);
    // No stream stands in for it: playing again asks the web player.
    assert_eq!(rig.player.failed_stream(), None);
    assert!(rig.player.retry_stream().is_none());
    rig.player.toggle_play().unwrap();
    assert_eq!(rig.last_load(), (web(1), 0));
}

#[test]
fn a_song_by_itself_the_engine_refuses_says_so() {
    let mut rig = rig(1, &[1], &[]);
    rig.engine.fake().refuse = Some(EngineError::Unplayable);

    let state = rig.player.play_spotify(Uuid::from_u128(1)).unwrap();

    assert_eq!(state.status, PlaybackStatus::Error);
    assert_eq!(rig.due(), None);
}

#[test]
fn a_song_by_itself_is_refused_while_the_web_player_may_not_start_one() {
    let mut rig = rig(2, &[1], &[]);
    rig.play(2, 1);
    let before = rig.player.state();
    rig.ready(false);

    let refused = rig.player.play_spotify(Uuid::from_u128(1));

    assert_eq!(refused, Err(PlayerError::WebUnavailable));
    assert_eq!(rig.player.state(), before);
}

#[test]
fn only_a_spotify_song_the_library_holds_plays_by_itself() {
    let mut rig = rig(1, &[], &[]);

    let unknown = rig.player.play_spotify(Uuid::from_u128(9));
    let other = rig.player.play_spotify(Uuid::from_u128(1));

    let id = Uuid::from_u128(9);
    assert_eq!(unknown, Err(PlayerError::UnknownTrack { id }));
    assert_eq!(other, Err(PlayerError::NotOnSpotify));
}

#[test]
fn a_play_of_a_song_by_itself_is_logged_as_the_spotify_song() {
    let mut rig = rig(1, &[1], &[]);
    let plays = Plays::default();
    rig.player.set_log(Box::new(plays.clone()));

    rig.player.play_spotify(Uuid::from_u128(1)).unwrap();
    rig.opens(200);

    let logged = plays.0.lock().unwrap();
    assert_eq!(logged.len(), 1);
    assert_eq!(logged[0].sources.len(), 1);
    assert_eq!(logged[0].sources[0].id, spotify_id(1));
}

#[test]
fn a_jump_to_a_spotify_only_song_plays_it_in_the_web_player() {
    let mut rig = rig(4, &[], &[3]);
    rig.play(4, 0);
    rig.resolve();
    rig.opens(200);
    let key = rig.player.queue_slice(0, 10).items[1].key;

    let state = rig.player.jump_to_entry(key).unwrap();

    assert_eq!(title(&state.unwrap()), "Track 3");
    assert_eq!(rig.last_load(), (web(3), 0));
    assert_eq!(rig.due(), None);
}

#[test]
fn a_jump_from_a_web_song_to_a_stream_lets_go_of_the_web_player() {
    let mut rig = rig(4, &[], &[1]);
    rig.play(4, 0);
    rig.opens(200);
    let stops = rig.engine.fake().stops;
    let key = rig.player.queue_slice(0, 10).items[2].key;

    let state = rig.player.jump_to_entry(key).unwrap().unwrap();

    assert_eq!(title(&state), "Track 4");
    assert!(rig.engine.fake().stops > stops);
    assert_eq!(rig.due().unwrap().1, "v4");
}

#[test]
fn a_jump_back_to_a_web_song_plays_it_in_the_web_player_again() {
    let mut rig = rig(3, &[], &[1]);
    rig.play(3, 0);
    rig.opens(200);
    rig.player.next_track().unwrap();
    rig.resolve();
    rig.opens(200);
    let key = rig.player.history_slice(0, 10).items[0].key;
    let loads = rig.loads().len();

    let state = rig.player.jump_to_entry(key).unwrap().unwrap();

    assert_eq!(title(&state), "Track 1");
    assert_eq!(rig.loads().len(), loads + 1);
    assert_eq!(rig.last_load(), (web(1), 0));
}

#[test]
fn switched_off_mid_song_a_matched_song_goes_on_from_its_match() {
    let mut rig = rig(1, &[1], &[]);
    rig.play_spotify(1, 0);
    rig.opens(200);
    rig.at(30);
    rig.switch_off();

    rig.event(EngineEvent::Failed);

    assert_eq!(rig.resolve(), "v1");
    assert_eq!(rig.engine.fake().loads.last().unwrap().0, stream("v1"));
}

#[test]
fn switched_off_mid_song_an_unmatched_song_is_passed_over() {
    let mut rig = rig(2, &[], &[1]);
    rig.play(2, 0);
    rig.opens(200);
    rig.switch_off();

    let state = rig.event(EngineEvent::Failed);

    assert_eq!(title(&state), "Track 2");
    assert_eq!(
        state.skipped.unwrap().message,
        "Spotify playback is off in Settings, so “Track 1” cannot play."
    );
}

#[test]
fn switched_off_a_paused_unmatched_song_stops_where_it_is() {
    let mut rig = rig(2, &[], &[1]);
    rig.play(2, 0);
    rig.opens(200);
    rig.player.toggle_play().unwrap();
    rig.switch_off();

    let state = rig.event(EngineEvent::Failed);

    assert_eq!(title(&state), "Track 1");
    assert_eq!(state.status, PlaybackStatus::Error);
    assert_eq!(rig.due(), None);
}

#[test]
fn switched_off_asking_for_spotify_says_so_and_changes_nothing() {
    let mut rig = rig(1, &[1], &[]);
    rig.switch_off();

    let refused = rig.player.play_spotify(Uuid::from_u128(1));

    assert_eq!(refused.unwrap_err(), PlayerError::WebPlaybackOff);
    assert!(rig.engine.fake().loads.is_empty());
}
