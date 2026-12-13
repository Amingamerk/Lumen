//! Which source a song plays from: its match unless the user picks another, and
//! the change of source while it is current.

use super::*;

fn soundcloud(n: u128) -> SourceRef {
    SourceRef::soundcloud(&format!("s{n}"))
}

impl Rig {
    /// Track `n` as a song on all three services.
    fn everywhere(&self, n: u128) {
        let mut track = FakeTracks::track(n);
        let spotify = SourceRef {
            kind: SourceKind::Spotify,
            id: spotify_id(n),
        };
        track.sources.push(soundcloud(n));
        track.sources.insert(0, spotify);
        self.library.tracks.add(track);
    }

    fn bar(&self, source: SourceRef) {
        self.library.barred.lock().unwrap().push(source);
    }

    fn play_from(&mut self, count: u128, source: SourceKind) -> PlayerState {
        let ids = FakeTracks::ids(count);
        self.player.play_list_from(ids, 0, Some(source)).unwrap()
    }

    fn switch(&mut self, source: SourceKind) -> PlayerState {
        let changed = self.player.switch_source(source).unwrap();
        changed.expect("a change")
    }

    /// Nothing changes, and the engine is not asked for anything.
    fn stays(&mut self, source: SourceKind) {
        let (loads, stops) = (self.loads(), self.engine.fake().stops);
        assert_eq!(self.player.switch_source(source), Ok(None));
        assert_eq!(self.loads(), loads);
        assert_eq!(self.engine.fake().stops, stops);
    }

    fn refused(&mut self, source: SourceKind) -> PlayerError {
        let (loads, stops) = (self.loads(), self.engine.fake().stops);
        let before = self.player.state();
        let error = self.player.switch_source(source).expect_err("refused");
        assert_eq!(self.loads(), loads);
        assert_eq!(self.engine.fake().stops, stops);
        assert_eq!(self.player.state(), before);
        error
    }
}

/// A queue of one matched Spotify song, 50 s into its match.
fn on_youtube() -> Rig {
    let mut rig = rig(1, &[1], &[]);
    rig.play(1, 0);
    rig.resolve();
    rig.opens(200);
    rig.at(50);
    rig
}

/// The same song, 50 s into the web player.
fn on_spotify() -> Rig {
    let mut rig = rig(1, &[1], &[]);
    rig.play_spotify(1, 0);
    rig.opens(200);
    rig.at(50);
    rig
}

#[test]
fn a_song_pressed_on_its_spotify_badge_plays_in_the_web_player() {
    let mut rig = rig(1, &[1], &[]);

    rig.play_spotify(1, 0);

    assert_eq!(rig.loads(), [(web(1), Duration::ZERO)]);
    assert_eq!(rig.due(), None);
    assert_eq!(rig.opens(200).service, Some(SourceKind::Spotify));
}

#[test]
fn the_choice_is_for_the_song_pressed_only() {
    let mut rig = rig(2, &[1, 2], &[]);
    rig.play_spotify(2, 0);
    rig.opens(200);

    rig.player.next_track().unwrap();

    assert_eq!(rig.resolve(), "v2");
    assert!(rig.loads().iter().all(|(media, _)| *media != web(2)));
}

#[test]
fn a_spotify_choice_that_may_not_start_plays_the_match() {
    let mut rig = rig(1, &[1], &[]);
    rig.ready(false);

    rig.play_spotify(1, 0);

    assert_eq!(rig.loads(), []);
    assert_eq!(rig.resolve(), "v1");
}

#[test]
fn an_ad_or_error_in_a_chosen_spotify_song_falls_back_to_the_match() {
    // The driver reports both as a failed song.
    let mut rig = on_spotify();

    rig.event(EngineEvent::Failed);

    assert_eq!(rig.resolve(), "v1");
    assert_eq!(rig.last_load(), (stream("v1"), 50));
}

#[test]
fn a_chosen_youtube_or_soundcloud_source_is_the_one_resolved() {
    for (kind, id) in [(SourceKind::YouTube, "v1"), (SourceKind::SoundCloud, "s1")] {
        let mut rig = rig(1, &[], &[]);
        rig.everywhere(1);

        rig.play_from(1, kind);

        assert_eq!(rig.resolve(), id);
        assert_eq!(rig.loads().len(), 1);
    }
}

#[test]
fn a_chosen_source_that_cannot_be_streamed_gives_way_to_the_usual_one() {
    let mut rig = rig(1, &[], &[]);
    rig.everywhere(1);
    rig.bar(soundcloud(1));

    rig.play_from(1, SourceKind::SoundCloud);

    assert_eq!(rig.resolve(), "v1");
}

#[test]
fn a_song_whose_only_stream_is_barred_plays_in_the_web_player() {
    let mut rig = rig(1, &[], &[1]);
    let mut track = rig.library.tracks.track(Uuid::from_u128(1)).unwrap();
    track.sources.push(soundcloud(1));
    rig.library.tracks.add(track);
    rig.bar(soundcloud(1));

    rig.play(1, 0);

    assert_eq!(rig.last_load(), (web(1), 0));
}

#[test]
fn switching_to_spotify_goes_on_from_the_same_place_in_the_web_player() {
    let mut rig = on_youtube();

    let state = rig.switch(SourceKind::Spotify);

    assert_eq!(rig.last_load(), (web(1), 50));
    assert_eq!(state.status, PlaybackStatus::Loading);
    assert_eq!(state.position_ms, 50_000);
    assert!(rig.engine.fake().playing);
    assert_eq!(rig.opens(200).service, Some(SourceKind::Spotify));
}

#[test]
fn switching_a_paused_song_leaves_it_paused() {
    for to_spotify in [true, false] {
        let mut rig = if to_spotify {
            on_youtube()
        } else {
            on_spotify()
        };
        rig.player.toggle_play();

        if to_spotify {
            rig.switch(SourceKind::Spotify);
        } else {
            rig.switch(SourceKind::YouTube);
            rig.resolve();
        }

        assert!(!rig.engine.fake().playing, "to Spotify: {to_spotify}");
        assert_eq!(rig.opens(200).status, PlaybackStatus::Paused);
    }
}

#[test]
fn switching_to_youtube_lets_go_of_the_web_player_and_resumes_there() {
    let mut rig = on_spotify();
    let stops = rig.engine.fake().stops;

    let state = rig.switch(SourceKind::YouTube);

    assert!(rig.engine.fake().stops > stops);
    assert_eq!(state.status, PlaybackStatus::Loading);
    assert_eq!(state.position_ms, 50_000);
    assert_eq!(state.duration_ms, 200_000);
    assert_eq!(rig.resolve(), "v1");
    assert_eq!(rig.last_load(), (stream("v1"), 50));
    assert!(rig.engine.fake().playing);
}

#[test]
fn switching_between_youtube_and_soundcloud_resumes_there() {
    let mut rig = rig(1, &[], &[]);
    rig.everywhere(1);
    rig.play(1, 0);
    rig.resolve();
    rig.opens(200);
    rig.at(50);

    rig.switch(SourceKind::SoundCloud);

    assert_eq!(rig.resolve(), "s1");
    let state = rig.opens(200);
    assert_eq!(state.service, Some(SourceKind::SoundCloud));
}

#[test]
fn switching_back_before_the_web_player_opens_keeps_the_place() {
    let mut rig = on_youtube();
    rig.switch(SourceKind::Spotify);

    rig.switch(SourceKind::YouTube);

    rig.resolve();
    assert_eq!(rig.last_load(), (stream("v1"), 50));
}

#[test]
fn switching_to_the_source_that_plays_changes_nothing() {
    on_youtube().stays(SourceKind::YouTube);
    on_spotify().stays(SourceKind::Spotify);
}

#[test]
fn switching_with_nothing_queued_changes_nothing() {
    rig(1, &[1], &[]).stays(SourceKind::Spotify);
}

#[test]
fn switching_a_song_that_ended_plays_it_from_the_start() {
    let mut rig = on_youtube();
    rig.at(200);
    rig.event(EngineEvent::Ended);

    rig.switch(SourceKind::Spotify);

    assert_eq!(rig.last_load(), (web(1), 0));
    assert!(rig.engine.fake().playing);
}

#[test]
fn a_switch_to_a_source_the_song_lacks_is_refused() {
    let mut rig = on_youtube();

    let error = rig.refused(SourceKind::SoundCloud);

    assert_eq!(
        error.to_string(),
        "“Track 1” cannot be played from SoundCloud"
    );
}

#[test]
fn a_switch_to_a_barred_source_is_refused() {
    let mut rig = rig(1, &[], &[]);
    rig.everywhere(1);
    rig.bar(soundcloud(1));
    rig.play(1, 0);
    rig.resolve();

    rig.refused(SourceKind::SoundCloud);
}

#[test]
fn a_switch_to_spotify_is_refused_while_it_is_paused_or_not_connected() {
    let mut rig = on_youtube();
    rig.ready(false);
    assert_eq!(rig.refused(SourceKind::Spotify), PlayerError::SpotifyPaused);

    rig.library.connected.store(false, Ordering::SeqCst);
    assert_eq!(
        rig.refused(SourceKind::Spotify).to_string(),
        "“Track 1” cannot be played from Spotify"
    );
}

#[test]
fn a_switch_the_web_player_refuses_goes_on_with_the_match() {
    let mut rig = on_youtube();
    rig.engine.fake().refuse = Some(EngineError::Unplayable);

    let state = rig.switch(SourceKind::Spotify);

    assert_eq!(
        state.skipped.expect("a notice").message,
        "Spotify's player stopped on “Track 1”, so Lumen plays its match."
    );
    rig.engine.fake().refuse = None;
    rig.resolve();
    assert_eq!(rig.last_load(), (stream("v1"), 50));
}

#[test]
fn switching_to_spotify_after_it_failed_gives_it_a_new_chance() {
    let mut rig = on_spotify();
    rig.player.set_repeat(Repeat::One);
    rig.event(EngineEvent::Failed);
    rig.resolve();
    rig.opens(200);
    rig.switch(SourceKind::Spotify);
    rig.opens(200);
    rig.at(200);

    rig.event(EngineEvent::Ended);

    assert_eq!(rig.last_load(), (web(1), 0));
    assert!(rig.engine.fake().keep);
}

/// Lets the song that started open, whether or not its stream is asked anew.
fn reopens(rig: &mut Rig) -> PlayerState {
    if let Some((ticket, video)) = rig.due() {
        let found = Ok(stream(&video));
        rig.player.finish_fetch(ticket, found).unwrap();
    }
    rig.opens(200)
}

#[test]
fn previous_restarts_a_song_from_the_source_the_user_picked() {
    let mut rig = rig(1, &[], &[]);
    rig.everywhere(1);
    rig.play_from(1, SourceKind::SoundCloud);
    reopens(&mut rig);

    rig.player.previous_track().unwrap();

    assert_eq!(reopens(&mut rig).service, Some(SourceKind::SoundCloud));
}

#[test]
fn a_repeating_queue_comes_round_to_the_picked_source() {
    let mut rig = rig(2, &[], &[]);
    rig.everywhere(1);
    rig.play_from(2, SourceKind::SoundCloud);
    reopens(&mut rig);
    rig.player.set_repeat(Repeat::All);
    rig.player.next_track().unwrap();
    reopens(&mut rig);

    // Resolved ahead of its turn from that source too.
    let found = rig.player.due_lookup().expect("a lookup").run();
    rig.player.learn(found);
    let ahead = rig.player.due_ahead().expect("a fetch ahead");
    assert_eq!(ahead.source, soundcloud(1));
    let until = Ok(Some(NOW_S + 21_600));
    rig.player.finish_ahead(ahead.ticket, until);

    rig.player.next_track().unwrap();
    assert_eq!(reopens(&mut rig).service, Some(SourceKind::SoundCloud));
}

#[test]
fn a_later_switch_takes_the_place_of_the_picked_source() {
    let mut rig = rig(1, &[], &[]);
    rig.everywhere(1);
    rig.play_from(1, SourceKind::SoundCloud);
    reopens(&mut rig);
    rig.switch(SourceKind::YouTube);
    reopens(&mut rig);

    rig.player.previous_track().unwrap();

    assert_eq!(reopens(&mut rig).service, Some(SourceKind::YouTube));
}

#[test]
fn previous_restarts_a_song_picked_on_spotify_in_the_web_player() {
    let mut rig = on_spotify();
    rig.at(1);

    rig.player.previous_track().unwrap();

    assert_eq!(rig.last_load(), (web(1), 0));
}

#[test]
fn a_repeating_queue_keeps_the_web_player_for_a_song_picked_on_spotify() {
    let mut rig = rig(2, &[1, 2], &[]);
    rig.play_spotify(2, 0);
    rig.opens(200);
    rig.player.set_repeat(Repeat::All);
    rig.player.next_track().unwrap();
    reopens(&mut rig);

    let found = rig.player.due_lookup().expect("a lookup").run();
    rig.player.learn(found);

    assert_eq!(rig.player.due_ahead(), None, "no match is resolved ahead");
    rig.player.next_track().unwrap();
    assert_eq!(rig.last_load(), (web(1), 0));
}

#[test]
fn a_repeating_queue_leaves_a_picked_song_the_web_player_failed_to_its_match() {
    let mut rig = rig(1, &[1], &[]);
    rig.play_spotify(1, 0);
    rig.event(EngineEvent::Failed);
    reopens(&mut rig);
    rig.player.set_repeat(Repeat::All);

    rig.player.next_track().unwrap();

    assert_eq!(reopens(&mut rig).service, Some(SourceKind::YouTube));
}

/// Track `n` pressed on its SoundCloud badge as a search result: it plays by
/// itself, outside the Queue. Gives the number of the press.
fn alone_on_soundcloud(rig: &mut Rig, n: u128) -> u64 {
    let row = TrackRow::from(&rig.library.tracks.track(Uuid::from_u128(n)).unwrap());
    let press = rig.player.claim_press();
    let (key, _) = rig.player.begin_stream(soundcloud(n), row);
    rig.player.finish_stream(key, Ok(stream("s1")));
    rig.opens(200);
    press
}

/// That song once the library keeps it and it is the Queue's only entry.
fn followed_on_soundcloud(rig: &mut Rig) {
    let press = alone_on_soundcloud(rig, 1);
    let queued = rig.player.queue_alone(press, Uuid::from_u128(1));
    queued.expect("it is queued");
}

#[test]
fn previous_restarts_a_followed_search_pick_from_its_source() {
    let mut rig = rig(1, &[], &[]);
    rig.everywhere(1);
    followed_on_soundcloud(&mut rig);

    rig.player.previous_track().unwrap();

    assert_eq!(reopens(&mut rig).service, Some(SourceKind::SoundCloud));
}

#[test]
fn a_repeating_queue_comes_round_to_a_followed_search_pick_from_its_source() {
    let mut rig = rig(2, &[], &[]);
    rig.everywhere(1);
    followed_on_soundcloud(&mut rig);
    rig.player
        .enqueue(Uuid::from_u128(2), Placement::Last)
        .unwrap();
    rig.player.set_repeat(Repeat::All);
    rig.player.next_track().unwrap();
    reopens(&mut rig);

    let found = rig.player.due_lookup().expect("a lookup").run();
    rig.player.learn(found);
    let ahead = rig.player.due_ahead().expect("a fetch ahead");
    assert_eq!(ahead.source, soundcloud(1));
    rig.player
        .finish_ahead(ahead.ticket, Ok(Some(NOW_S + 21_600)));

    rig.player.next_track().unwrap();
    assert_eq!(reopens(&mut rig).service, Some(SourceKind::SoundCloud));
}

#[test]
fn a_search_pick_adopted_by_queueing_another_song_keeps_its_source() {
    let mut rig = rig(2, &[], &[]);
    rig.everywhere(1);
    alone_on_soundcloud(&mut rig, 1);

    rig.player
        .enqueue(Uuid::from_u128(2), Placement::Next)
        .unwrap();
    rig.player.previous_track().unwrap();

    assert_eq!(reopens(&mut rig).service, Some(SourceKind::SoundCloud));
}

#[test]
fn a_search_pick_that_seeds_a_radio_keeps_its_source() {
    let mut rig = rig(1, &[], &[]);
    rig.everywhere(1);
    alone_on_soundcloud(&mut rig, 1);
    let id = Uuid::from_u128(1);

    let ticket = rig.player.claim_radio();
    rig.player.start_radio(ticket, id, id).unwrap();
    rig.player.previous_track().unwrap();

    assert_eq!(reopens(&mut rig).service, Some(SourceKind::SoundCloud));
}

#[test]
fn a_switch_on_a_song_played_as_usual_is_kept_on_its_entry() {
    let mut rig = rig(1, &[], &[]);
    rig.everywhere(1);
    rig.play(1, 0);
    reopens(&mut rig);
    rig.switch(SourceKind::SoundCloud);
    reopens(&mut rig);

    rig.player.previous_track().unwrap();

    assert_eq!(reopens(&mut rig).service, Some(SourceKind::SoundCloud));
}

#[test]
fn every_switched_entry_keeps_its_own_source() {
    let mut rig = rig(2, &[], &[]);
    rig.everywhere(1);
    rig.everywhere(2);
    rig.play(2, 0);
    reopens(&mut rig);
    rig.switch(SourceKind::SoundCloud);
    reopens(&mut rig);
    rig.player.next_track().unwrap();
    reopens(&mut rig);
    rig.switch(SourceKind::SoundCloud);
    reopens(&mut rig);

    rig.player.previous_track().unwrap();

    let state = reopens(&mut rig);
    assert_eq!(title(&state), "Track 1");
    assert_eq!(state.service, Some(SourceKind::SoundCloud));
}

#[test]
fn every_picked_song_the_web_player_failed_is_left_to_its_match() {
    let mut rig = rig(2, &[1, 2], &[]);
    rig.play_spotify(2, 0);
    rig.event(EngineEvent::Failed);
    reopens(&mut rig);
    rig.player.next_track().unwrap();
    reopens(&mut rig);
    rig.switch(SourceKind::Spotify);
    rig.event(EngineEvent::Failed);
    reopens(&mut rig);
    rig.player.set_repeat(Repeat::All);

    rig.player.next_track().unwrap();

    let state = reopens(&mut rig);
    assert_eq!(title(&state), "Track 1");
    assert_eq!(state.service, Some(SourceKind::YouTube));
}

#[test]
fn a_spotify_preview_that_joins_a_queue_is_not_kept_as_a_choice() {
    let mut rig = rig(2, &[1, 2], &[]);
    rig.player.play_spotify(Uuid::from_u128(1)).unwrap();
    rig.opens(200);

    rig.player
        .enqueue(Uuid::from_u128(2), Placement::Next)
        .unwrap();
    rig.player.next_track().unwrap();
    assert_eq!(rig.resolve(), "v2");
    rig.opens(200);
    rig.player.previous_track().unwrap();

    assert_eq!(rig.resolve(), "v1");
}
