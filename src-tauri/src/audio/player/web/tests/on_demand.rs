//! A queued song with no match yet and no way into the web player: its match is
//! asked for once, at its turn.

use super::*;

/// As [`rig`], where matching has yet to reach the unmatched songs and no start
/// is allowed.
fn unmatched(count: u128, songs: &[u128]) -> Rig {
    let rig = rig(count, &[], songs);
    rig.waits(songs);
    rig.ready(false);
    rig
}

impl Rig {
    fn waits(&self, songs: &[u128]) {
        let ids = songs.iter().map(|&n| Uuid::from_u128(n));
        self.library.waiting.lock().unwrap().extend(ids);
    }

    /// The match that is asked for: its ticket and its song.
    fn asked(&mut self) -> Option<(u32, u128)> {
        let request = self.player.due_match()?;
        Some((request.ticket, request.track.as_u128()))
    }

    /// The search asked for finds nothing.
    fn finds_nothing(&mut self) -> PlayerState {
        let (ticket, _) = self.asked().expect("a match is asked for");
        self.player.finish_match(ticket).expect("a change")
    }
}

#[test]
fn a_waiting_song_asks_for_its_match_once() {
    let mut rig = unmatched(2, &[1]);

    let state = rig.play(2, 0);

    assert_eq!(state.status, PlaybackStatus::Loading);
    assert_eq!(title(&state), "Track 1");
    assert_eq!(state.skipped, None);
    assert_eq!(rig.asked().unwrap().1, 1);
    assert_eq!(rig.asked(), None);
    assert_eq!(rig.due(), None);
    assert_eq!(rig.loads(), []);
}

#[test]
fn the_match_that_is_found_is_resolved_and_played() {
    let mut rig = unmatched(1, &[1]);
    rig.play(1, 0);
    let (ticket, _) = rig.asked().unwrap();
    rig.library.spotify(1, true);

    let state = rig.player.finish_match(ticket).unwrap();

    assert_eq!(state.status, PlaybackStatus::Loading);
    assert!(!state.current.unwrap().track.unmatched);
    assert_eq!(rig.resolve(), "v1");
    assert_eq!(rig.last_load(), (stream("v1"), 0));
    assert!(rig.engine.fake().playing);
}

#[test]
fn a_song_with_still_no_match_is_skipped_with_a_notice() {
    let mut rig = unmatched(2, &[1]);
    rig.play(2, 0);

    let state = rig.finds_nothing();

    assert_eq!(title(&state), "Track 2");
    assert_eq!(
        state.skipped.unwrap().message,
        "Lumen skipped “Track 1”: it has no match yet."
    );
    assert_eq!(rig.asked(), None);
    assert_eq!(rig.due().unwrap().1, "v2");
}

#[test]
fn with_nothing_to_go_on_to_a_song_without_a_match_stops_with_the_reason() {
    let mut rig = unmatched(1, &[1]);
    rig.play(1, 0);

    let state = rig.finds_nothing();

    assert_eq!(state.status, PlaybackStatus::Error);
    assert_eq!(
        state.error.as_deref(),
        Some("Lumen could not play “Track 1”: it has no match yet.")
    );
    assert_eq!(rig.asked(), None);
}

#[test]
fn the_web_player_comes_before_the_search_for_a_match() {
    let mut rig = unmatched(1, &[1]);
    rig.ready(true);

    rig.play(1, 0);

    assert_eq!(rig.last_load(), (web(1), 0));
    assert_eq!(rig.asked(), None);
}

#[test]
fn a_web_song_that_fails_without_a_match_asks_for_one_then_is_skipped() {
    let mut rig = unmatched(2, &[1]);
    rig.ready(true);
    rig.play(2, 0);

    let state = rig.event(EngineEvent::Failed);

    assert_eq!(title(&state), "Track 1");
    let state = rig.finds_nothing();
    assert_eq!(title(&state), "Track 2");
    assert_eq!(rig.asked(), None);
}

#[test]
fn without_the_playback_account_a_waiting_song_is_passed_over_unasked() {
    let mut rig = unmatched(2, &[1]);
    rig.library.connected.store(false, Ordering::SeqCst);

    let state = rig.play(2, 0);

    assert_eq!(title(&state), "Track 2");
    assert_eq!(
        state.skipped.unwrap().message,
        "“Track 1” is not matched yet."
    );
    assert_eq!(rig.asked(), None);
}

#[test]
fn a_song_matching_has_given_up_on_is_not_asked_about_again() {
    let mut rig = rig(2, &[], &[1]);
    rig.ready(false);

    let state = rig.play(2, 0);

    assert_eq!(title(&state), "Track 2");
    assert_eq!(rig.asked(), None);
}

#[test]
fn moving_on_makes_the_search_asked_for_stale() {
    let mut rig = unmatched(2, &[1]);
    rig.play(2, 0);
    let (ticket, _) = rig.asked().unwrap();
    assert!(rig.player.awaits_match(ticket));

    rig.player.next_track().unwrap();

    assert!(!rig.player.awaits_match(ticket));
    assert_eq!(rig.player.finish_match(ticket), None);
}

#[test]
fn previous_on_the_first_song_does_not_search_a_second_time() {
    let mut rig = unmatched(1, &[1]);
    rig.play(1, 0);
    let (ticket, _) = rig.asked().unwrap();

    rig.player.previous_track();

    assert_eq!(rig.asked(), None);
    assert!(rig.player.awaits_match(ticket));
}

#[test]
fn a_paused_song_with_no_match_stays_current() {
    let mut rig = unmatched(2, &[1]);
    rig.play(2, 0);
    rig.player.toggle_play();

    let state = rig.finds_nothing();

    assert_eq!(title(&state), "Track 1");
    assert_eq!(state.status, PlaybackStatus::Error);
    // Pressing play is a new try, with a search of its own.
    rig.player.toggle_play().unwrap();
    assert_eq!(rig.asked().unwrap().1, 1);
}

#[test]
fn songs_that_all_go_unfound_stop_after_a_few_searches() {
    let songs: Vec<u128> = (1..=20).collect();
    let mut rig = unmatched(20, &songs);
    rig.play(20, 0);
    let mut searches = 0;

    while let Some((ticket, _)) = rig.asked() {
        searches += 1;
        rig.player.finish_match(ticket);
    }

    assert_eq!(searches, 6);
    assert_eq!(rig.player.state().status, PlaybackStatus::Error);
}

#[test]
fn going_back_to_a_song_with_no_match_goes_further_back() {
    let mut rig = unmatched(3, &[2]);
    rig.play(3, 2);

    rig.player.previous_track().unwrap();
    let state = rig.finds_nothing();

    assert_eq!(title(&state), "Track 1");
    assert_eq!(rig.due().unwrap().1, "v1");
}

#[test]
fn a_song_that_went_unfound_on_the_way_back_is_not_asked_about_again() {
    let mut rig = unmatched(3, &[1, 2]);
    rig.play(3, 2);
    rig.player.previous_track().unwrap();
    let mut searched = Vec::new();

    while let Some((ticket, song)) = rig.asked() {
        searched.push(song);
        rig.player.finish_match(ticket);
    }

    assert_eq!(searched, [2, 1]);
    assert_eq!(title(&rig.player.state()), "Track 3");
    assert_eq!(rig.due().unwrap().1, "v3");
}

#[test]
fn previous_on_the_first_song_keeps_the_misses_of_the_search_under_way() {
    let mut rig = unmatched(3, &[1, 2]);
    rig.play(3, 2);
    rig.player.previous_track().unwrap();
    rig.finds_nothing();
    let (ticket, song) = rig.asked().unwrap();
    assert_eq!(song, 1);

    rig.player.previous_track().unwrap();
    rig.player.finish_match(ticket).unwrap();

    assert_eq!(rig.asked(), None);
    assert_eq!(title(&rig.player.state()), "Track 3");
}

#[test]
fn asking_again_for_a_song_that_went_unfound_searches_it_again() {
    let mut rig = unmatched(2, &[1]);
    rig.play(2, 0);
    rig.finds_nothing();

    rig.player.previous_track().unwrap();

    assert_eq!(rig.asked().unwrap().1, 1);
}

#[test]
fn a_match_asked_for_after_a_failure_goes_on_from_where_the_song_had_come_to() {
    let mut rig = unmatched(1, &[1]);
    rig.ready(true);
    rig.play(1, 0);
    rig.opens(200);
    rig.at(50);
    rig.event(EngineEvent::Failed);
    let (ticket, _) = rig.asked().expect("a match is asked for");
    rig.library.spotify(1, true);

    let state = rig.player.finish_match(ticket).unwrap();

    assert_eq!(state.position_ms, 50_000);
    rig.resolve();
    assert_eq!(rig.last_load(), (stream("v1"), 50));
}

#[test]
fn only_trying_again_asks_to_search_whatever_the_last_search_found() {
    let mut rig = unmatched(2, &[1]);
    rig.play(2, 0);
    let first = rig.player.due_match().unwrap();
    assert!(!first.again);
    rig.player.finish_match(first.ticket);

    // Going back to the song is no new try.
    rig.player.previous_track().unwrap();
    let back = rig.player.due_match().unwrap();
    assert!(!back.again);

    // Stopped on it with the reason, "Try again" is one.
    rig.player.toggle_play();
    rig.player.finish_match(back.ticket).unwrap();
    rig.player.toggle_play().unwrap();

    assert!(rig.player.due_match().unwrap().again);
}

/// A song the web player failed and no search placed, stopped with the reason.
fn failed_and_unfound() -> Rig {
    let mut rig = unmatched(1, &[1]);
    rig.ready(true);
    rig.play(1, 0);
    rig.event(EngineEvent::Failed);
    rig.finds_nothing();
    rig
}

#[test]
fn trying_again_still_searches_after_the_web_player_fails_the_song_once_more() {
    let mut rig = failed_and_unfound();

    rig.player.toggle_play().unwrap();
    // The web player comes first.
    assert_eq!(rig.asked(), None);
    rig.event(EngineEvent::Failed);

    assert!(rig.player.due_match().unwrap().again);
}

#[test]
fn a_try_that_came_to_play_asks_for_no_search_of_its_own_later() {
    let mut rig = failed_and_unfound();
    rig.player.toggle_play().unwrap();
    rig.opens(200);

    rig.event(EngineEvent::Failed);

    assert!(!rig.player.due_match().unwrap().again);
}
