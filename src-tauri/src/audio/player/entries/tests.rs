//! Queued library Tracks over a fake engine, a clock moved by hand and no
//! network: what the Queue asks to have resolved, and when.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;
use crate::audio::{EngineError, FakeEngine, FakeTracks, QueueSlice};
use crate::catalog::{SourceKind, SourceRef, Track, TrackRow, Unplayable};
use crate::library::EndReason;
use crate::sources::youtube::testing::FakeClock;

const NOW_S: u64 = 1_700_000_000;

/// The Recommender has nothing to offer.
struct Silent;

impl Recommender for Silent {
    fn recommend(&self, _: &[Uuid], _: Uuid, _: &[Uuid]) -> Option<Uuid> {
        None
    }
}

/// Offers one library Track, once.
struct Offers(Uuid);

impl Recommender for Offers {
    fn recommend(&self, _: &[Uuid], current: Uuid, upcoming: &[Uuid]) -> Option<Uuid> {
        (current != self.0 && !upcoming.contains(&self.0)).then_some(self.0)
    }
}

struct Rig {
    player: Player<FakeEngine>,
    engine: FakeEngine,
    tracks: FakeTracks,
}

fn rig_with(count: u128, recommender: Box<dyn Recommender>) -> Rig {
    let engine = FakeEngine::default();
    let tracks = FakeTracks::of(count);
    let mut player =
        Player::new(engine.clone(), recommender).with_clock(FakeClock::at(NOW_S * 1_000));
    player.set_tracks(Box::new(tracks.clone()));
    Rig {
        player,
        engine,
        tracks,
    }
}

fn rig(count: u128) -> Rig {
    rig_with(count, Box::new(Silent))
}

fn stream(video: &str) -> Media {
    Media::Stream {
        url: format!("https://a.googlevideo.com/{video}"),
        headers: Vec::new(),
        expires_at: Some(NOW_S + 21_600),
    }
}

fn no_stream(skip: bool) -> NoStream {
    NoStream {
        reason: "this song is unavailable".to_owned(),
        retry: false,
        skip,
        counts: true,
    }
}

fn title(state: &PlayerState) -> &str {
    &state.current.as_ref().unwrap().track.title
}

impl Rig {
    /// The video the watcher is asked to resolve, if one is due.
    fn due(&mut self) -> Option<(u32, String)> {
        self.player.due_fetch().map(|f| (f.ticket, f.source.id))
    }

    /// The due fetch resolves, and the engine opens the stream.
    fn open(&mut self) -> PlayerState {
        let (ticket, video) = self.due().expect("a fetch is due");
        self.player
            .finish_fetch(ticket, Ok(stream(&video)))
            .unwrap();
        self.engine.fake().duration = Duration::from_secs(200);
        match self.player.on_engine_event(EngineEvent::Loaded) {
            Some(PlayerEvent::Changed(state)) => *state,
            other => panic!("expected a change, got {other:?}"),
        }
    }

    /// The song plays to its end.
    fn end(&mut self) -> PlayerState {
        self.engine.fake().position = Duration::from_secs(200);
        match self.player.on_engine_event(EngineEvent::Ended) {
            Some(PlayerEvent::Changed(state)) => *state,
            other => panic!("expected a change, got {other:?}"),
        }
    }
}

#[test]
fn playing_row_n_of_a_long_list_makes_it_current_with_the_rest_upcoming() {
    let mut rig = rig(5_000);

    let state = rig.player.play_list(FakeTracks::ids(5_000), 1_234).unwrap();

    assert_eq!(title(&state), "Track 1235");
    assert_eq!(state.status, PlaybackStatus::Loading);
    assert_eq!((state.history, state.upcoming), (1_234, 5_000 - 1_235));
    let slice = rig.player.queue_slice(0, 3);
    let titles: Vec<_> = slice.items.iter().map(|i| i.track.title.as_str()).collect();
    assert_eq!(titles, ["Track 1236", "Track 1237", "Track 1238"]);
    assert_eq!(slice.total, 5_000 - 1_235);
    // Only the current entry is asked for, and nothing is loaded before it is.
    assert_eq!(rig.due().unwrap().1, "v1235");
    assert_eq!(rig.due(), None);
    assert!(rig.engine.fake().loads.is_empty());
    // Nothing per row travels with the state.
    assert!(serde_json::to_string(&state).unwrap().len() < 1_000);
}

#[test]
fn a_resolved_entry_loads_and_plays() {
    let mut rig = rig(3);
    rig.player.play_list(FakeTracks::ids(3), 0).unwrap();

    let state = rig.open();

    assert_eq!(state.status, PlaybackStatus::Playing);
    assert_eq!(rig.engine.fake().loads.len(), 1);
    assert!(rig.engine.fake().playing);
    assert!(state.can_next && state.can_previous);
}

#[test]
fn the_end_of_a_song_moves_to_the_next_entry_and_asks_for_that_one_only() {
    let mut rig = rig(3);
    rig.player.play_list(FakeTracks::ids(3), 0).unwrap();
    rig.open();

    let state = rig.end();

    assert_eq!(title(&state), "Track 2");
    assert_eq!(state.status, PlaybackStatus::Loading);
    assert_eq!((state.history, state.upcoming), (1, 1));
    assert_eq!(rig.due().unwrap().1, "v2");
    assert_eq!(rig.due(), None);
}

#[test]
fn next_and_previous_move_through_the_list() {
    let mut rig = rig(3);
    rig.player.play_list(FakeTracks::ids(3), 1).unwrap();
    rig.open();

    let next = rig.player.next_track().unwrap();
    assert_eq!(title(&next), "Track 3");
    assert_eq!(rig.due().unwrap().1, "v3");
    rig.player
        .finish_fetch(rig.player.tickets, Ok(stream("v3")));
    rig.engine.fake().position = Duration::from_secs(1);

    let back = rig.player.previous_track().unwrap();

    assert_eq!(title(&back), "Track 2");
    assert_eq!(rig.due().unwrap().1, "v2");
}

#[test]
fn the_last_entry_ending_stays_put_ended_without_a_recommendation() {
    let mut rig = rig(2);
    rig.player.play_list(FakeTracks::ids(2), 1).unwrap();
    rig.open();

    let state = rig.end();

    assert_eq!(title(&state), "Track 2");
    assert_eq!(state.status, PlaybackStatus::Ended);
    assert!(!state.can_next);
}

#[test]
fn a_recommendation_goes_on_after_the_last_entry() {
    let mut rig = rig_with(3, Box::new(Offers(Uuid::from_u128(99))));
    rig.tracks.add(FakeTracks::track(99));
    rig.player.play_list(FakeTracks::ids(2), 1).unwrap();
    rig.open();

    let state = rig.end();

    assert_eq!(title(&state), "Track 99");
    assert!(state.current.as_ref().unwrap().autoplay);
    assert_eq!(rig.due().unwrap().1, "v99");
}

#[test]
fn a_song_that_cannot_be_resolved_is_skipped_with_a_notice_and_the_next_one_plays() {
    let mut rig = rig(3);
    rig.player.play_list(FakeTracks::ids(3), 0).unwrap();
    let (ticket, _) = rig.due().unwrap();

    let state = rig
        .player
        .finish_fetch(ticket, Err(no_stream(true)))
        .unwrap();

    assert_eq!(title(&state), "Track 2");
    assert_eq!(state.status, PlaybackStatus::Loading);
    let skipped = state.skipped.unwrap();
    assert_eq!(
        skipped.message,
        "Lumen skipped “Track 1”: this song is unavailable."
    );
    assert_eq!(rig.due().unwrap().1, "v2");
}

#[test]
fn a_problem_with_the_account_stops_instead_of_skipping() {
    let mut rig = rig(3);
    rig.player.play_list(FakeTracks::ids(3), 0).unwrap();
    let (ticket, _) = rig.due().unwrap();

    let state = rig
        .player
        .finish_fetch(ticket, Err(no_stream(false)))
        .unwrap();

    assert_eq!(title(&state), "Track 1");
    assert_eq!(state.status, PlaybackStatus::Error);
    assert_eq!(state.skipped, None);
    assert_eq!(rig.due(), None);
}

#[test]
fn a_paused_song_that_cannot_be_resolved_stays_put_instead_of_starting_the_next_one() {
    let mut rig = rig(3);
    rig.player.play_list(FakeTracks::ids(3), 0).unwrap();
    let (ticket, _) = rig.due().unwrap();
    let paused = rig.player.toggle_play().unwrap();
    assert_eq!(paused.status, PlaybackStatus::Paused);

    let state = rig
        .player
        .finish_fetch(ticket, Err(no_stream(true)))
        .unwrap();

    assert_eq!(title(&state), "Track 1");
    assert_eq!(state.status, PlaybackStatus::Error);
    assert!(state.error.unwrap().contains("this song is unavailable"));
    assert_eq!(state.skipped, None);
    assert!(!rig.engine.fake().playing);
    assert_eq!((state.history, state.upcoming), (0, 2));
    assert_eq!(rig.due(), None);
}

#[test]
fn giving_up_on_an_entry_skips_only_while_it_is_to_play() {
    let mut rig = rig(3);
    rig.player.play_list(FakeTracks::ids(3), 0).unwrap();
    rig.player.toggle_play();

    rig.player.give_up_on_entry("it broke");
    let state = rig.player.state();
    assert_eq!(title(&state), "Track 1");
    assert_eq!(state.status, PlaybackStatus::Error);

    rig.player.play_list(FakeTracks::ids(3), 0).unwrap();
    rig.player.give_up_on_entry("it broke");
    assert_eq!(title(&rig.player.state()), "Track 2");
}

#[test]
fn the_last_entry_failing_has_nowhere_to_skip_to() {
    let mut rig = rig(2);
    rig.player.play_list(FakeTracks::ids(2), 1).unwrap();
    let (ticket, _) = rig.due().unwrap();

    let state = rig
        .player
        .finish_fetch(ticket, Err(no_stream(true)))
        .unwrap();

    assert_eq!(title(&state), "Track 2");
    assert_eq!(state.status, PlaybackStatus::Error);
    assert!(state.error.unwrap().contains("Track 2"));
}

#[test]
fn skipping_stops_after_five_in_a_row() {
    let mut rig = rig(20);
    rig.player.play_list(FakeTracks::ids(20), 0).unwrap();
    let mut last = None;

    for _ in 0..6 {
        let (ticket, _) = rig.due().unwrap();
        last = rig.player.finish_fetch(ticket, Err(no_stream(true)));
    }

    let state = last.unwrap();
    assert_eq!(title(&state), "Track 6");
    assert_eq!(state.status, PlaybackStatus::Error);
    assert_eq!(rig.due(), None);
}

/// Song `n` as an import leaves it when nothing matches it.
fn unmatched(rig: &Rig, n: u128) {
    let mut song = FakeTracks::track(n);
    song.sources = vec![SourceRef {
        kind: SourceKind::Spotify,
        id: format!("s{n}"),
    }];
    rig.tracks.add(song);
}

#[test]
fn a_soundcloud_song_asks_for_its_own_stream() {
    let mut rig = rig(2);
    let mut song = FakeTracks::track(1);
    song.sources = vec![SourceRef::soundcloud("1")];
    rig.tracks.add(song);

    let state = rig.player.play_list(FakeTracks::ids(2), 0).unwrap();

    assert_eq!(title(&state), "Track 1");
    assert_eq!(state.skipped, None);
    let fetch = rig.player.due_fetch().unwrap();
    assert_eq!(fetch.source, SourceRef::soundcloud("1"));
}

#[test]
fn a_song_both_services_know_plays_from_youtube_music() {
    let mut rig = rig(1);
    let mut song = FakeTracks::track(1);
    song.sources.insert(0, SourceRef::soundcloud("1"));
    rig.tracks.add(song);

    rig.player.play_list(FakeTracks::ids(1), 0).unwrap();

    let fetch = rig.player.due_fetch().unwrap();
    assert_eq!(fetch.source, SourceRef::youtube("v1"));
}

#[test]
fn an_unmatched_song_is_skipped_with_a_notice_and_without_a_request() {
    let mut rig = rig(3);
    unmatched(&rig, 1);

    let state = rig.player.play_list(FakeTracks::ids(3), 0).unwrap();

    assert_eq!(title(&state), "Track 2");
    assert_eq!(state.skipped.unwrap().message, "No match for “Track 1”.");
    assert_eq!(rig.due().unwrap().1, "v2");
}

#[test]
fn a_long_run_of_unmatched_songs_does_not_stall_the_queue() {
    let mut rig = rig(3_000);
    for n in 2..3_000 {
        unmatched(&rig, n);
    }
    rig.player.play_list(FakeTracks::ids(3_000), 0).unwrap();
    rig.open();

    let state = rig.end();

    assert_eq!(title(&state), "Track 3000");
    assert_eq!(state.status, PlaybackStatus::Loading);
    assert_eq!(rig.due().unwrap().1, "v3000");
}

#[test]
fn unmatched_songs_do_not_use_up_the_skips_of_failing_ones() {
    let mut rig = rig(20);
    for n in 2..=10 {
        unmatched(&rig, n);
    }
    rig.player.play_list(FakeTracks::ids(20), 0).unwrap();
    let (ticket, _) = rig.due().unwrap();

    let state = rig
        .player
        .finish_fetch(ticket, Err(no_stream(true)))
        .unwrap();

    assert_eq!(title(&state), "Track 11");
    assert_eq!(state.status, PlaybackStatus::Loading);
}

#[test]
fn a_queue_ending_in_unmatched_songs_stops_and_says_why() {
    let mut rig = rig(3);
    unmatched(&rig, 2);
    unmatched(&rig, 3);

    let state = rig.player.play_list(FakeTracks::ids(3), 1).unwrap();

    assert_eq!(title(&state), "Track 3");
    assert_eq!(state.status, PlaybackStatus::Error);
    assert_eq!(state.error.as_deref(), Some("No match for “Track 3”."));
    // The error is the word about it: no earlier skip speaks over it.
    assert_eq!(state.skipped, None);
    assert_eq!(rig.due(), None);
}

#[test]
fn a_repeating_queue_of_unmatched_songs_stops_after_one_round() {
    let mut rig = rig(3);
    for n in 1..=3 {
        unmatched(&rig, n);
    }
    rig.player.cycle_repeat().unwrap();

    let state = rig.player.play_list(FakeTracks::ids(3), 1).unwrap();

    assert_eq!(state.repeat, Repeat::All);
    assert_eq!(state.status, PlaybackStatus::Error);
    assert_eq!(rig.due(), None);
}

#[test]
fn going_back_passes_over_an_unmatched_song_backwards() {
    let mut rig = rig(3);
    unmatched(&rig, 2);
    rig.player.play_list(FakeTracks::ids(3), 2).unwrap();

    let state = rig.player.previous_track().unwrap();

    assert_eq!(title(&state), "Track 1");
    assert!(state.skipped.unwrap().message.contains("Track 2"));
}

#[test]
fn going_back_to_nothing_playable_goes_on_again() {
    let mut rig = rig(3);
    unmatched(&rig, 1);
    rig.player.play_list(FakeTracks::ids(3), 1).unwrap();

    let state = rig.player.previous_track().unwrap();

    assert_eq!(title(&state), "Track 2");
    assert_eq!(state.status, PlaybackStatus::Loading);
}

#[test]
fn choosing_another_list_makes_the_old_request_stale() {
    let mut rig = rig(4);
    rig.player.play_list(FakeTracks::ids(4), 0).unwrap();
    let (old, _) = rig.due().unwrap();
    rig.player.play_list(FakeTracks::ids(4), 2).unwrap();

    assert!(!rig.player.awaits_fetch(old));
    assert_eq!(rig.player.finish_fetch(old, Ok(stream("v1"))), None);
    assert!(rig.engine.fake().loads.is_empty());
    assert_eq!(rig.due().unwrap().1, "v3");
}

#[test]
fn a_start_past_the_end_changes_nothing() {
    let mut rig = rig(3);

    let refused = rig.player.play_list(FakeTracks::ids(3), 3);

    assert!(matches!(refused, Err(PlayerError::Queue(_))));
    assert_eq!(rig.player.state().current, None);
}

#[test]
fn the_history_is_listed_latest_first_a_window_at_a_time() {
    let mut rig = rig(5_000);
    rig.player.play_list(FakeTracks::ids(5_000), 4_000).unwrap();

    let slice = rig.player.history_slice(0, 3);

    let titles: Vec<_> = slice.items.iter().map(|i| i.track.title.as_str()).collect();
    assert_eq!(titles, ["Track 4000", "Track 3999", "Track 3998"]);
    assert_eq!(slice.total, 4_000);
    assert_eq!(rig.player.history_slice(3_999, 10).items.len(), 1);
    assert!(rig.player.history_slice(4_000, 10).items.is_empty());
}

#[test]
fn a_refused_load_after_resolving_does_not_skip() {
    let mut rig = rig(3);
    rig.player.play_list(FakeTracks::ids(3), 0).unwrap();
    rig.engine.fake().refuse = Some(EngineError::Unplayable);
    let (ticket, video) = rig.due().unwrap();

    let state = rig.player.finish_fetch(ticket, Ok(stream(&video))).unwrap();

    assert_eq!(title(&state), "Track 1");
    assert_ne!(state.status, PlaybackStatus::Playing);
}

/// Remembers why each play ended.
type Plays = Vec<(String, Option<EndReason>)>;

#[derive(Clone, Default)]
struct Reasons(Arc<std::sync::Mutex<Plays>>);

impl PlayLog for Reasons {
    fn started(&self, track: &Track, _: u64) -> crate::library::PlayId {
        self.0.lock().unwrap().push((track.title.clone(), None));
        self.0.lock().unwrap().len() as crate::library::PlayId
    }

    fn ended(&self, play: crate::library::PlayId, _: Duration, reason: EndReason) {
        self.0.lock().unwrap()[play as usize - 1].1 = Some(reason);
    }

    fn measured(&self, _: &Track, _: u32) {}
}

#[test]
fn plays_through_the_queue_end_as_finished_skipped_and_replaced() {
    let mut rig = rig(4);
    let reasons = Reasons::default();
    rig.player.set_log(Box::new(reasons.clone()));
    rig.player.play_list(FakeTracks::ids(4), 0).unwrap();
    rig.open();
    rig.end();
    rig.open();
    rig.player.next_track().unwrap();
    rig.open();
    rig.player.play_list(FakeTracks::ids(4), 0).unwrap();
    rig.open();

    let seen = reasons.0.lock().unwrap().clone();

    assert_eq!(
        seen,
        [
            ("Track 1".to_owned(), Some(EndReason::Finished)),
            ("Track 2".to_owned(), Some(EndReason::Skipped)),
            ("Track 3".to_owned(), Some(EndReason::Replaced)),
            ("Track 1".to_owned(), None),
        ]
    );
}

#[test]
fn a_queued_song_that_gave_up_is_asked_for_again_by_play() {
    let mut rig = rig(2);
    rig.player.play_list(FakeTracks::ids(2), 1).unwrap();
    let (ticket, _) = rig.due().unwrap();
    rig.player
        .finish_fetch(ticket, Err(no_stream(true)))
        .unwrap();
    assert_eq!(rig.player.state().status, PlaybackStatus::Error);
    assert_eq!(rig.player.failed_stream(), None);

    let state = rig.player.toggle_play().unwrap();

    assert_eq!(state.status, PlaybackStatus::Loading);
    assert_eq!(title(&state), "Track 2");
    assert_eq!(state.upcoming, 0);
    assert_eq!(rig.due().unwrap().1, "v2");
}

#[test]
fn a_standalone_song_is_adopted_under_the_id_the_library_kept_it_as() {
    let mut rig = rig(5);
    let row = TrackRow {
        id: Uuid::from_u128(15),
        ..TrackRow::untagged("Track 1".to_owned())
    };
    let (key, _) = rig.player.begin_stream(SourceRef::youtube("v1"), row);
    rig.player.finish_stream(key, Ok(stream("v1")));
    rig.player.on_engine_event(EngineEvent::Loaded);

    let kept = Some((Uuid::from_u128(15), Uuid::from_u128(1)));
    rig.player
        .enqueue_behind(Uuid::from_u128(3), Placement::Next, kept)
        .unwrap();

    assert_eq!(
        rig.player.queue.current().unwrap().track,
        Uuid::from_u128(1)
    );
}

#[test]
fn another_songs_kept_id_is_not_given_to_the_standalone_song() {
    let mut rig = rig(5);
    let row = TrackRow::from(&FakeTracks::track(2));
    let (key, _) = rig.player.begin_stream(SourceRef::youtube("v2"), row);
    rig.player.finish_stream(key, Ok(stream("v2")));
    rig.player.on_engine_event(EngineEvent::Loaded);

    let kept = Some((Uuid::from_u128(15), Uuid::from_u128(1)));
    rig.player
        .enqueue_behind(Uuid::from_u128(3), Placement::Next, kept)
        .unwrap();

    assert_eq!(
        rig.player.queue.current().unwrap().track,
        Uuid::from_u128(2)
    );
}

#[test]
fn a_standalone_song_without_an_id_does_not_become_an_entry() {
    let mut rig = rig(5);
    let row = TrackRow::untagged("a file".to_owned());
    assert!(row.id.is_nil());
    rig.player.play_media(Media::File("song.mp3".into()), row);

    rig.player
        .enqueue(Uuid::from_u128(3), Placement::Next)
        .unwrap();

    let saved: Vec<Uuid> = rig
        .player
        .queue
        .current()
        .into_iter()
        .map(|e| e.track)
        .collect();
    assert_eq!(saved, [Uuid::from_u128(3)]);
    assert!(rig.player.queue.history().is_empty());
}

fn upcoming_titles(rig: &Rig) -> Vec<String> {
    let items = rig.player.queue_slice(0, 50).items;
    items.into_iter().map(|i| i.track.title).collect()
}

#[test]
fn play_next_while_playing_neither_restarts_nor_reloads_the_song() {
    let mut rig = rig(5);
    rig.player.play_list(FakeTracks::ids(3), 0).unwrap();
    rig.open();
    let loads = rig.engine.fake().loads.len();
    let before = rig.player.state();

    let state = rig
        .player
        .enqueue(Uuid::from_u128(5), Placement::Next)
        .unwrap()
        .unwrap();

    assert_eq!(upcoming_titles(&rig), ["Track 5", "Track 2", "Track 3"]);
    assert_eq!(title(&state), "Track 1");
    assert_eq!(state.status, PlaybackStatus::Playing);
    assert_eq!(state.position_ms, before.position_ms);
    assert!(state.queue_revision > before.queue_revision);
    assert_eq!(rig.engine.fake().loads.len(), loads);
    assert_eq!(rig.due(), None);
    assert!(rig.engine.fake().playing);
}

#[test]
fn add_to_queue_puts_the_song_last_and_the_same_song_twice_is_two_entries() {
    let mut rig = rig(3);
    rig.player.play_list(FakeTracks::ids(3), 0).unwrap();

    rig.player
        .enqueue(Uuid::from_u128(2), Placement::Last)
        .unwrap();

    assert_eq!(upcoming_titles(&rig), ["Track 2", "Track 3", "Track 2"]);
    let keys: Vec<u32> = rig
        .player
        .queue_slice(0, 9)
        .items
        .iter()
        .map(|i| i.key)
        .collect();
    assert_ne!(keys[0], keys[2]);
}

#[test]
fn queueing_a_song_the_library_does_not_know_is_refused() {
    let mut rig = rig(3);
    rig.player.play_list(FakeTracks::ids(3), 0).unwrap();
    let before = rig.player.state();

    let refused = rig.player.enqueue(Uuid::from_u128(99), Placement::Next);

    assert_eq!(
        refused,
        Err(PlayerError::UnknownTrack {
            id: Uuid::from_u128(99)
        })
    );
    assert_eq!(rig.player.state().queue_revision, before.queue_revision);
}

#[test]
fn queueing_with_nothing_playing_starts_that_song() {
    let mut rig = rig(3);

    let state = rig
        .player
        .enqueue(Uuid::from_u128(2), Placement::Last)
        .unwrap()
        .unwrap();

    assert_eq!(title(&state), "Track 2");
    assert_eq!(state.status, PlaybackStatus::Loading);
    assert_eq!(rig.due().unwrap().1, "v2");
}

#[test]
fn queueing_while_a_standalone_song_plays_keeps_it_playing_and_queues_behind_it() {
    let mut rig = rig(3);
    let row = TrackRow::from(&FakeTracks::track(1));
    let (key, _) = rig.player.begin_stream(SourceRef::youtube("v1"), row);
    rig.player.finish_stream(key, Ok(stream("v1")));
    rig.player.on_engine_event(EngineEvent::Loaded);
    let loads = rig.engine.fake().loads.len();

    let state = rig
        .player
        .enqueue(Uuid::from_u128(3), Placement::Next)
        .unwrap()
        .unwrap();

    assert_eq!(title(&state), "Track 1");
    assert_eq!(state.current.as_ref().unwrap().key, key);
    assert_eq!(upcoming_titles(&rig), ["Track 3"]);
    assert_eq!(rig.engine.fake().loads.len(), loads);
    // When it ends, the queued song follows.
    rig.engine.fake().position = Duration::from_secs(200);
    rig.player.on_engine_event(EngineEvent::Ended);
    assert_eq!(rig.due().unwrap().1, "v3");
}

#[test]
fn the_current_entry_cannot_be_removed_and_an_unknown_key_errors() {
    let mut rig = rig(3);
    let state = rig.player.play_list(FakeTracks::ids(3), 0).unwrap();
    let current = state.current.unwrap().key;

    assert_eq!(
        rig.player.remove_queue_entry(current),
        Err(PlayerError::Queue(QueueError::NotUpcoming { key: current }))
    );
    assert_eq!(
        rig.player.remove_queue_entry(999),
        Err(PlayerError::Queue(QueueError::UnknownEntry { key: 999 }))
    );
    assert_eq!(upcoming_titles(&rig), ["Track 2", "Track 3"]);
}

#[test]
fn removing_and_clearing_leave_the_playing_song_alone() {
    let mut rig = rig(4);
    rig.player.play_list(FakeTracks::ids(4), 1).unwrap();
    rig.open();
    let loads = rig.engine.fake().loads.len();
    let three = rig.player.queue_slice(0, 9).items[0].key;

    let removed = rig.player.remove_queue_entry(three).unwrap();
    assert_eq!(upcoming_titles(&rig), ["Track 4"]);
    assert_eq!(removed.status, PlaybackStatus::Playing);

    let cleared = rig.player.clear_queue().unwrap();
    assert_eq!((cleared.upcoming, cleared.history), (0, 1));
    assert_eq!(title(&cleared), "Track 2");
    assert_eq!(cleared.status, PlaybackStatus::Playing);
    assert_eq!(rig.player.clear_queue(), None);
    assert_eq!(rig.engine.fake().loads.len(), loads);
}

/// The library as the app looks Tracks up in it.
struct Kept(Arc<crate::library::Library>);

impl TrackLookup for Kept {
    fn track(&self, id: Uuid) -> Option<Track> {
        self.0.track(id).unwrap()
    }
}

#[test]
fn a_matched_spotify_song_is_asked_for_as_its_youtube_music_item() {
    let (library, _) = crate::library::testing::memory();
    let from = SourceRef {
        kind: SourceKind::Spotify,
        id: "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
    };
    let song = Track {
        sources: vec![from.clone()],
        ..crate::library::testing::song(1)
    };
    let id = library.keep(&song).unwrap();
    library
        .keep_match(&crate::library::Match {
            from,
            to: SourceRef {
                kind: SourceKind::YouTube,
                id: "dQw4w9WgXcQ".to_owned(),
            },
            scores: crate::library::MatchScores {
                artist: 100.0,
                title: 100.0,
                duration: 100.0,
                overall: 100.0,
            },
        })
        .unwrap();
    let mut rig = rig(0);
    rig.player.set_tracks(Box::new(Kept(Arc::new(library))));

    rig.player.play_list(vec![id], 0).unwrap();

    assert_eq!(rig.due().unwrap().1, "dQw4w9WgXcQ");
}

#[test]
fn a_changed_match_is_read_again_also_when_a_read_is_on_its_way() {
    let mut rig = rig(3);
    rig.player.play_list(FakeTracks::ids(3), 0).unwrap();
    rig.open();
    let old = rig
        .player
        .due_lookup()
        .expect("the next entries are read")
        .run();

    rig.player.matches_changed();
    rig.player.learn(old);

    assert!(rig.player.due_lookup().is_some());
}

#[test]
fn play_after_stopping_on_an_unmatched_song_says_so_again() {
    let mut rig = rig(1);
    unmatched(&rig, 1);
    rig.player.play_list(FakeTracks::ids(1), 0).unwrap();

    let state = rig.player.toggle_play().unwrap();

    assert_eq!(state.status, PlaybackStatus::Error);
}

#[test]
fn play_after_a_correction_asks_for_the_new_video() {
    let mut rig = rig(1);
    unmatched(&rig, 1);
    rig.player.play_list(FakeTracks::ids(1), 0).unwrap();
    rig.tracks.add(FakeTracks::track(1));

    let state = rig.player.toggle_play().unwrap();

    assert_eq!(state.status, PlaybackStatus::Loading);
    assert_eq!(rig.due().unwrap().1, "v1");
}

/// Matching has not had its turn with any song.
struct StillMatching(FakeTracks);

impl TrackLookup for StillMatching {
    fn track(&self, id: Uuid) -> Option<Track> {
        self.0.track(id)
    }

    fn waiting(&self, _: Uuid) -> bool {
        true
    }
}

#[test]
fn a_song_still_waiting_for_matching_is_not_said_to_have_no_match() {
    let mut rig = rig(2);
    unmatched(&rig, 1);
    rig.player
        .set_tracks(Box::new(StillMatching(rig.tracks.clone())));

    let state = rig.player.play_list(FakeTracks::ids(2), 0).unwrap();

    assert_eq!(
        state.skipped.unwrap().message,
        "“Track 1” is not matched yet."
    );
}

#[test]
fn several_skipped_songs_are_told_in_one_notice() {
    let mut rig = rig(4);
    for n in 1..=3 {
        unmatched(&rig, n);
    }

    let state = rig.player.play_list(FakeTracks::ids(4), 0).unwrap();

    assert_eq!(
        state.skipped.unwrap().message,
        "Lumen skipped 3 songs it cannot play, the last “Track 3”."
    );
}

/// The library, where SoundCloud will not stream the SoundCloud songs.
struct Barred(FakeTracks);

impl TrackLookup for Barred {
    fn track(&self, id: Uuid) -> Option<Track> {
        self.0.track(id)
    }

    fn unplayable(&self, track: &Track) -> Option<Unplayable> {
        let source = track.playable_source()?;
        (source.kind == SourceKind::SoundCloud).then_some(Unplayable::Gone)
    }
}

/// A queue of `count` songs of which those in `barred` cannot be streamed.
fn barred_rig(count: u128, barred: impl IntoIterator<Item = u128>) -> Rig {
    let mut rig = rig(count);
    for n in barred {
        let mut song = FakeTracks::track(n);
        song.sources = vec![SourceRef::soundcloud(&n.to_string())];
        rig.tracks.add(song);
    }
    rig.player.set_tracks(Box::new(Barred(rig.tracks.clone())));
    rig
}

#[test]
fn a_song_soundcloud_will_not_stream_is_passed_over_without_a_notice_or_a_request() {
    let mut rig = barred_rig(3, [1]);

    let state = rig.player.play_list(FakeTracks::ids(3), 0).unwrap();

    assert_eq!(title(&state), "Track 2");
    assert_eq!(state.skipped, None);
    assert_eq!(rig.due().unwrap().1, "v2");
}

#[test]
fn more_barred_songs_than_the_skips_allowed_do_not_stop_the_queue() {
    let mut rig = barred_rig(12, 2..12);
    rig.player.play_list(FakeTracks::ids(12), 0).unwrap();
    rig.open();

    let state = rig.end();

    assert_eq!(title(&state), "Track 12");
    assert_eq!(state.status, PlaybackStatus::Loading);
    assert_eq!(state.skipped, None);
    assert_eq!(rig.due().unwrap().1, "v12");
}

#[test]
fn a_barred_song_is_not_counted_in_the_notice_about_the_others() {
    let mut rig = barred_rig(3, [2]);
    unmatched(&rig, 1);

    let state = rig.player.play_list(FakeTracks::ids(3), 0).unwrap();

    assert_eq!(title(&state), "Track 3");
    assert_eq!(state.skipped.unwrap().message, "No match for “Track 1”.");
}

#[test]
fn a_queue_that_ends_on_a_barred_song_says_why() {
    let mut rig = barred_rig(1, [1]);

    let state = rig.player.play_list(FakeTracks::ids(1), 0).unwrap();

    assert_eq!(state.status, PlaybackStatus::Error);
    assert_eq!(
        state.error.as_deref(),
        Some("“Track 1” is no longer on SoundCloud.")
    );
    assert_eq!(rig.due(), None);
}

#[test]
fn the_queue_marks_a_barred_song_and_never_looks_ahead_for_it() {
    let mut rig = barred_rig(3, [2]);
    rig.player.play_list(FakeTracks::ids(3), 0).unwrap();

    let upcoming = rig.player.queue_slice(0, 10).items;
    let found = rig.player.due_lookup().expect("a lookup is due").run();

    let marks: Vec<_> = upcoming.iter().map(|item| item.track.unplayable).collect();
    assert_eq!(marks, [Some(Unplayable::Gone), None]);
    let sources: Vec<_> = found.into_iter().map(|looked| looked.source).collect();
    assert_eq!(sources, [None, Some(SourceRef::youtube("v3"))]);
}

/// Notes what matching was asked to take first.
struct AsksMatching(FakeTracks, Arc<Mutex<Vec<Vec<Uuid>>>>);

impl TrackLookup for AsksMatching {
    fn track(&self, id: Uuid) -> Option<Track> {
        self.0.track(id)
    }

    fn match_first(&self, tracks: &[Uuid]) {
        self.1.lock().unwrap().push(tracks.to_vec());
    }
}

#[test]
fn matching_is_told_of_the_next_two_songs_as_they_are_read() {
    let mut rig = rig(4);
    let asked = Arc::<Mutex<Vec<Vec<Uuid>>>>::default();
    let tracks = AsksMatching(rig.tracks.clone(), Arc::clone(&asked));
    rig.player.set_tracks(Box::new(tracks));
    rig.player.play_list(FakeTracks::ids(4), 0).unwrap();
    rig.open();

    rig.player.due_lookup().expect("a lookup is due").run();

    let next = vec![Uuid::from_u128(2), Uuid::from_u128(3)];
    assert_eq!(*asked.lock().unwrap(), [next]);
}

#[test]
fn a_song_matched_before_its_turn_is_resolved_ahead() {
    let mut rig = rig(3);
    unmatched(&rig, 2);
    rig.player.play_list(FakeTracks::ids(3), 0).unwrap();
    rig.open();
    let found = rig.player.due_lookup().expect("a lookup is due").run();
    rig.player.learn(found);

    // Matching reaches it.
    rig.tracks.add(FakeTracks::track(2));
    assert!(rig.player.song_matched(Uuid::from_u128(2)).is_some());

    let found = rig.player.due_lookup().expect("it is read again").run();
    rig.player.learn(found);
    let ahead = rig.player.due_ahead().expect("one is due");
    assert_eq!(ahead.source.id, "v2");
}

#[test]
fn a_late_match_of_the_next_song_does_not_cost_the_one_after_it_a_second_run() {
    let mut rig = rig(3);
    unmatched(&rig, 2);
    rig.player.play_list(FakeTracks::ids(3), 0).unwrap();
    rig.open();
    let found = rig.player.due_lookup().expect("a lookup is due").run();
    rig.player.learn(found);
    let after = rig.player.due_ahead().expect("the song after is resolved");
    assert_eq!(after.source.id, "v3");

    // Matching reaches the next song while that run is under way.
    let mut matched = FakeTracks::track(2);
    matched.sources = vec![SourceRef {
        kind: SourceKind::SoundCloud,
        id: "22".to_owned(),
    }];
    rig.tracks.add(matched);
    rig.player.song_matched(Uuid::from_u128(2)).unwrap();
    rig.player.review_ahead();
    let found = rig.player.due_lookup().expect("it is read again").run();
    rig.player.learn(found);
    rig.player.review_ahead();

    assert!(rig.player.awaits_ahead(after.ticket), "the run goes on");
    rig.player
        .finish_ahead(after.ticket, Ok(Some(NOW_S + 21_600)));
    let next = rig.player.due_ahead().expect("then the next song's");
    assert_eq!(next.source.id, "22");
    rig.player
        .finish_ahead(next.ticket, Ok(Some(NOW_S + 21_600)));
    rig.player.review_ahead();
    assert_eq!(rig.player.due_ahead(), None, "one run for each");
}

#[test]
fn a_late_match_with_the_video_being_resolved_does_not_end_that_run() {
    let mut rig = rig(3);
    unmatched(&rig, 2);
    rig.player.play_list(FakeTracks::ids(3), 0).unwrap();
    rig.open();
    let found = rig.player.due_lookup().expect("a lookup is due").run();
    rig.player.learn(found);
    let after = rig.player.due_ahead().expect("the song after is resolved");

    let mut matched = FakeTracks::track(2);
    matched.sources = vec![after.source.clone()];
    rig.tracks.add(matched);
    rig.player.song_matched(Uuid::from_u128(2)).unwrap();
    rig.player.review_ahead();
    let found = rig.player.due_lookup().expect("it is read again").run();
    rig.player.learn(found);
    rig.player.review_ahead();

    assert!(rig.player.awaits_ahead(after.ticket), "the run goes on");
}

#[test]
fn a_match_for_a_song_that_is_not_coming_up_changes_nothing() {
    let mut rig = rig(5);
    rig.player.play_list(FakeTracks::ids(5), 0).unwrap();
    rig.open();

    assert_eq!(rig.player.song_matched(Uuid::from_u128(5)), None);
}

// Jumping to a row of the queue panel.

/// The key of the upcoming entry at `at` (0 is the next one).
fn upcoming_key(rig: &Rig, at: usize) -> u32 {
    rig.player.queue_slice(0, 50).items[at].key
}

/// The key of the played entry at `at` (0 is the latest).
fn played_key(rig: &Rig, at: usize) -> u32 {
    rig.player.history_slice(0, 50).items[at].key
}

fn played_titles(rig: &Rig) -> Vec<String> {
    let items = rig.player.history_slice(0, 50).items;
    items.into_iter().map(|i| i.track.title).collect()
}

#[test]
fn jumping_to_the_fifth_next_up_row_plays_it_and_next_up_starts_after_it() {
    let mut rig = rig(10);
    rig.player.play_list(FakeTracks::ids(10), 0).unwrap();
    rig.open();
    let key = upcoming_key(&rig, 4);

    let state = rig.player.jump_to_entry(key).unwrap().unwrap();

    assert_eq!(title(&state), "Track 6");
    assert_eq!(state.status, PlaybackStatus::Loading);
    assert_eq!((state.history, state.upcoming), (5, 4));
    assert_eq!(
        upcoming_titles(&rig),
        ["Track 7", "Track 8", "Track 9", "Track 10"]
    );
    // Only the song jumped to is resolved; the ones passed over are not.
    assert_eq!(rig.due().unwrap().1, "v6");
    assert_eq!(rig.due(), None);
    assert_eq!(
        played_titles(&rig),
        ["Track 5", "Track 4", "Track 3", "Track 2", "Track 1"]
    );
}

#[test]
fn songs_jumped_over_are_neither_plays_nor_skips() {
    let mut rig = rig(6);
    let reasons = Reasons::default();
    rig.player.set_log(Box::new(reasons.clone()));
    rig.player.play_list(FakeTracks::ids(6), 0).unwrap();
    rig.open();
    let key = upcoming_key(&rig, 2);

    rig.player.jump_to_entry(key).unwrap();
    rig.open();
    rig.end();

    // Track 1 was left by the user; 2 to 4 never played, so they have no row.
    assert_eq!(
        reasons.0.lock().unwrap().clone(),
        [
            ("Track 1".to_owned(), Some(EndReason::Skipped)),
            ("Track 4".to_owned(), Some(EndReason::Finished)),
        ]
    );
}

#[test]
fn the_song_jumped_to_is_followed_by_the_next_ones_being_resolved_ahead() {
    let mut rig = rig(8);
    rig.player.play_list(FakeTracks::ids(8), 0).unwrap();
    rig.open();
    let key = upcoming_key(&rig, 3);
    rig.player.jump_to_entry(key).unwrap();
    rig.open();
    rig.engine.fake().position = Duration::from_secs(5);
    let found = rig
        .player
        .due_lookup()
        .expect("the next entries are read")
        .run();
    rig.player.learn(found);

    let ahead = rig
        .player
        .due_ahead()
        .expect("the next song is resolved ahead");

    assert_eq!(ahead.source.id, "v6");
}

#[test]
fn jumping_to_a_played_row_plays_it_again_and_leaves_what_follows_in_place() {
    let mut rig = rig(6);
    rig.player.play_list(FakeTracks::ids(6), 3).unwrap();
    rig.open();
    let key = played_key(&rig, 1);

    let state = rig.player.jump_to_entry(key).unwrap().unwrap();

    assert_eq!(title(&state), "Track 2");
    assert_eq!(rig.due().unwrap().1, "v2");
    assert_eq!((state.history, state.upcoming), (1, 4));
    // What was playing and what was queued wait after it, as they did.
    assert_eq!(
        upcoming_titles(&rig),
        ["Track 3", "Track 4", "Track 5", "Track 6"]
    );
    assert_eq!(played_titles(&rig), ["Track 1"]);
}

#[test]
fn jumping_to_the_current_entry_or_an_unknown_one_changes_nothing() {
    let mut rig = rig(4);
    rig.player.play_list(FakeTracks::ids(4), 1).unwrap();
    rig.open();
    let current = played_key(&rig, 0) + 1;
    let before = rig.player.state();

    assert_eq!(rig.player.jump_to_entry(current), Ok(None));
    assert_eq!(
        rig.player.jump_to_entry(999),
        Err(PlayerError::Queue(QueueError::UnknownEntry { key: 999 }))
    );

    assert_eq!(rig.player.state(), before);
}

#[test]
fn a_jump_works_while_shuffled_and_keeps_the_order_after_it() {
    let mut rig = rig(12);
    rig.player.play_list(FakeTracks::ids(12), 0).unwrap();
    rig.player.set_shuffle(true);
    rig.open();
    let order = upcoming_titles(&rig);
    let key = upcoming_key(&rig, 3);

    let state = rig.player.jump_to_entry(key).unwrap().unwrap();

    assert_eq!(title(&state), order[3]);
    assert_eq!(upcoming_titles(&rig), order[4..]);
    let played = played_titles(&rig);
    assert_eq!(played.len(), 4);
    assert_eq!(
        played[..3],
        [order[2].clone(), order[1].clone(), order[0].clone()]
    );
    // Jumping back to a played song goes on in the same order.
    let back = played_key(&rig, 1);
    let state = rig.player.jump_to_entry(back).unwrap().unwrap();
    assert_eq!(title(&state), order[1]);
    assert_eq!(
        upcoming_titles(&rig)[..2],
        [order[2].clone(), order[3].clone()]
    );
}

#[test]
fn a_jump_to_the_last_entry_of_a_repeating_queue_starts_over_after_it() {
    let mut rig = rig(4);
    rig.player.play_list(FakeTracks::ids(4), 0).unwrap();
    rig.player.set_repeat(Repeat::All);
    rig.open();
    let key = upcoming_key(&rig, 2);

    let state = rig.player.jump_to_entry(key).unwrap().unwrap();
    assert_eq!(title(&state), "Track 4");
    rig.open();

    assert_eq!(title(&rig.end()), "Track 1");
}

#[test]
fn a_jump_while_one_song_repeats_plays_the_new_song_again_when_it_ends() {
    let mut rig = rig(4);
    rig.player.play_list(FakeTracks::ids(4), 0).unwrap();
    rig.player.set_repeat(Repeat::One);
    rig.open();
    let key = upcoming_key(&rig, 1);

    rig.player.jump_to_entry(key).unwrap();
    rig.open();
    let loads = rig.engine.fake().loads.len();

    let state = rig.end();

    assert_eq!(title(&state), "Track 3");
    assert_eq!(rig.engine.fake().loads.len(), loads + 1);
}

/// Offers `from` upward, skipping what is queued or current.
struct Counting(std::sync::atomic::AtomicU64);

impl Recommender for Counting {
    fn recommend(&self, _: &[Uuid], current: Uuid, upcoming: &[Uuid]) -> Option<Uuid> {
        let n = self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let pick = Uuid::from_u128(100 + u128::from(n));
        (pick != current && !upcoming.contains(&pick)).then_some(pick)
    }
}

#[test]
fn a_jump_to_an_autoplay_entry_keeps_more_picks_waiting_behind_it() {
    let mut rig = rig_with(2, Box::new(Counting(0.into())));
    for n in 100..130 {
        rig.tracks.add(FakeTracks::track(n));
    }
    rig.player.play_list(FakeTracks::ids(2), 1).unwrap();
    rig.open();
    // The last entry ends: a pick plays and others wait behind it.
    let state = rig.end();
    assert!(state.current.as_ref().unwrap().autoplay);
    assert_eq!(state.upcoming, AUTOPLAY_AHEAD);
    rig.open();
    let key = upcoming_key(&rig, 2);

    let state = rig.player.jump_to_entry(key).unwrap().unwrap();

    let current = state.current.as_ref().unwrap();
    assert!(current.autoplay);
    assert_eq!(state.upcoming, AUTOPLAY_AHEAD);
    assert_eq!(
        rig.player
            .queue_slice(0, 50)
            .items
            .iter()
            .filter(|i| i.autoplay)
            .count(),
        AUTOPLAY_AHEAD
    );
}

/// A rig whose current song is the second pick, with the first pick played
/// and only three picks waiting after removing two.
fn rig_with_three_picks_waiting() -> Rig {
    let mut rig = rig_with(2, Box::new(Counting(0.into())));
    for n in 100..130 {
        rig.tracks.add(FakeTracks::track(n));
    }
    rig.player.play_list(FakeTracks::ids(2), 1).unwrap();
    rig.open();
    rig.end();
    rig.open();
    let state = rig.end();
    assert!(state.current.as_ref().unwrap().autoplay);
    assert_eq!(state.upcoming, AUTOPLAY_AHEAD);
    rig.open();
    for _ in 0..2 {
        let key = upcoming_key(&rig, 0);
        rig.player.remove_queue_entry(key).unwrap();
    }
    assert_eq!(rig.player.queue_slice(0, 50).total, 3);
    rig
}

#[test]
fn a_jump_to_a_played_pick_leaves_the_songs_after_it_unchanged() {
    let mut rig = rig_with_three_picks_waiting();
    let before = upcoming_titles(&rig);
    let key = played_key(&rig, 0);

    let state = rig.player.jump_to_entry(key).unwrap().unwrap();

    assert!(state.current.as_ref().unwrap().autoplay);
    // The pick that was playing waits behind it, then the three picks as before.
    assert_eq!(state.upcoming, 4);
    assert_eq!(&upcoming_titles(&rig)[1..], &before[..]);
}

#[test]
fn a_jump_to_an_upcoming_pick_tops_up_the_picks_waiting() {
    let mut rig = rig_with_three_picks_waiting();
    let key = upcoming_key(&rig, 0);

    let state = rig.player.jump_to_entry(key).unwrap().unwrap();

    assert!(state.current.as_ref().unwrap().autoplay);
    assert_eq!(state.upcoming, AUTOPLAY_AHEAD);
}

#[test]
fn a_jump_to_a_song_nothing_can_play_passes_over_it_with_a_notice() {
    let mut rig = rig(4);
    rig.player.play_list(FakeTracks::ids(4), 0).unwrap();
    rig.open();
    unmatched(&rig, 3);
    let key = upcoming_key(&rig, 1);

    let state = rig.player.jump_to_entry(key).unwrap().unwrap();

    assert_eq!(title(&state), "Track 4");
    assert!(state.skipped.is_some());
}

// A list of the user's that cannot play stops: no radio takes its place.

#[test]
fn a_playlist_of_unmatched_songs_stops_instead_of_going_on_with_a_pick() {
    let mut rig = rig_with(3, Box::new(Offers(Uuid::from_u128(99))));
    rig.tracks.add(FakeTracks::track(99));
    for n in 1..=3 {
        unmatched(&rig, n);
    }

    let state = rig.player.play_list(FakeTracks::ids(3), 0).unwrap();

    assert_eq!(title(&state), "Track 3");
    assert_eq!(state.status, PlaybackStatus::Error);
    assert_eq!(state.upcoming, 0);
    assert!(upcoming_titles(&rig).is_empty());
    assert_eq!(rig.due(), None);
}

#[test]
fn a_playlist_of_barred_songs_stops_instead_of_going_on_with_a_pick() {
    let mut rig = rig_with(99, Box::new(Offers(Uuid::from_u128(99))));
    for n in 1..=3 {
        let mut song = FakeTracks::track(n);
        song.sources = vec![SourceRef::soundcloud(&n.to_string())];
        rig.tracks.add(song);
    }
    rig.player.set_tracks(Box::new(Barred(rig.tracks.clone())));

    let state = rig.player.play_list(FakeTracks::ids(3), 0).unwrap();

    assert_eq!(title(&state), "Track 3");
    assert_eq!(state.status, PlaybackStatus::Error);
    assert_eq!(state.upcoming, 0);
    assert!(upcoming_titles(&rig).is_empty());
    assert_eq!(rig.due(), None);
}

#[test]
fn the_last_entry_failing_to_resolve_does_not_go_on_with_a_pick() {
    let mut rig = rig_with(99, Box::new(Offers(Uuid::from_u128(99))));
    rig.player.play_list(FakeTracks::ids(2), 1).unwrap();
    let (ticket, _) = rig.due().unwrap();

    let state = rig
        .player
        .finish_fetch(ticket, Err(no_stream(true)))
        .unwrap();

    assert_eq!(title(&state), "Track 2");
    assert_eq!(state.status, PlaybackStatus::Error);
    assert_eq!(state.upcoming, 0);
    assert!(upcoming_titles(&rig).is_empty());
    assert_eq!(rig.due(), None);
}

/// Offers the first of its songs that is neither current nor queued nor
/// played.
struct OffersInTurn(Vec<Uuid>);

impl Recommender for OffersInTurn {
    fn recommend(&self, history: &[Uuid], current: Uuid, upcoming: &[Uuid]) -> Option<Uuid> {
        let taken = |id: &Uuid| *id == current || upcoming.contains(id) || history.contains(id);
        self.0.iter().copied().find(|id| !taken(id))
    }
}

#[test]
fn an_unmatched_pick_is_passed_over_for_another_pick() {
    let picks = vec![Uuid::from_u128(98), Uuid::from_u128(99)];
    let mut rig = rig_with(99, Box::new(OffersInTurn(picks)));
    unmatched(&rig, 98);
    rig.player.play_list(FakeTracks::ids(1), 0).unwrap();
    rig.open();

    let state = rig.end();

    assert_eq!(title(&state), "Track 99");
    assert!(state.current.as_ref().unwrap().autoplay);
    assert_eq!(state.status, PlaybackStatus::Loading);
}

#[test]
fn a_pick_that_fails_to_resolve_is_passed_over_for_another_pick() {
    let picks = vec![Uuid::from_u128(98), Uuid::from_u128(99)];
    let mut rig = rig_with(99, Box::new(OffersInTurn(picks)));
    rig.player.play_list(FakeTracks::ids(1), 0).unwrap();
    rig.open();
    let state = rig.end();
    assert_eq!(title(&state), "Track 98");
    // Whatever waits behind the pick is taken out: the next one must be picked.
    let waiting: Vec<u32> = rig
        .player
        .queue_slice(0, 50)
        .items
        .iter()
        .map(|i| i.key)
        .collect();
    for key in waiting {
        rig.player.remove_queue_entry(key).unwrap();
    }
    let (ticket, _) = rig.due().unwrap();

    let state = rig
        .player
        .finish_fetch(ticket, Err(no_stream(true)))
        .unwrap();

    assert_eq!(title(&state), "Track 99");
    assert!(state.current.as_ref().unwrap().autoplay);
    assert_eq!(state.status, PlaybackStatus::Loading);
}

#[test]
fn nothing_is_resolved_ahead_until_a_song_has_played_for_the_delay() {
    let clock = FakeClock::at(NOW_S * 1_000);
    let mut player = Player::new(FakeEngine::default(), Box::new(Silent)).with_clock(clock.clone());
    player.set_tracks(Box::new(FakeTracks::of(3)));
    player.set_ahead_delay(AHEAD_DELAY);
    player.play_list(FakeTracks::ids(3), 0).unwrap();
    let fetch = player.due_fetch().unwrap();
    player.finish_fetch(fetch.ticket, Ok(stream("v1"))).unwrap();
    player.on_engine_event(EngineEvent::Loaded).unwrap();
    let lookup = player.due_lookup().unwrap();
    player.learn(lookup.run());

    assert_eq!(player.due_ahead(), None);
    assert_eq!(player.recovery_wake(), Some(AHEAD_DELAY));
    clock.advance(AHEAD_DELAY - Duration::from_millis(1));
    assert_eq!(player.due_ahead(), None, "asked too early");
    clock.advance(Duration::from_millis(1));
    assert_eq!(player.due_ahead().unwrap().source.id, "v2");
}

/// A library that reads the rows of a list in one call, and notes each call.
#[derive(Clone)]
struct InOneRead {
    tracks: FakeTracks,
    lists: Arc<Mutex<Vec<Vec<Uuid>>>>,
    singly: Arc<Mutex<Vec<Uuid>>>,
}

impl TrackLookup for InOneRead {
    fn track(&self, id: Uuid) -> Option<Track> {
        self.singly.lock().unwrap().push(id);
        self.tracks.track(id)
    }

    fn rows(&self, ids: &[Uuid]) -> Vec<Option<TrackRow>> {
        self.lists.lock().unwrap().push(ids.to_vec());
        let row = |&id| self.tracks.track(id).map(|track| TrackRow::from(&track));
        ids.iter().map(row).collect()
    }
}

/// A queue of `count` songs, the one at `start` playing, whose lists are then
/// read in one call.
fn listed_rig(count: u128, start: usize) -> (Rig, InOneRead) {
    let mut rig = rig(count);
    rig.player.play_list(FakeTracks::ids(count), start).unwrap();
    let library = InOneRead {
        tracks: rig.tracks.clone(),
        lists: Arc::default(),
        singly: Arc::default(),
    };
    rig.player.set_tracks(Box::new(library.clone()));
    (rig, library)
}

fn shown(slice: &QueueSlice) -> Vec<Uuid> {
    slice.items.iter().map(|item| item.track.id).collect()
}

#[test]
fn a_slice_is_taken_from_the_queue_before_any_song_is_read() {
    let (mut rig, library) = listed_rig(4, 0);

    let upcoming = rig.player.queue_window(0, 10);

    assert!(library.lists.lock().unwrap().is_empty());
    assert!(library.singly.lock().unwrap().is_empty());
    let before = rig.player.state().queue_revision;
    // The Queue changes before the rows are read.
    rig.player.clear_queue().unwrap();
    library.singly.lock().unwrap().clear();

    let slice = upcoming.read();

    let ids = FakeTracks::ids(4)[1..].to_vec();
    assert_eq!((slice.queue_revision, slice.total), (before, 3));
    assert_eq!(shown(&slice), ids);
    assert_eq!(*library.lists.lock().unwrap(), [ids]);
    assert!(library.singly.lock().unwrap().is_empty());
    assert_ne!(rig.player.state().queue_revision, before);
}

#[test]
fn the_history_is_read_in_one_call_with_the_latest_first() {
    let (rig, library) = listed_rig(4, 2);

    let slice = rig.player.history_window(0, 10).read();

    let [first, second] = [0, 1].map(|n| FakeTracks::ids(4)[n]);
    assert_eq!((slice.offset, slice.total), (0, 2));
    assert_eq!(shown(&slice), [second, first]);
    assert_eq!(*library.lists.lock().unwrap(), [vec![second, first]]);
    assert!(library.singly.lock().unwrap().is_empty());
}

#[test]
fn a_song_that_is_gone_is_left_out_of_a_slice_and_still_counted() {
    let mut rig = rig(3);
    let [one, two, three] = [0, 1, 2].map(|n| FakeTracks::ids(3)[n]);
    let gone = Uuid::from_u128(9);
    let list = vec![one, gone, two, two, gone, three];
    rig.player.play_list(list, 3).unwrap();

    let upcoming = rig.player.queue_window(0, 10).read();
    let played = rig.player.history_window(0, 10).read();

    assert_eq!((upcoming.total, shown(&upcoming)), (2, vec![three]));
    assert_eq!((played.total, shown(&played)), (3, vec![two, one]));
}

#[test]
fn what_is_ahead_is_the_current_song_and_every_one_after_it() {
    let mut rig = rig(3);
    let [one, two, three] = [0, 1, 2].map(|n| FakeTracks::ids(3)[n]);
    let mut list = vec![one, two];
    list.extend(std::iter::repeat_n(three, 5_000));
    rig.player.play_list(list, 1).unwrap();
    let before = rig.player.state().queue_revision;

    let (alone, ids) = rig.player.songs_ahead();

    assert_eq!(alone, None);
    assert_eq!(ids.len(), 5_001);
    assert_eq!(ids[..2], [two, three]);
    assert_eq!(rig.player.state().queue_revision, before);
}

#[test]
fn nothing_is_ahead_of_an_empty_queue() {
    let rig = rig(1);

    assert_eq!(rig.player.songs_ahead(), (None, Vec::new()));
}
