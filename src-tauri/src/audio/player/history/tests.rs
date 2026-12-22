//! Plays are logged once audio starts, and only then.

use std::sync::{Arc, Mutex};

use super::*;
use crate::audio::{EngineEvent, FakeEngine, FakeTracks};
use crate::catalog::SourceRef;
use crate::library::{HistoryWriter, Library};
use crate::recs::StaticRecommender;
use crate::sources::youtube::testing::FakeClock;

const NOW_MS: u64 = 1_700_000_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Logged {
    Started {
        title: String,
        at_ms: u64,
    },
    Ended {
        play: PlayId,
        listened: Duration,
        reason: EndReason,
    },
}

#[derive(Clone, Default)]
struct Journal {
    plays: Arc<Mutex<Vec<Logged>>>,
    /// The lengths reported, each with how much had been logged by then.
    lengths: Arc<Mutex<Vec<(usize, u32)>>>,
}

impl PlayLog for Journal {
    fn started(&self, track: &Track, started_at_ms: u64) -> PlayId {
        let mut all = self.plays.lock().unwrap();
        all.push(Logged::Started {
            title: track.title.clone(),
            at_ms: started_at_ms,
        });
        all.iter()
            .filter(|l| matches!(l, Logged::Started { .. }))
            .count() as PlayId
    }

    fn ended(&self, play: PlayId, listened: Duration, reason: EndReason) {
        self.plays.lock().unwrap().push(Logged::Ended {
            play,
            listened,
            reason,
        });
    }

    fn measured(&self, _: &Track, duration_ms: u32) {
        let logged = self.plays.lock().unwrap().len();
        self.lengths.lock().unwrap().push((logged, duration_ms));
    }
}

impl Journal {
    fn all(&self) -> Vec<Logged> {
        self.plays.lock().unwrap().clone()
    }

    fn starts(&self) -> usize {
        self.all()
            .iter()
            .filter(|l| matches!(l, Logged::Started { .. }))
            .count()
    }
}

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn stream() -> Media {
    Media::Stream {
        url: "https://a.googlevideo.com/x".to_owned(),
        headers: Vec::new(),
        expires_at: None,
    }
}

struct Rig {
    player: Player<FakeEngine>,
    engine: FakeEngine,
    clock: FakeClock,
    journal: Journal,
}

fn song(title: &str, n: u128) -> TrackRow {
    TrackRow {
        id: Uuid::from_u128(n),
        title: title.to_owned(),
        ..TrackRow::untagged(String::new())
    }
}

fn rig() -> Rig {
    let engine = FakeEngine::default();
    let clock = FakeClock::at(NOW_MS);
    let journal = Journal::default();
    let recommender = Box::new(StaticRecommender::new(Arc::default()));
    let player = Player::new(engine.clone(), recommender)
        .with_clock(clock.clone())
        .with_log(Box::new(journal.clone()));
    Rig {
        player,
        engine,
        clock,
        journal,
    }
}

impl Rig {
    /// Chooses a song and resolves it, but its audio has not started.
    fn choose(&mut self, title: &str, n: u128) -> u32 {
        let (key, _) = self
            .player
            .begin_stream(SourceRef::youtube(&format!("video{n:06}")), song(title, n));
        self.player.finish_stream(key, Ok(stream())).unwrap();
        key
    }

    /// The engine opens what it was given: the audio starts.
    fn open(&mut self) {
        self.engine.fake().duration = secs(200);
        self.player.on_engine_event(EngineEvent::Loaded);
    }

    fn play(&mut self, title: &str, n: u128) {
        self.choose(title, n);
        self.open();
    }

    fn listen(&self, time: Duration) {
        self.clock.advance(time);
    }
}

#[test]
fn nothing_is_logged_until_the_audio_starts() {
    let mut rig = rig();

    rig.choose("Paper", 1);
    rig.listen(secs(3));

    assert!(rig.journal.all().is_empty());

    rig.open();

    assert_eq!(
        rig.journal.all(),
        [Logged::Started {
            title: "Paper".to_owned(),
            at_ms: NOW_MS + 3_000
        }]
    );
}

impl Journal {
    fn lengths(&self) -> Vec<u32> {
        let lengths = self.lengths.lock().unwrap();
        lengths.iter().map(|&(_, length)| length).collect()
    }
}

#[test]
fn the_length_of_a_song_stored_without_one_is_told_once() {
    let mut rig = rig();
    rig.play("Paper", 1);
    for second in 1..30 {
        rig.engine.fake().position = secs(second);
        rig.player.on_engine_event(EngineEvent::Progress);
    }
    rig.player.toggle_play().unwrap();
    rig.player.toggle_play().unwrap();

    assert_eq!(rig.journal.lengths(), [200_000]);
    // After the play it belongs to, which keeps a song new to the library.
    assert_eq!(rig.journal.lengths.lock().unwrap()[0].0, 1);
}

#[test]
fn a_length_that_comes_after_the_audio_is_told_then() {
    let mut rig = rig();
    rig.choose("Paper", 1);
    rig.player.on_engine_event(EngineEvent::Loaded);
    assert!(rig.journal.lengths().is_empty());

    rig.engine.fake().duration = secs(57);
    rig.player.on_engine_event(EngineEvent::Duration);

    assert_eq!(rig.journal.lengths(), [57_000]);
}

#[test]
fn a_song_that_has_a_length_is_not_measured() {
    let mut rig = rig();
    let row = TrackRow {
        duration_ms: 180_000,
        ..song("Paper", 1)
    };
    let (key, _) = rig
        .player
        .begin_stream(SourceRef::youtube("video000001"), row);
    rig.player.finish_stream(key, Ok(stream())).unwrap();
    rig.open();

    assert!(rig.journal.lengths().is_empty());
}

/// The library's songs, as the app's lookup reads them.
struct InLibrary(Arc<Library>);

impl TrackLookup for InLibrary {
    fn track(&self, id: Uuid) -> Option<Track> {
        self.0.track(id).ok().flatten()
    }
}

#[test]
fn a_restored_queue_has_the_length_the_song_played_with() {
    let library = Arc::new(crate::library::testing::memory().0);
    let track = Track {
        duration_ms: 0,
        ..FakeTracks::track(1)
    };
    let id = library.keep(&track).unwrap();
    let writer = Arc::new(HistoryWriter::start(Arc::clone(&library), |_| {}).unwrap());
    let mut rig = rig();
    rig.player.set_log(Box::new(Arc::clone(&writer)));
    rig.player
        .set_tracks(Box::new(InLibrary(Arc::clone(&library))));
    rig.player.play_list(vec![id], 0).unwrap();
    let fetch = rig.player.due_fetch().expect("a fetch is due");
    rig.player.finish_fetch(fetch.ticket, Ok(stream())).unwrap();
    rig.open();
    let saved = rig.player.saved_queue().unwrap();
    rig.player.shutdown();
    assert!(writer.finish());

    let mut next = self::rig();
    next.player.set_tracks(Box::new(InLibrary(library)));
    let state = next.player.restore_queue(saved).unwrap();

    assert_eq!(state.duration_ms, 200_000);
    assert_eq!(state.current.unwrap().track.duration_ms, 200_000);
}

#[test]
fn pausing_and_seeking_add_no_rows_and_no_listened_time() {
    let mut rig = rig();
    rig.play("Paper", 1);
    rig.listen(secs(10));
    rig.player.toggle_play().unwrap();
    rig.listen(secs(30));
    rig.player.toggle_play().unwrap();
    rig.listen(secs(5));
    rig.player.seek(150_000).unwrap();
    rig.player.seek(10_000).unwrap();

    rig.player.shutdown();

    assert_eq!(rig.journal.starts(), 1);
    assert_eq!(
        rig.journal.all()[1],
        Logged::Ended {
            play: 1,
            listened: secs(15),
            reason: EndReason::Exit
        }
    );
}

#[test]
fn recovering_a_stream_adds_no_second_row() {
    let mut rig = rig();
    rig.play("Paper", 1);
    rig.listen(secs(20));
    rig.engine.fake().position = secs(20);
    rig.player.on_engine_event(EngineEvent::Failed).unwrap();
    // Reconnecting: the fetch is due after the first wait.
    rig.listen(secs(2));
    let fetch = rig.player.due_fetch().expect("a fetch is due");
    rig.player.finish_fetch(fetch.ticket, Ok(stream())).unwrap();
    rig.open();
    rig.listen(secs(7));

    rig.player.shutdown();

    assert_eq!(rig.journal.starts(), 1, "{:?}", rig.journal.all());
    assert_eq!(
        rig.journal.all()[1],
        Logged::Ended {
            play: 1,
            listened: secs(27),
            reason: EndReason::Exit
        }
    );
}

#[test]
fn replacing_an_expired_stream_adds_no_second_row() {
    let mut rig = rig();
    let soon = NOW_MS / 1_000 + 60;
    let (key, _) = rig
        .player
        .begin_stream(SourceRef::youtube("video000001"), song("Paper", 1));
    let expiring = Media::Stream {
        url: format!("https://a.googlevideo.com/x?expire={soon}"),
        headers: Vec::new(),
        expires_at: Some(soon),
    };
    rig.player.finish_stream(key, Ok(expiring)).unwrap();
    rig.open();
    rig.listen(secs(10));
    rig.player.toggle_play().unwrap();
    // The URL runs out while paused; resuming asks for a new one.
    rig.listen(secs(100));
    rig.player.toggle_play().unwrap();
    let fetch = rig.player.due_fetch().expect("the expired URL is replaced");
    rig.player.finish_fetch(fetch.ticket, Ok(stream())).unwrap();
    rig.open();
    rig.listen(secs(5));

    rig.player.shutdown();

    assert_eq!(rig.journal.starts(), 1, "{:?}", rig.journal.all());
    assert_eq!(
        rig.journal.all()[1],
        Logged::Ended {
            play: 1,
            listened: secs(15),
            reason: EndReason::Exit
        }
    );
}

#[test]
fn choosing_another_song_ends_the_play_and_starts_the_next() {
    let mut rig = rig();
    rig.play("Paper", 1);
    rig.listen(secs(12));

    rig.play("Stone", 2);

    let all = rig.journal.all();
    assert_eq!(rig.journal.starts(), 2);
    assert_eq!(
        all[1],
        Logged::Ended {
            play: 1,
            listened: secs(12),
            reason: EndReason::Replaced
        }
    );
}

#[test]
fn a_song_that_plays_to_its_end_is_finished_and_playing_it_again_is_a_new_play() {
    let mut rig = rig();
    rig.play("Paper", 1);
    rig.listen(secs(200));
    rig.engine.fake().position = secs(200);

    rig.player.on_engine_event(EngineEvent::Ended).unwrap();

    assert_eq!(
        rig.journal.all()[1],
        Logged::Ended {
            play: 1,
            listened: secs(200),
            reason: EndReason::Finished
        }
    );
    rig.player.toggle_play().unwrap();
    rig.open();
    assert_eq!(rig.journal.starts(), 2);
}

#[test]
fn giving_up_on_a_song_ends_its_play_as_failed() {
    let mut rig = rig();
    rig.play("Paper", 1);
    rig.listen(secs(6));
    // A file or live stream the engine cannot go on with, no recovery left.
    rig.player.direct.as_mut().unwrap().source = None;

    rig.player.on_engine_event(EngineEvent::Failed).unwrap();

    assert_eq!(
        rig.journal.all()[1],
        Logged::Ended {
            play: 1,
            listened: secs(6),
            reason: EndReason::Failed
        }
    );
}

#[test]
fn a_stream_that_never_resolved_logs_nothing() {
    let mut rig = rig();
    let (key, _) = rig
        .player
        .begin_stream(SourceRef::youtube("video000001"), song("Paper", 1));

    rig.player
        .finish_stream(key, Err("unavailable".to_owned()))
        .unwrap();

    assert!(rig.journal.all().is_empty());
}

#[test]
fn a_local_file_is_not_a_song_of_the_library() {
    let mut rig = rig();

    rig.player.play_media(
        Media::File("C:/music/tone.wav".into()),
        TrackRow::untagged("tone".to_owned()),
    );
    rig.open();

    assert!(rig.journal.all().is_empty());
}

#[test]
fn nothing_is_logged_after_shutdown() {
    let mut rig = rig();
    rig.play("Paper", 1);
    rig.player.shutdown();

    rig.play("Stone", 2);

    assert_eq!(rig.journal.starts(), 1);
}

mod queued {
    use super::*;
    use crate::audio::SimulatedEngine;
    use crate::audio::player::tests::TestPlayer;
    use crate::audio::simulated::ManualClock;

    /// Two songs in the Queue, the first playing.
    fn queued() -> (TestPlayer, FakeClock, Journal) {
        let clock = FakeClock::at(NOW_MS);
        let journal = Journal::default();
        let recommender = Box::new(StaticRecommender::new(Arc::default()));
        let mut player = Player::new(SimulatedEngine::new(ManualClock::default()), recommender)
            .with_clock(clock.clone())
            .with_log(Box::new(journal.clone()));
        player.set_tracks(Box::new(FakeTracks::of(2)));
        let mut player = TestPlayer::over(player);
        player.play(FakeTracks::ids(2), 0).unwrap();
        (player, clock, journal)
    }

    #[test]
    fn next_ends_the_play_as_skipped_and_starts_the_following_one() {
        let (mut player, clock, journal) = queued();
        clock.advance(secs(4));

        player.next_track().unwrap();

        let all = journal.all();
        assert_eq!(all.len(), 3, "{all:?}");
        assert_eq!(
            all[1],
            Logged::Ended {
                play: 1,
                listened: secs(4),
                reason: EndReason::Skipped
            }
        );
        assert!(matches!(&all[2], Logged::Started { title, .. } if title == "Track 2"));
    }

    #[test]
    fn restarting_a_song_with_previous_adds_no_row() {
        let (mut player, clock, journal) = queued();
        clock.advance(secs(4));

        player.previous_track().unwrap();
        player.shutdown();

        assert_eq!(journal.starts(), 1, "{:?}", journal.all());
    }
}

#[test]
fn next_on_a_repeating_queue_of_one_ends_the_play_as_skipped_and_starts_another() {
    let mut rig = rig();

    let only = FakeTracks::track(900_001);
    let id = only.id;
    let tracks = FakeTracks::default();
    tracks.add(only);
    rig.player.set_tracks(Box::new(tracks));
    rig.player.set_repeat(Repeat::All);
    rig.player.play_list(vec![id], 0).unwrap();
    rig.resolve();
    rig.listen(secs(30));

    rig.player.next_track().expect("the queue starts over");
    rig.resolve();

    let plays = rig.journal.all();
    assert_eq!(
        plays[1],
        Logged::Ended {
            play: 1,
            listened: secs(30),
            reason: EndReason::Skipped,
        }
    );
    assert_eq!(rig.journal.starts(), 2);
    assert_eq!(plays.len(), 3);
}

/// What the Recommender later reads: the rows in a real library.
#[test]
fn next_previous_finishing_and_choosing_leave_their_marks_in_the_library() {
    let (library, _) = crate::library::testing::memory();
    let library = Arc::new(library);
    let writer = Arc::new(HistoryWriter::start(Arc::clone(&library), |_| {}).unwrap());
    let mut rig = rig();
    rig.player.set_log(Box::new(Arc::clone(&writer)));

    let tracks = FakeTracks::default();
    let ids: Vec<Uuid> = (900_001..=900_003)
        .map(|n| {
            let track = FakeTracks::track(n);
            let id = track.id;
            tracks.add(track);
            id
        })
        .collect();
    rig.player.set_tracks(Box::new(tracks));
    rig.player.play_list(ids, 0).unwrap();
    rig.resolve();
    // A pause and a seek count nothing and add nothing.
    rig.listen(secs(5));
    rig.player.toggle_play().unwrap();
    rig.listen(secs(60));
    rig.player.toggle_play().unwrap();
    rig.player.seek(90_000).unwrap();
    rig.listen(secs(5));
    rig.player.next_track().unwrap();
    rig.resolve();
    // Nor does recovering the stream.
    rig.listen(secs(8));
    rig.engine.fake().position = secs(8);
    rig.player.on_engine_event(EngineEvent::Failed).unwrap();
    rig.listen(secs(2));
    rig.resolve();
    rig.listen(secs(4));
    rig.engine.fake().position = Duration::ZERO;
    rig.player.previous_track().unwrap();
    rig.resolve();
    rig.listen(secs(200));
    rig.engine.fake().position = secs(200);
    rig.player.on_engine_event(EngineEvent::Ended).unwrap();
    rig.resolve();
    rig.listen(secs(7));
    rig.play("Stone", 900_009);
    rig.listen(secs(3));
    rig.player.shutdown();

    assert!(writer.finish());

    let plays: Vec<(u128, u64, Option<String>)> = library
        .plays()
        .into_iter()
        .map(|play| {
            (
                play.track_id.as_u128(),
                play.listened_ms / 1_000,
                play.end_reason,
            )
        })
        .collect();
    let row = |n, listened, why: &str| (n, listened, Some(why.to_owned()));
    assert_eq!(
        plays,
        [
            row(900_001, 10, "skipped"),
            row(900_002, 12, "skipped"),
            row(900_001, 200, "finished"),
            row(900_002, 7, "replaced"),
            row(900_009, 3, "exit"),
        ]
    );
}

impl Rig {
    /// The queued song's stream arrives and its audio starts.
    fn resolve(&mut self) {
        let fetch = self.player.due_fetch().expect("a fetch is due");
        self.player
            .finish_fetch(fetch.ticket, Ok(stream()))
            .unwrap();
        self.open();
    }
}
