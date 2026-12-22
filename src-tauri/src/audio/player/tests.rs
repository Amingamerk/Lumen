use super::*;
use crate::audio::simulated::{ManualClock, song_of};
use crate::audio::{FakeEngine, FakeTracks};
use crate::catalog::{Catalog, Track};
use crate::recs::StaticRecommender;

mod stress;

/// A player over the simulated engine, whose library songs resolve and open
/// as soon as they are asked for, so that a test only deals in time.
pub(super) struct TestPlayer {
    player: Player<SimulatedEngine<ManualClock>>,
}

impl std::ops::Deref for TestPlayer {
    type Target = Player<SimulatedEngine<ManualClock>>;

    fn deref(&self) -> &Self::Target {
        &self.player
    }
}

impl std::ops::DerefMut for TestPlayer {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.player
    }
}

impl TestPlayer {
    pub(super) fn over(player: Player<SimulatedEngine<ManualClock>>) -> Self {
        Self { player }
    }

    /// The current song gets its stream, and the stream opens.
    fn settle(&mut self) {
        let player = &mut self.player;
        while let Some(fetch) = player.due_fetch() {
            let length = player.direct.as_ref().map_or(0, |d| d.row.duration_ms);
            let song = song_of(Duration::from_millis(length.into()));
            player.finish_fetch(fetch.ticket, Ok(song));
        }
        let loaded = player.direct.as_ref().is_some_and(|d| d.media.is_some());
        if player.phase == Phase::Loading && loaded {
            player.on_engine_event(EngineEvent::Loaded);
        }
    }

    fn settled(&mut self, changed: Option<PlayerState>) -> Option<PlayerState> {
        changed.map(|_| {
            self.settle();
            self.player.state()
        })
    }

    pub(super) fn play(
        &mut self,
        tracks: Vec<Uuid>,
        start: usize,
    ) -> Result<PlayerState, PlayerError> {
        self.player.play_list(tracks, start)?;
        self.settle();
        Ok(self.player.state())
    }

    fn play_night_shift(&mut self, row: usize) -> Result<PlayerState, PlayerError> {
        let catalog = Catalog::default();
        self.play(catalog.playlist("night-shift").unwrap().tracks.clone(), row)
    }

    pub(super) fn toggle_play(&mut self) -> Option<PlayerState> {
        let changed = self.player.toggle_play();
        self.settled(changed)
    }

    pub(super) fn next_track(&mut self) -> Option<PlayerState> {
        let changed = self.player.next_track();
        self.settled(changed)
    }

    pub(super) fn previous_track(&mut self) -> Option<PlayerState> {
        let changed = self.player.previous_track();
        self.settled(changed)
    }

    pub(super) fn seek(&mut self, position_ms: i64) -> Option<PlayerState> {
        let changed = self.player.seek(position_ms);
        self.settled(changed)
    }

    fn seek_by(&mut self, delta_ms: i64) -> Option<PlayerState> {
        let changed = self.player.seek_by(delta_ms);
        self.settled(changed)
    }

    fn jump_to_entry(&mut self, key: u32) -> Result<Option<PlayerState>, PlayerError> {
        let changed = self.player.jump_to_entry(key)?;
        Ok(self.settled(changed))
    }

    fn tick(&mut self) -> Option<PlayerEvent> {
        match self.player.tick()? {
            PlayerEvent::Changed(state) => {
                let state = self.settled(Some(*state))?;
                Some(PlayerEvent::Changed(Box::new(state)))
            }
            position => Some(position),
        }
    }
}

/// A Recommender with nothing to offer, so the Queue can run out.
struct Silent;

impl Recommender for Silent {
    fn recommend(&self, _: &[Uuid], _: Uuid, _: &[Uuid]) -> Option<Uuid> {
        None
    }
}

fn build(
    catalog: Catalog,
    recommender: impl FnOnce(Arc<Catalog>) -> Box<dyn Recommender>,
) -> (TestPlayer, ManualClock) {
    let catalog = Arc::new(catalog);
    let clock = ManualClock::default();
    let engine = SimulatedEngine::new(clock.clone());
    let recommender = recommender(Arc::clone(&catalog));
    let mut player = Player::new(engine, recommender);
    player.set_tracks(Box::new(FakeTracks::playable(catalog.tracks())));
    (TestPlayer::over(player), clock)
}

fn idle() -> (TestPlayer, ManualClock) {
    build(Catalog::default(), |c| Box::new(StaticRecommender::new(c)))
}

/// `night-shift` is tracks 24, 25, 26, 1 and 3; track 24 lasts 375 s.
fn playing(row: usize) -> (TestPlayer, ManualClock) {
    let (mut player, clock) = idle();
    player.play_night_shift(row).unwrap();
    (player, clock)
}

/// The same, with nothing to play once the Queue runs out.
fn finite(row: usize) -> (TestPlayer, ManualClock) {
    let (mut player, clock) = build(Catalog::default(), |_| Box::new(Silent));
    player.play_night_shift(row).unwrap();
    (player, clock)
}

/// A player over a catalog of `count` Tracks, ten seconds each.
fn small(count: u128) -> (TestPlayer, ManualClock) {
    let tracks = (1..=count)
        .map(|n| Track {
            duration_ms: 10_000,
            ..FakeTracks::track(n)
        })
        .collect();
    build(Catalog::of(tracks), |c| Box::new(StaticRecommender::new(c)))
}

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

fn millis(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn track_of(state: &PlayerState) -> u128 {
    state.current.as_ref().unwrap().track.id.as_u128()
}

fn key_of(state: &PlayerState) -> u32 {
    state.current.as_ref().unwrap().key
}

fn autoplaying(state: &PlayerState) -> bool {
    state.current.as_ref().unwrap().autoplay
}

/// Track number and autoplay mark of what is waiting.
fn upcoming(player: &TestPlayer) -> Vec<(u128, bool)> {
    player
        .queue_slice(0, MAX_SLICE)
        .items
        .iter()
        .map(|item| (item.track.id.as_u128(), item.autoplay))
        .collect()
}

fn changed(event: Option<PlayerEvent>) -> PlayerState {
    match event {
        Some(PlayerEvent::Changed(state)) => *state,
        other => panic!("expected a change, got {other:?}"),
    }
}

#[test]
fn restoring_a_queue_stays_paused_without_resolving_or_loading_until_play() {
    let engine = FakeEngine::default();
    let observed = engine.clone();
    let mut player = Player::new(engine, Box::new(Silent));
    player.set_tracks(Box::new(crate::audio::FakeTracks::of(3)));
    let saved = crate::library::SavedQueue {
        history: vec![Uuid::from_u128(1).into()],
        current: Uuid::from_u128(2).into(),
        upcoming: vec![Uuid::from_u128(3).into()],
        position_ms: 12_345,
    };

    let state = player.restore_queue(saved.clone()).unwrap();

    assert_eq!(state.status, PlaybackStatus::Paused);
    assert_eq!((track_of(&state), state.position_ms), (2, 12_345));
    assert_eq!((state.history, state.upcoming), (1, 1));
    assert_eq!(player.saved_queue(), Some(saved));
    assert!(player.due_fetch().is_none());
    assert!(observed.fake().loads.is_empty());

    let state = player.toggle_play().unwrap();

    assert_eq!(state.status, PlaybackStatus::Loading);
    let fetch = player
        .due_fetch()
        .expect("playing asks for the restored stream");
    assert!(observed.fake().loads.is_empty());

    player.finish_fetch(fetch.ticket, Ok(stream())).unwrap();

    assert_eq!(observed.fake().loads, [(stream(), millis(12_345))]);
}

#[test]
fn seeking_a_restored_song_of_unknown_length_is_not_clamped_to_its_start() {
    let tracks = crate::audio::FakeTracks::default();
    tracks.add(crate::catalog::Track {
        duration_ms: 0,
        ..crate::audio::FakeTracks::track(1)
    });
    let mut player = Player::new(FakeEngine::default(), Box::new(Silent));
    player.set_tracks(Box::new(tracks));
    player
        .restore_queue(crate::library::SavedQueue {
            history: vec![],
            current: Uuid::from_u128(1).into(),
            upcoming: vec![],
            position_ms: 60_000,
        })
        .unwrap();

    let state = player.seek(90_000).unwrap();

    assert_eq!(state.position_ms, 90_000);
}

/// Counts how often it is asked, and picks Track 9 once told to.
#[derive(Clone, Default)]
struct Asked {
    times: Arc<std::sync::atomic::AtomicUsize>,
    picks: Arc<std::sync::atomic::AtomicBool>,
}

impl Recommender for Asked {
    fn recommend(&self, _: &[Uuid], _: Uuid, _: &[Uuid]) -> Option<Uuid> {
        use std::sync::atomic::Ordering::SeqCst;
        self.times.fetch_add(1, SeqCst);
        self.picks.load(SeqCst).then_some(Uuid::from_u128(9))
    }
}

#[test]
fn reading_the_state_again_does_not_ask_for_another_recommendation() {
    use std::sync::atomic::Ordering::SeqCst;
    let asked = Asked::default();
    asked.picks.store(true, SeqCst);
    let mut player = Player::new(FakeEngine::default(), Box::new(asked.clone()));
    player.set_tracks(Box::new(crate::audio::FakeTracks::of(9)));
    let state = player
        .play_list(crate::audio::FakeTracks::ids(1), 0)
        .unwrap();
    assert!(state.can_next);
    let times = asked.times.load(SeqCst);

    for _ in 0..50 {
        assert!(player.state().can_next);
    }
    player.set_volume(30).unwrap();

    assert_eq!(asked.times.load(SeqCst), times);

    // A Queue that changed is asked about anew.
    asked.picks.store(false, SeqCst);
    let state = player
        .play_list(crate::audio::FakeTracks::ids(2), 1)
        .unwrap();
    assert!(!state.can_next);
}

#[test]
fn a_recommendation_that_arrives_later_is_seen_without_a_change_to_the_queue() {
    let asked = Asked::default();
    let mut player = Player::new(FakeEngine::default(), Box::new(asked.clone()));
    player.set_tracks(Box::new(crate::audio::FakeTracks::of(9)));
    let state = player
        .play_list(crate::audio::FakeTracks::ids(1), 0)
        .unwrap();
    assert!(!state.can_next);

    asked.picks.store(true, std::sync::atomic::Ordering::SeqCst);

    assert!(player.state().can_next);
}

#[test]
fn a_saved_queue_keeps_which_songs_autoplay_picked_shuffled_or_not() {
    for shuffle in [false, true] {
        for repeat in [Repeat::Off, Repeat::All, Repeat::One] {
            let tracks = crate::audio::FakeTracks::of(8);
            let new = || {
                let engine = FakeEngine::default();
                let mut player = Player::new(engine, Box::new(Silent));
                player.set_tracks(Box::new(tracks.clone()));
                player.queue.set_shuffle(shuffle);
                player.queue.set_repeat(repeat);
                player
            };
            let mut before = new();
            before
                .play_list(crate::audio::FakeTracks::ids(5), 0)
                .unwrap();
            for n in 6..=8 {
                before.queue.append_autoplay(Uuid::from_u128(n));
            }
            // On to a pick, so that history, the current song and what waits
            // are each looked at.
            let pick = before.queue.upcoming().iter().find(|e| e.autoplay);
            before.queue.jump_to(pick.unwrap().key).unwrap();
            let saved = before.saved_queue().unwrap();

            let mut after = new();
            after.restore_queue(saved).unwrap();

            let marks = |entries: &[Entry]| -> Vec<(Uuid, bool)> {
                entries.iter().map(|e| (e.track, e.autoplay)).collect()
            };
            let what = format!("shuffle {shuffle}, {repeat:?}");
            assert_eq!(
                marks(after.queue.history()),
                marks(before.queue.history()),
                "{what}"
            );
            assert_eq!(
                marks(after.queue.upcoming()),
                marks(before.queue.upcoming()),
                "{what}"
            );
            let current = after.queue.current().unwrap();
            assert_eq!(
                (current.track, current.autoplay),
                (Uuid::from_u128(6), true)
            );
            assert!(after.state().current.unwrap().autoplay, "{what}");
        }
    }
}

#[test]
fn previous_on_a_restored_song_past_the_threshold_restarts_it() {
    let engine = FakeEngine::default();
    let mut player = Player::new(engine, Box::new(Silent));
    player.set_tracks(Box::new(crate::audio::FakeTracks::of(3)));
    player
        .restore_queue(crate::library::SavedQueue {
            history: vec![Uuid::from_u128(1).into()],
            current: Uuid::from_u128(2).into(),
            upcoming: vec![Uuid::from_u128(3).into()],
            position_ms: 60_000,
        })
        .unwrap();

    let state = player.previous_track().unwrap();

    assert_eq!((track_of(&state), state.position_ms), (2, 0));
    assert_eq!(state.status, PlaybackStatus::Loading);
}

#[test]
fn playing_a_new_list_discards_the_restored_position() {
    let engine = FakeEngine::default();
    let observed = engine.clone();
    let mut player = Player::new(engine, Box::new(Silent));
    player.set_tracks(Box::new(FakeTracks::of(3)));
    player
        .restore_queue(crate::library::SavedQueue {
            history: vec![Uuid::from_u128(1).into()],
            current: Uuid::from_u128(2).into(),
            upcoming: vec![Uuid::from_u128(3).into()],
            position_ms: 12_345,
        })
        .unwrap();

    let state = player.play_list(FakeTracks::ids(2), 0).unwrap();
    assert_eq!((track_of(&state), state.position_ms), (1, 0));

    let fetch = player.due_fetch().unwrap();
    player.finish_fetch(fetch.ticket, Ok(stream())).unwrap();

    assert_eq!(observed.fake().loads, [(stream(), Duration::ZERO)]);
}

#[test]
fn beginning_a_stream_discards_the_restored_position() {
    let engine = FakeEngine::default();
    let mut player = Player::new(engine, Box::new(Silent));
    player.set_tracks(Box::new(crate::audio::FakeTracks::of(1)));
    player
        .restore_queue(crate::library::SavedQueue {
            history: vec![],
            current: Uuid::from_u128(1).into(),
            upcoming: vec![],
            position_ms: 12_345,
        })
        .unwrap();

    let (_, state) = player.begin_stream(
        SourceRef::youtube("dQw4w9WgXcQ"),
        TrackRow::untagged("New stream".to_owned()),
    );

    assert_eq!(state.position_ms, 0);
}

#[test]
fn playing_standalone_media_discards_the_restored_position() {
    let engine = FakeEngine::default();
    let observed = engine.clone();
    let mut player = Player::new(engine, Box::new(Silent));
    player.set_tracks(Box::new(crate::audio::FakeTracks::of(1)));
    player
        .restore_queue(crate::library::SavedQueue {
            history: vec![],
            current: Uuid::from_u128(1).into(),
            upcoming: vec![],
            position_ms: 12_345,
        })
        .unwrap();

    let state = player.play_media(
        Media::File("new.wav".into()),
        TrackRow::untagged("New file".to_owned()),
    );

    assert_eq!(state.position_ms, 0);
    assert_eq!(observed.fake().loads.last().unwrap().1, Duration::ZERO);
}

#[test]
fn seeking_a_restored_queue_keeps_it_paused_and_unloaded() {
    let engine = FakeEngine::default();
    let observed = engine.clone();
    let mut player = Player::new(engine, Box::new(Silent));
    player.set_tracks(Box::new(crate::audio::FakeTracks::of(1)));
    player
        .restore_queue(crate::library::SavedQueue {
            history: vec![],
            current: Uuid::from_u128(1).into(),
            upcoming: vec![],
            position_ms: 12_345,
        })
        .unwrap();

    let state = player.seek(25_000).unwrap();

    assert_eq!(
        (state.status, state.position_ms),
        (PlaybackStatus::Paused, 25_000)
    );
    assert!(player.due_fetch().is_none());
    assert!(observed.fake().loads.is_empty());
}

#[test]
fn starts_idle() {
    let state = idle().0.state();

    assert_eq!(state.status, PlaybackStatus::Idle);
    assert_eq!(state.current, None);
    assert_eq!(state.volume, 80);
    assert_eq!((state.position_ms, state.duration_ms), (0, 0));
    assert_eq!((state.upcoming, state.can_next), (0, false));
}

#[test]
fn playing_a_row_queues_the_collection() {
    let (mut player, _) = idle();

    let state = player.play_night_shift(1).unwrap();

    assert_eq!(track_of(&state), 25);
    assert_eq!(state.status, PlaybackStatus::Playing);
    assert_eq!((state.position_ms, state.duration_ms), (0, 248_000));
    assert_eq!(state.upcoming, 3);
    assert!(!autoplaying(&state));
    assert_eq!(upcoming(&player), [(26, false), (1, false), (3, false)]);
    assert_eq!(player.state(), state);
}

#[test]
fn clicking_the_playing_row_restarts_it() {
    let (mut player, clock) = playing(0);
    clock.advance(secs(10));

    let state = player.play_night_shift(0).unwrap();

    assert_eq!((track_of(&state), state.position_ms), (24, 0));
}

#[test]
fn a_start_outside_the_list_changes_nothing() {
    let (mut player, _) = playing(1);
    let before = player.state();

    assert_eq!(
        player.play_night_shift(5),
        Err(PlayerError::Queue(QueueError::OutOfRange {
            index: 5,
            len: 5
        }))
    );

    assert_eq!(player.state(), before);
}

#[test]
fn toggle_pauses_and_resumes_in_place() {
    let (mut player, clock) = playing(0);
    clock.advance(secs(5));

    let paused = player.toggle_play().unwrap();
    clock.advance(secs(10));
    let resumed = player.toggle_play().unwrap();

    assert_eq!(
        (paused.status, paused.position_ms),
        (PlaybackStatus::Paused, 5_000)
    );
    assert_eq!(
        (resumed.status, resumed.position_ms),
        (PlaybackStatus::Playing, 5_000)
    );
    assert!(resumed.revision > paused.revision);
}

#[test]
fn idle_transport_does_nothing() {
    let (mut player, _) = idle();

    assert_eq!(player.toggle_play(), None);
    assert_eq!(player.next_track(), None);
    assert_eq!(player.previous_track(), None);
    assert_eq!(player.seek(1_000), None);
    assert_eq!(player.seek_by(1_000), None);
    assert_eq!(player.on_engine_event(EngineEvent::Ended), None);
    assert_eq!(player.state().revision, 0);
}

#[test]
fn seek_clamps_to_the_track() {
    let (mut player, _) = playing(0);

    assert_eq!(player.seek(10_000).unwrap().position_ms, 10_000);
    assert_eq!(player.seek(-5).unwrap().position_ms, 0);
    assert_eq!(player.seek(999_999_999).unwrap().position_ms, 375_000);
}

#[test]
fn seeking_to_where_it_is_changes_nothing() {
    let (mut player, _) = playing(0);

    assert_eq!(player.seek(0), None);
    assert_eq!(player.seek_by(-5_000), None);
}

#[test]
fn seek_by_uses_the_true_position() {
    let (mut player, clock) = playing(0);
    clock.advance(millis(10_700));

    assert_eq!(player.seek_by(5_000).unwrap().position_ms, 15_700);
    assert_eq!(player.seek_by(i64::MIN).unwrap().position_ms, 0);
    assert_eq!(player.seek_by(i64::MAX).unwrap().position_ms, 375_000);
}

#[test]
fn seeking_to_the_end_ends_the_track_once_it_plays() {
    let (mut player, _) = playing(0);
    player.toggle_play();
    player.seek(375_000);
    assert_eq!((player.next_wake(), player.tick()), (None, None));

    player.toggle_play();

    assert_eq!(player.next_wake(), Some(Duration::ZERO));
    assert_eq!(track_of(&changed(player.tick())), 25);
}

#[test]
fn volume_clamps_and_repeats_stay_quiet() {
    let (mut player, _) = idle();

    assert_eq!(player.set_volume(-1).unwrap().volume, 0);
    assert_eq!(player.set_volume(300).unwrap().volume, 100);
    assert_eq!(player.set_volume(100), None);
    assert_eq!(player.change_volume(-5).unwrap().volume, 95);
    assert_eq!(player.change_volume(i64::MAX).unwrap().volume, 100);
    assert_eq!(player.change_volume(5), None);
    assert_eq!(player.change_volume(i64::MIN).unwrap().volume, 0);
    assert_eq!(player.state().status, PlaybackStatus::Idle);
}

#[test]
fn next_plays_the_following_entry_even_when_paused() {
    let (mut player, clock) = playing(1);
    clock.advance(secs(5));
    player.toggle_play();

    let state = player.next_track().unwrap();

    assert_eq!(track_of(&state), 26);
    assert_eq!(
        (state.status, state.position_ms),
        (PlaybackStatus::Playing, 0)
    );
}

#[test]
fn next_on_the_last_entry_does_nothing_without_a_recommendation() {
    let (mut player, clock) = finite(4);
    clock.advance(secs(5));
    let before = player.state();

    assert_eq!(player.next_track(), None);

    assert_eq!(player.state(), before);
    assert!(!before.can_next);
}

#[test]
fn previous_after_three_seconds_restarts() {
    let (mut player, clock) = playing(1);
    let key = key_of(&player.state());
    clock.advance(millis(3_001));

    let state = player.previous_track().unwrap();

    assert_eq!((key_of(&state), state.position_ms), (key, 0));
}

#[test]
fn previous_at_three_seconds_goes_back() {
    let (mut player, clock) = playing(1);
    clock.advance(millis(3_000));
    player.toggle_play();

    let state = player.previous_track().unwrap();

    assert_eq!(track_of(&state), 24);
    assert_eq!(
        (state.status, state.position_ms),
        (PlaybackStatus::Playing, 0)
    );
}

#[test]
fn previous_on_the_first_entry_restarts_it() {
    let (mut player, clock) = playing(0);
    let key = key_of(&player.state());
    clock.advance(secs(1));

    let state = player.previous_track().unwrap();

    assert_eq!((key_of(&state), state.position_ms), (key, 0));
}

#[test]
fn a_finished_track_advances_and_keeps_playing() {
    let (mut player, clock) = playing(0);
    clock.advance(secs(375));

    let state = changed(player.tick());

    assert_eq!(track_of(&state), 25);
    assert_eq!(
        (state.status, state.position_ms),
        (PlaybackStatus::Playing, 0)
    );
}

#[test]
fn the_last_track_ends_and_can_replay_without_a_recommendation() {
    let (mut player, clock) = finite(4);
    let key = key_of(&player.state());
    clock.advance(secs(1_000));

    let ended = changed(player.tick());

    assert_eq!(
        (ended.status, ended.position_ms),
        (PlaybackStatus::Ended, ended.duration_ms)
    );
    assert_eq!(key_of(&ended), key);
    assert_eq!(player.next_wake(), None);
    assert_eq!(
        player.toggle_play().map(|s| s.status),
        Some(PlaybackStatus::Playing)
    );
}

#[test]
fn a_late_wake_advances_one_track_only() {
    let (mut player, clock) = playing(0);
    clock.advance(secs(3_600));

    let state = changed(player.tick());

    assert_eq!((track_of(&state), state.position_ms), (25, 0));
    assert_eq!(player.tick(), None);
}

#[test]
fn a_tick_reports_each_second_once() {
    let (mut player, clock) = playing(0);
    let revision = player.state().revision;
    assert_eq!(player.tick(), None);

    clock.advance(millis(1_000));
    assert_eq!(
        player.tick(),
        Some(PlayerEvent::Position(PlayerPosition {
            revision,
            position_ms: 1_000
        }))
    );
    clock.advance(millis(100));
    assert_eq!(player.tick(), None);
    assert_eq!(player.state().revision, revision);
}

#[test]
fn position_ticks_do_not_wake_queue_persistence() {
    let (mut player, clock) = playing(0);
    let wake_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let woke = Arc::clone(&wake_count);
    player.on_change(move || {
        woke.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    });
    clock.advance(secs(1));

    assert!(matches!(player.tick(), Some(PlayerEvent::Position(_))));
    assert_eq!(wake_count.load(std::sync::atomic::Ordering::Relaxed), 0);

    player.enqueue(Uuid::from_u128(3), Placement::Last).unwrap();
    assert_eq!(wake_count.load(std::sync::atomic::Ordering::Relaxed), 1);
}

#[test]
fn a_tick_skips_the_second_a_command_just_sent() {
    let (mut player, _) = playing(0);

    player.seek(5_000);

    assert_eq!(player.tick(), None);
}

#[test]
fn a_paused_player_never_asks_to_be_woken() {
    let (mut player, _) = idle();
    assert_eq!(player.next_wake(), None);

    player.play_night_shift(0).unwrap();
    assert_eq!(player.next_wake(), Some(secs(1)));
    player.toggle_play();

    assert_eq!(player.next_wake(), None);
}

#[test]
fn moving_an_entry_changes_what_plays_next() {
    let (mut player, _) = playing(0);
    let before = player.state();
    let items = player.queue_slice(0, 10).items;

    let moved = player
        .move_queue_entry(items[3].key, Some(items[0].key))
        .unwrap()
        .unwrap();

    assert!(moved.queue_revision > before.queue_revision);
    assert!(moved.revision > before.revision);
    assert_eq!(track_of(&player.next_track().unwrap()), 3);
}

#[test]
fn a_move_that_changes_nothing_or_names_no_entry() {
    let (mut player, _) = playing(0);
    let last = player.queue_slice(0, 10).items[3].key;

    assert_eq!(player.move_queue_entry(last, None), Ok(None));
    assert_eq!(
        player.move_queue_entry(999, None),
        Err(PlayerError::Queue(QueueError::UnknownEntry { key: 999 }))
    );
}

/// A player whose Queue holds 5,000 songs, the first playing.
fn long() -> TestPlayer {
    let tracks = (1..=5_000).map(FakeTracks::track).collect();
    let (mut player, _) = build(Catalog::of(tracks), |_| Box::new(Silent));
    player.play(FakeTracks::ids(5_000), 0).unwrap();
    player
}

#[test]
fn a_queue_slice_is_only_the_window() {
    let player = long();

    let slice = player.queue_slice(100, 30);

    assert_eq!(
        (slice.offset, slice.total, slice.items.len()),
        (100, 4_999, 30)
    );
    assert_eq!(slice.items[0].track.id.as_u128(), 102);
    assert_eq!(slice.queue_revision, player.state().queue_revision);
}

#[test]
fn a_queue_slice_is_capped_and_safe_past_the_end() {
    assert_eq!(idle().0.queue_slice(0, 10).total, 0);
    let player = long();

    assert_eq!(player.queue_slice(0, usize::MAX).items.len(), 200);
    for offset in [9_999, usize::MAX] {
        let slice = player.queue_slice(offset, 10);
        assert_eq!((slice.items.len(), slice.total), (0, 4_999));
    }
}

#[test]
fn state_stays_small_for_a_huge_queue() {
    let state = long().state();

    assert_eq!(state.upcoming, 4_999);
    assert!(serde_json::to_vec(&state).unwrap().len() < 1_024);
}

// Autoplay.

#[test]
fn the_last_entry_can_go_next_when_there_is_a_recommendation() {
    let (player, _) = playing(4);

    let state = player.state();

    assert!(state.can_next);
    assert_eq!(state.upcoming, 0);
}

#[test]
fn next_on_the_last_entry_continues_with_a_recommendation() {
    let (mut player, _) = playing(4);
    player.toggle_play();
    let before = player.state();

    let state = player.next_track().unwrap();

    assert!(autoplaying(&state));
    assert_eq!(
        (state.status, state.position_ms),
        (PlaybackStatus::Playing, 0)
    );
    // Track 3 is by Mira Sol, like track 1, which was heard just before.
    // Track 2 is the first of that artist's that was not.
    assert_eq!(track_of(&state), 2);
    assert_eq!((state.upcoming, state.can_next), (AUTOPLAY_AHEAD, true));
    assert!(state.queue_revision > before.queue_revision);
    assert!(upcoming(&player).iter().all(|(_, autoplay)| *autoplay));
}

#[test]
fn the_last_track_ending_continues_with_a_recommendation() {
    let (mut player, clock) = playing(4);
    clock.advance(secs(1_000));

    let state = changed(player.tick());

    assert!(autoplaying(&state));
    assert_eq!(
        (state.status, state.position_ms),
        (PlaybackStatus::Playing, 0)
    );
    assert_eq!(state.upcoming, 5);
}

#[test]
fn autoplay_keeps_five_picks_waiting_without_repeats() {
    let (mut player, _) = playing(4);
    let mut heard: Vec<u128> = vec![24, 25, 26, 1, 3];

    for _ in 0..100 {
        let state = player.next_track().unwrap();
        let current = track_of(&state);
        let waiting = upcoming(&player);

        let mut recent = heard.iter().rev().take(RECENT_HISTORY);
        assert!(!recent.any(|heard| *heard == current));
        assert_eq!(waiting.len(), 5);
        assert!(
            waiting
                .iter()
                .all(|&(track, autoplay)| { autoplay && track != current && track < 10_000 })
        );
        let mut distinct: Vec<u128> = waiting.iter().map(|w| w.0).collect();
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(distinct.len(), 5);
        heard.push(current);
    }
}

#[test]
fn the_next_pick_is_the_one_that_was_waiting() {
    let (mut player, _) = playing(4);
    player.next_track();
    let waiting = upcoming(&player)[0].0;

    assert_eq!(track_of(&player.next_track().unwrap()), waiting);
}

#[test]
fn autoplay_picks_the_same_way_every_time() {
    let run = || {
        let (mut player, _) = playing(4);
        (0..10)
            .map(|_| track_of(&player.next_track().unwrap()))
            .collect::<Vec<_>>()
    };

    assert_eq!(run(), run());
}

#[test]
fn going_back_keeps_the_picks_and_adds_none() {
    let (mut player, _) = playing(4);
    let pick = track_of(&player.next_track().unwrap());
    let waiting = upcoming(&player);

    let back = player.previous_track().unwrap();

    assert_eq!((track_of(&back), autoplaying(&back)), (3, false));
    assert_eq!(back.upcoming, 6);
    assert_eq!(track_of(&player.next_track().unwrap()), pick);
    assert_eq!(upcoming(&player), waiting);
}

#[test]
fn a_new_collection_drops_the_picks() {
    let (mut player, _) = playing(4);
    player.next_track();

    let state = player.play_night_shift(0).unwrap();

    assert_eq!(state.upcoming, 4);
    assert!(upcoming(&player).iter().all(|(_, autoplay)| !autoplay));
}

#[test]
fn a_two_track_catalog_never_stops_or_repeats_at_once() {
    let (mut player, _) = small(2);
    player.play(vec![Uuid::from_u128(1)], 0).unwrap();

    let heard: Vec<u128> = (0..6)
        .map(|_| track_of(&player.next_track().unwrap()))
        .collect();

    assert_eq!(heard, [2, 1, 2, 1, 2, 1]);
}

#[test]
fn a_one_track_catalog_stops_at_its_end() {
    let (mut player, clock) = small(1);
    let started = player.play(vec![Uuid::from_u128(1)], 0).unwrap();
    assert!(!started.can_next);
    assert_eq!(player.next_track(), None);
    clock.advance(secs(10));

    let ended = changed(player.tick());

    assert_eq!(
        (ended.status, ended.position_ms),
        (PlaybackStatus::Ended, 10_000)
    );
    assert_eq!((ended.upcoming, ended.can_next), (0, false));
}

#[test]
fn an_empty_catalog_stays_idle() {
    let (mut player, _) = small(0);

    assert_eq!(
        player.play(Vec::new(), 0),
        Err(PlayerError::Queue(QueueError::OutOfRange {
            index: 0,
            len: 0
        }))
    );
    assert_eq!(player.next_track(), None);
    assert_eq!(player.state().status, PlaybackStatus::Idle);
    assert!(!player.state().can_next);
}

#[test]
fn a_failed_autoplay_entry_is_reported_to_the_recommender() {
    use std::sync::Mutex;

    struct Remember(Arc<Mutex<Vec<Uuid>>>);
    impl Recommender for Remember {
        fn recommend(&self, _: &[Uuid], _: Uuid, _: &[Uuid]) -> Option<Uuid> {
            None
        }

        fn failed_pick(&self, id: Uuid) {
            self.0.lock().unwrap().push(id);
        }
    }

    let failed = Arc::new(Mutex::new(Vec::new()));
    let (mut player, _) = build(Catalog::default(), |_| {
        Box::new(Remember(Arc::clone(&failed)))
    });
    player.play_night_shift(4).unwrap();
    let dead = Uuid::from_u128(999_999);
    player.queue.append_autoplay(dead);

    player.next_track();

    assert_eq!(*failed.lock().unwrap(), [dead]);
}

#[test]
fn recommendation_does_not_look_up_the_pick() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Pick(Uuid);
    impl Recommender for Pick {
        fn recommend(&self, _: &[Uuid], _: Uuid, _: &[Uuid]) -> Option<Uuid> {
            Some(self.0)
        }
    }

    struct CountingLookup(Arc<AtomicUsize>);
    impl TrackLookup for CountingLookup {
        fn track(&self, _: Uuid) -> Option<Track> {
            self.0.fetch_add(1, Ordering::Relaxed);
            None
        }
    }

    let pick = Uuid::from_u128(999_999);
    let (mut player, _) = build(Catalog::default(), |_| Box::new(Pick(pick)));
    player.play_night_shift(4).unwrap();
    let lookups = Arc::new(AtomicUsize::new(0));
    player.set_tracks(Box::new(CountingLookup(Arc::clone(&lookups))));

    assert_eq!(player.recommendation(), Some(pick));
    assert_eq!(lookups.load(Ordering::Relaxed), 0);
}

/// A player over an engine the test drives, with a song being resolved.
fn resolving() -> (Player<FakeEngine>, FakeEngine, u32) {
    let engine = FakeEngine::default();
    let mut player = Player::new(engine.clone(), Box::new(Silent));
    let row = TrackRow::untagged("Paper".to_owned());
    let (key, _) = player.begin_stream(SourceRef::youtube("dQw4w9WgXcQ"), row);
    (player, engine, key)
}

fn stream() -> Media {
    Media::Stream {
        url: "https://a.googlevideo.com/x".to_owned(),
        headers: Vec::new(),
        expires_at: None,
    }
}

#[test]
fn a_chosen_stream_shows_as_loading_and_loads_nothing_yet() {
    let (mut player, engine, key) = resolving();

    let state = player.state();

    assert_eq!(state.status, PlaybackStatus::Loading);
    assert_eq!(state.current.unwrap().track.title, "Paper");
    assert!(!state.can_next && !state.can_previous);
    assert!(player.awaits(key));
    assert_eq!(engine.fake().stops, 1);
    assert!(engine.fake().loads.is_empty());
    // The old media's last events are not about this song.
    assert_eq!(player.on_engine_event(EngineEvent::Failed), None);
    assert_eq!(player.on_engine_event(EngineEvent::Ended), None);
    assert_eq!(player.seek(1_000), None);
}

#[test]
fn a_resolved_stream_is_loaded_and_plays() {
    let (mut player, engine, key) = resolving();

    let state = player.finish_stream(key, Ok(stream())).unwrap();

    assert_eq!(state.status, PlaybackStatus::Loading);
    assert_eq!(engine.fake().loads, [(stream(), Duration::ZERO)]);
    assert!(engine.fake().playing);
    let loaded = changed(player.on_engine_event(EngineEvent::Loaded));
    assert_eq!(loaded.status, PlaybackStatus::Playing);
}

#[test]
fn a_pause_while_loading_is_kept() {
    let (mut player, engine, key) = resolving();
    player.toggle_play().unwrap();

    let state = player.finish_stream(key, Ok(stream())).unwrap();

    assert_eq!(state.status, PlaybackStatus::Paused);
    assert!(!engine.fake().playing);
}

#[test]
fn only_the_newest_choice_is_loaded() {
    let (mut player, engine, old) = resolving();
    let row = TrackRow::untagged("Newer".to_owned());
    let (new, _) = player.begin_stream(SourceRef::youtube("aaaaaaaaaaa"), row);

    assert!(!player.awaits(old));
    assert_eq!(player.finish_stream(old, Ok(stream())), None);
    assert_eq!(player.finish_stream(old, Err("no".to_owned())), None);
    assert!(engine.fake().loads.is_empty());
    assert!(player.finish_stream(new, Ok(stream())).is_some());
}

#[test]
fn a_failed_resolve_says_why_and_can_be_asked_for_again() {
    let (mut player, engine, key) = resolving();
    assert_eq!(player.failed_stream(), None);

    let reason = "this song is unavailable".to_owned();
    let state = player.finish_stream(key, Err(reason)).unwrap();

    assert_eq!(state.status, PlaybackStatus::Error);
    assert_eq!(
        state.error.as_deref(),
        Some("Lumen could not play “Paper”: this song is unavailable.")
    );
    assert_eq!(player.failed_stream().unwrap().0.id, "dQw4w9WgXcQ");
    assert_eq!(player.toggle_play(), None);
    assert!(engine.fake().loads.is_empty());
}

/// A search hit playing by itself, 7 seconds in. The library knows tracks 1 to
/// `count`.
fn playing_alone(count: u128, n: u128) -> (Player<FakeEngine>, FakeEngine) {
    let engine = FakeEngine::default();
    let observed = engine.clone();
    let mut player = Player::new(engine, Box::new(Silent));
    player.set_tracks(Box::new(crate::audio::FakeTracks::of(count)));
    play_alone(&mut player, n);
    observed.fake().position = secs(7);
    (player, observed)
}

fn play_alone(player: &mut Player<FakeEngine>, n: u128) {
    let track = crate::audio::FakeTracks::track(n);
    let (key, _) = player.begin_stream(track.sources[0].clone(), TrackRow::from(&track));
    player.finish_stream(key, Ok(stream())).unwrap();
    player.on_engine_event(EngineEvent::Loaded).unwrap();
}

fn alone(n: u128, position_ms: u64) -> crate::library::SavedQueue {
    crate::library::SavedQueue {
        history: vec![],
        current: Uuid::from_u128(n).into(),
        upcoming: vec![],
        position_ms,
    }
}

#[test]
fn a_direct_play_is_saved_as_the_current_song_with_its_position() {
    let (player, _) = playing_alone(1, 1);

    assert_eq!(player.saved_queue(), Some(alone(1, 7_000)));
    let (_, playing, saved) = player.queue_persistence_snapshot();
    assert!(playing, "the position is saved while it plays");
    assert!(saved.is_some());
}

#[test]
fn a_direct_play_after_a_restored_queue_replaces_it() {
    let engine = FakeEngine::default();
    let mut player = Player::new(engine, Box::new(Silent));
    player.set_tracks(Box::new(crate::audio::FakeTracks::of(3)));
    player.restore_queue(alone(1, 12_345)).unwrap();

    play_alone(&mut player, 2);

    assert_eq!(player.saved_queue(), Some(alone(2, 0)));
}

#[test]
fn a_restored_direct_play_waits_paused_for_play() {
    let (before, _) = playing_alone(1, 1);
    let saved = before.saved_queue().unwrap();
    let engine = FakeEngine::default();
    let observed = engine.clone();
    let mut player = Player::new(engine, Box::new(Silent));
    player.set_tracks(Box::new(crate::audio::FakeTracks::of(1)));

    let state = player.restore_queue(saved).unwrap();

    assert_eq!(
        (state.status, track_of(&state), state.position_ms),
        (PlaybackStatus::Paused, 1, 7_000)
    );
    assert!(player.due_fetch().is_none());
    assert!(observed.fake().loads.is_empty());
}

#[test]
fn nothing_current_saves_no_queue() {
    let (player, _) = idle();

    assert_eq!(player.saved_queue(), None);
}

#[test]
fn a_later_play_command_overtakes_a_press_that_still_waits() {
    type Command = fn(&mut TestPlayer);
    let later: [Command; 5] = [
        |player| {
            player.next_track();
        },
        |player| {
            player.previous_track();
        },
        |player| {
            let key = player.queue_slice(0, 1).items[0].key;
            player.jump_to_entry(key).unwrap();
        },
        |player| {
            player.claim_radio();
        },
        |player| {
            player.claim_press();
        },
    ];
    for command in later {
        let (mut player, _) = playing(0);
        let press = player.claim_press();
        assert!(player.is_latest_press(press));

        command(&mut player);

        assert!(!player.is_latest_press(press));
    }
}

#[test]
fn what_the_player_does_by_itself_overtakes_no_press() {
    let (mut player, clock) = playing(0);
    let press = player.claim_press();

    clock.advance(secs(376));
    player.tick();

    assert_eq!(track_of(&player.state()), 25);
    assert!(player.is_latest_press(press));
}

#[test]
fn a_song_playing_by_itself_is_ahead_as_the_library_would_keep_it() {
    let (player, _) = playing_alone(1, 1);

    let (alone, ids) = player.songs_ahead();

    assert_eq!(alone, player.current_track());
    assert_eq!(alone.map(|track| track.id), Some(Uuid::from_u128(1)));
    assert!(ids.is_empty());
}
