//! A radio over library Tracks and a fake engine: what plays at once, what the
//! songs that arrive later replace, and what stops them arriving at all.

use std::time::Duration;

use super::*;
use crate::audio::{FakeEngine, FakeTracks, Placement};
use crate::catalog::{SourceKind, SourceRef, TrackRow};

/// Offers nothing, so the Queue holds only what a test puts there.
struct Silent;

impl Recommender for Silent {
    fn recommend(&self, _: &[Uuid], _: Uuid, _: &[Uuid]) -> Option<Uuid> {
        None
    }
}

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn rig() -> (Player<FakeEngine>, FakeEngine) {
    let engine = FakeEngine::default();
    let mut player = Player::new(engine.clone(), Box::new(Silent));
    player.set_tracks(Box::new(FakeTracks::of(20)));
    (player, engine)
}

/// The song that waits for its stream gets one and starts.
fn open(player: &mut Player<FakeEngine>) {
    let fetch = player.due_fetch().expect("a fetch is due");
    let media = Media::Stream {
        url: "https://a.googlevideo.com/x".to_owned(),
        headers: Vec::new(),
        expires_at: None,
    };
    player.finish_fetch(fetch.ticket, Ok(media)).unwrap();
    player.on_engine_event(EngineEvent::Loaded).unwrap();
}

fn upcoming(player: &Player<FakeEngine>) -> Vec<(String, bool)> {
    player
        .queue_slice(0, 50)
        .items
        .into_iter()
        .map(|item| (item.track.title, item.autoplay))
        .collect()
}

fn picks(numbers: &[u32]) -> Vec<(String, bool)> {
    numbers
        .iter()
        .map(|n| (format!("Track {n}"), true))
        .collect()
}

fn title(player: &Player<FakeEngine>) -> String {
    player.state().current.unwrap().track.title
}

/// A song played by itself, outside the Queue.
fn stand_alone(player: &mut Player<FakeEngine>, n: u128) {
    let source = SourceRef {
        kind: SourceKind::YouTube,
        id: format!("v{n}"),
    };
    let row = TrackRow {
        id: id(n),
        ..TrackRow::untagged(format!("Track {n}"))
    };
    let (key, _) = player.begin_stream(source, row);
    let media = Media::Stream {
        url: "https://a.googlevideo.com/x".to_owned(),
        headers: Vec::new(),
        expires_at: None,
    };
    player.finish_stream(key, Ok(media)).unwrap();
    player.on_engine_event(EngineEvent::Loaded);
}

#[test]
fn a_radio_of_another_song_plays_it_and_the_songs_follow_when_they_arrive() {
    let (mut player, _) = rig();
    player.play_list(FakeTracks::ids(3), 0).unwrap();
    let ticket = player.claim_radio();

    let started = player.start_radio(ticket, id(7), id(7)).unwrap();

    assert_eq!(started.current.unwrap().track.title, "Track 7");
    assert_eq!((started.history, started.upcoming), (0, 0));
    assert_eq!(player.due_fetch().unwrap().source.id, "v7");
    assert!(player.awaits_radio(ticket));
    let state = player.finish_radio(ticket, vec![id(8), id(9)]).unwrap();
    assert_eq!(title(&player), "Track 7");
    assert_eq!(state.upcoming, 2);
    assert_eq!(upcoming(&player), picks(&[8, 9]));
}

#[test]
fn the_current_song_keeps_playing_and_only_the_upcoming_are_replaced() {
    let (mut player, engine) = rig();
    player.play_list(FakeTracks::ids(4), 1).unwrap();
    open(&mut player);
    engine.fake().position = Duration::from_secs(40);
    let loads = engine.fake().loads.len();
    let stops = engine.fake().stops;
    let key = player.state().current.unwrap().key;
    let ticket = player.claim_radio();

    player.start_radio(ticket, id(2), id(2)).unwrap();
    let state = player.finish_radio(ticket, vec![id(9), id(10)]).unwrap();

    assert_eq!(state.status, PlaybackStatus::Playing);
    assert_eq!(state.current.unwrap().key, key);
    assert_eq!(state.history, 1);
    assert_eq!(state.position_ms, 40_000);
    assert_eq!(upcoming(&player), picks(&[9, 10]));
    assert_eq!(engine.fake().loads.len(), loads);
    assert_eq!(engine.fake().stops, stops);
}

#[test]
fn a_paused_current_song_goes_on_where_it_was() {
    let (mut player, engine) = rig();
    player.play_list(FakeTracks::ids(2), 0).unwrap();
    open(&mut player);
    engine.fake().position = Duration::from_secs(40);
    player.toggle_play().unwrap();
    let loads = engine.fake().loads.len();
    let ticket = player.claim_radio();

    let state = player.start_radio(ticket, id(1), id(1)).unwrap();

    assert_eq!(state.status, PlaybackStatus::Playing);
    assert_eq!(state.position_ms, 40_000);
    assert_eq!(engine.fake().loads.len(), loads);
}

#[test]
fn a_stand_alone_song_becomes_the_first_entry_and_keeps_playing() {
    let (mut player, engine) = rig();
    stand_alone(&mut player, 5);
    let loads = engine.fake().loads.len();
    let key = player.state().current.unwrap().key;
    let ticket = player.claim_radio();

    player.start_radio(ticket, id(5), id(5)).unwrap();
    let state = player.finish_radio(ticket, vec![id(6)]).unwrap();

    assert_eq!(state.current.unwrap().key, key);
    assert_eq!(state.status, PlaybackStatus::Playing);
    assert_eq!(upcoming(&player), picks(&[6]));
    assert!(state.can_next);
    assert_eq!(engine.fake().loads.len(), loads);
}

#[test]
fn a_stand_alone_song_the_library_knows_under_another_id_is_not_started_again() {
    let (mut player, engine) = rig();
    stand_alone(&mut player, 15);
    let loads = engine.fake().loads.len();
    let ticket = player.claim_radio();

    // The row shows 15; the library keeps the song as 5.
    player.start_radio(ticket, id(5), id(15)).unwrap();
    player.finish_radio(ticket, vec![id(6)]).unwrap();

    assert_eq!(engine.fake().loads.len(), loads);
    assert_eq!(upcoming(&player), picks(&[6]));
}

#[test]
fn a_radio_that_resolves_after_a_later_press_changes_nothing() {
    type Press = fn(&mut Player<FakeEngine>);
    let presses: [(&str, Press); 4] = [
        ("pause", |p| {
            p.toggle_play().unwrap();
        }),
        ("next", |p| {
            p.next_track().unwrap();
        }),
        ("previous", |p| {
            p.previous_track().unwrap();
        }),
        ("a row of the queue", |p| {
            let key = p.queue.upcoming()[0].key;
            p.jump_to_entry(key).unwrap();
        }),
    ];
    for (name, press) in presses {
        for seed in [id(2), id(7)] {
            let (mut player, _) = rig();
            player.play_list(FakeTracks::ids(4), 1).unwrap();
            open(&mut player);
            let ticket = player.claim_radio();

            press(&mut player);
            let before = player.state();

            assert_eq!(player.start_radio(ticket, seed, seed), None, "{name}");
            assert_eq!(player.state(), before, "{name}");
        }
    }
}

#[test]
fn songs_still_arrive_for_a_radio_that_was_paused_after_it_started() {
    let (mut player, _) = rig();
    player.play_list(FakeTracks::ids(2), 0).unwrap();
    open(&mut player);
    let ticket = player.claim_radio();
    player.start_radio(ticket, id(1), id(1)).unwrap();

    player.toggle_play().unwrap();

    let state = player.finish_radio(ticket, vec![id(9)]).unwrap();
    assert_eq!(state.status, PlaybackStatus::Paused);
    assert_eq!(upcoming(&player), picks(&[9]));
}

#[test]
fn a_newer_radio_replaces_one_that_waits() {
    let (mut player, _) = rig();
    let old = player.claim_radio();
    player.start_radio(old, id(1), id(1)).unwrap();
    let new = player.claim_radio();

    assert!(!player.awaits_radio(old));
    assert_eq!(player.start_radio(old, id(2), id(2)), None);
    player.start_radio(new, id(3), id(3)).unwrap();
    let before = player.state();
    assert_eq!(player.finish_radio(old, vec![id(9)]), None);
    assert_eq!(player.state(), before);
    assert!(player.finish_radio(new, vec![id(10)]).is_some());
    assert_eq!(upcoming(&player), picks(&[10]));
}

#[test]
fn a_new_list_replaces_a_radio_that_waits() {
    type NewList = fn(&mut Player<FakeEngine>);
    let lists: [(&str, NewList); 4] = [
        ("a list", |p| {
            p.play_list(FakeTracks::ids(3), 0).unwrap();
        }),
        ("a live song", |p| stand_alone(p, 12)),
        ("a file", |p| {
            let media = Media::File("song.mp3".into());
            p.play_media(media, TrackRow::untagged("A file".to_owned()));
        }),
        ("a cleared queue", |p| {
            p.enqueue(id(4), Placement::Last).unwrap();
            p.clear_queue().unwrap();
        }),
    ];
    for (name, new_list) in lists {
        let (mut player, _) = rig();
        let ticket = player.claim_radio();
        player.start_radio(ticket, id(1), id(1)).unwrap();

        new_list(&mut player);
        let before = player.state();

        assert!(!player.awaits_radio(ticket), "{name}");
        assert!(player.radio_context(ticket).is_none(), "{name}");
        assert_eq!(player.finish_radio(ticket, vec![id(9)]), None, "{name}");
        assert_eq!(player.state(), before, "{name}");
    }
}

#[test]
fn moving_on_does_not_replace_a_radio_that_waits() {
    let (mut player, _) = rig();
    player.play_list(FakeTracks::ids(3), 0).unwrap();
    let ticket = player.claim_radio();
    player.start_radio(ticket, id(1), id(1)).unwrap();

    player.next_track().unwrap();

    assert!(player.awaits_radio(ticket));
    player.finish_radio(ticket, vec![id(2), id(9)]).unwrap();
    // Never the song that plays.
    assert_eq!(upcoming(&player), picks(&[9]));
}

#[test]
fn songs_the_user_queues_while_it_waits_stay_ahead() {
    let (mut player, _) = rig();
    player.play_list(FakeTracks::ids(3), 0).unwrap();
    let ticket = player.claim_radio();
    player.start_radio(ticket, id(1), id(1)).unwrap();

    player.enqueue(id(15), Placement::Next).unwrap();
    let context = player.radio_context(ticket).unwrap();
    player.finish_radio(ticket, vec![id(9)]).unwrap();

    assert_eq!(context.upcoming, [id(15)]);
    assert_eq!(
        upcoming(&player),
        [("Track 15".to_owned(), false), ("Track 9".to_owned(), true)]
    );
}

#[test]
fn a_radio_is_picked_after_the_history_and_the_current_song() {
    let (mut player, _) = rig();
    player.play_list(FakeTracks::ids(4), 2).unwrap();
    let ticket = player.claim_radio();
    player.start_radio(ticket, id(3), id(3)).unwrap();

    let context = player.radio_context(ticket).unwrap();

    assert_eq!(context.history, [id(1), id(2)]);
    assert_eq!(context.current, id(3));
    assert!(context.upcoming.is_empty());
}

#[test]
fn a_radio_is_taken_once_and_one_without_songs_changes_nothing() {
    let (mut player, _) = rig();
    player.play_list(FakeTracks::ids(3), 0).unwrap();
    let ticket = player.claim_radio();
    player.start_radio(ticket, id(1), id(1)).unwrap();
    let before = player.state();

    assert_eq!(player.finish_radio(ticket, Vec::new()), None);
    assert_eq!(player.finish_radio(ticket, vec![id(1)]), None);
    assert_eq!(player.state(), before);

    player.finish_radio(ticket, vec![id(9)]).unwrap();
    assert!(!player.awaits_radio(ticket));
    assert_eq!(player.finish_radio(ticket, vec![id(10)]), None);
    assert_eq!(upcoming(&player), picks(&[9]));
}

#[test]
fn only_the_next_songs_of_a_radio_are_resolved_ahead() {
    let (mut player, _) = rig();
    let ticket = player.claim_radio();
    player.start_radio(ticket, id(1), id(1)).unwrap();
    open(&mut player);

    player
        .finish_radio(ticket, (2..=12).map(id).collect())
        .unwrap();

    let lookup = player.due_lookup().expect("the next entries are read");
    assert_eq!(lookup.run().len(), 2);
}

/// The picked song is one its service will not stream.
fn unavailable(player: &mut Player<FakeEngine>) {
    let fetch = player.due_fetch().expect("a fetch is due");
    let no = NoStream {
        reason: "this song is unavailable".to_owned(),
        retry: false,
        skip: true,
        counts: true,
    };
    player.finish_fetch(fetch.ticket, Err(no)).unwrap();
}

#[test]
fn a_picked_song_that_cannot_be_played_is_passed_over_once_its_songs_arrive() {
    let (mut player, _) = rig();
    let ticket = player.claim_radio();
    player.start_radio(ticket, id(7), id(7)).unwrap();
    unavailable(&mut player);

    let state = player.finish_radio(ticket, vec![id(8), id(9)]).unwrap();

    assert_eq!(state.status, PlaybackStatus::Loading);
    assert_eq!(title(&player), "Track 8");
    assert_eq!(upcoming(&player), picks(&[9]));
    let notice = state.skipped.expect("the skip is said");
    assert!(notice.message.contains("Track 7"), "{}", notice.message);
    open(&mut player);
}

#[test]
fn a_picked_song_that_was_tried_again_is_left_to_that_try() {
    let (mut player, _) = rig();
    let ticket = player.claim_radio();
    player.start_radio(ticket, id(7), id(7)).unwrap();
    unavailable(&mut player);
    player.toggle_play().unwrap();

    player.finish_radio(ticket, vec![id(8)]).unwrap();

    assert_eq!(title(&player), "Track 7");
}

#[test]
fn a_picked_song_paused_while_it_was_tried_again_stays_paused() {
    let (mut player, _) = rig();
    let ticket = player.claim_radio();
    player.start_radio(ticket, id(7), id(7)).unwrap();
    unavailable(&mut player);
    player.toggle_play().unwrap();
    let again = player.due_fetch().expect("it is asked for again");
    let paused = player.toggle_play().unwrap();
    assert_eq!(paused.status, PlaybackStatus::Paused);
    let no = NoStream {
        reason: "gone".to_owned(),
        retry: false,
        skip: true,
        counts: false,
    };
    player.finish_fetch(again.ticket, Err(no));

    let state = player.finish_radio(ticket, vec![id(8)]).unwrap();

    assert_eq!(title(&player), "Track 7");
    assert!(
        !matches!(
            state.status,
            PlaybackStatus::Loading | PlaybackStatus::Playing
        ),
        "{:?}",
        state.status
    );
}

#[test]
fn a_radio_waits_for_the_songs_first_run_only_and_not_for_the_retries() {
    let (mut player, _) = rig();
    let ticket = player.claim_radio();
    player.start_radio(ticket, id(7), id(7)).unwrap();
    let mut told = player.song_served(ticket);
    let fetch = player.due_fetch().expect("a fetch is due");
    assert!(told.try_recv().is_err(), "held while the run is under way");

    let no = NoStream {
        reason: "the network is down".to_owned(),
        retry: true,
        skip: true,
        counts: false,
    };
    let state = player.finish_fetch(fetch.ticket, Err(no)).unwrap();

    assert_eq!(state.status, PlaybackStatus::Reconnecting);
    assert!(told.try_recv().is_ok(), "held through the retries");
    assert!(player.song_served(ticket).try_recv().is_ok());
}
