//! Whether the web player's window is to stay once nothing is loaded in it:
//! only while the song that plays next is one of its own.

use super::*;

impl Rig {
    /// The library reads of the songs to come are made.
    fn looks_up(&mut self) {
        while let Some(lookup) = self.player.due_lookup() {
            let found = lookup.run();
            self.player.learn(found);
        }
    }

    fn keeps(&self) -> bool {
        self.engine.fake().keep
    }

    /// Playing the first of `count` songs, with those to come looked up.
    fn playing(count: u128, spotify: &[u128]) -> Self {
        let mut rig = rig(count, &[], spotify);
        rig.play(count, 0);
        rig.looks_up();
        if rig.loads().is_empty() {
            rig.resolve();
        }
        rig.opens(200);
        rig.looks_up();
        rig
    }

    fn key(&self, upcoming: usize) -> u32 {
        self.player.queue_slice(0, 10).items[upcoming].key
    }
}

#[test]
fn it_is_kept_only_while_a_spotify_song_comes_next() {
    assert!(Rig::playing(2, &[1, 2]).keeps());
    assert!(Rig::playing(2, &[2]).keeps());
    assert!(!Rig::playing(2, &[1]).keeps());
    // Only the next one counts.
    assert!(!Rig::playing(3, &[1, 3]).keeps());
    assert!(!Rig::playing(1, &[1]).keeps());
}

#[test]
fn queue_edits_change_what_comes_next() {
    let mut rig = Rig::playing(3, &[3]);
    assert!(!rig.keeps());

    let second = rig.key(0);
    rig.player.remove_queue_entry(second).unwrap();
    assert!(rig.keeps());

    rig.player
        .enqueue(Uuid::from_u128(2), Placement::Next)
        .unwrap();
    rig.looks_up();
    assert!(!rig.keeps());

    let spotify = rig.key(1);
    let first = rig.key(0);
    rig.player.move_queue_entry(spotify, Some(first)).unwrap();
    assert!(rig.keeps());

    rig.player.clear_queue();
    assert!(!rig.keeps());
}

#[test]
fn repeat_changes_what_comes_next() {
    // The last song, and the first is Spotify's.
    let mut rig = rig(2, &[], &[1]);
    rig.play(2, 1);
    rig.resolve();
    rig.opens(200);
    rig.looks_up();
    assert!(!rig.keeps());

    rig.player.set_repeat(Repeat::All);
    rig.looks_up();
    assert!(rig.keeps());

    // The song that plays comes round to itself.
    rig.player.set_repeat(Repeat::One);
    assert!(!rig.keeps());
    rig.player.set_repeat(Repeat::Off);
    assert!(!rig.keeps());
}

#[test]
fn a_matched_spotify_song_that_comes_next_keeps_no_window() {
    let mut rig = rig(2, &[2], &[]);
    rig.play(2, 0);
    rig.looks_up();

    assert!(!rig.keeps());
}

#[test]
fn a_spotify_only_song_that_repeats_comes_next_itself() {
    for repeat in [Repeat::One, Repeat::All] {
        let mut rig = Rig::playing(1, &[1]);
        assert!(!rig.keeps(), "{repeat:?}");

        rig.player.set_repeat(repeat);

        assert!(rig.keeps(), "{repeat:?}");
    }
}

#[test]
fn a_matched_song_that_repeats_on_its_match_keeps_no_window() {
    for repeat in [Repeat::One, Repeat::All] {
        let mut rig = on_its_match(Repeat::Off);

        rig.player.set_repeat(repeat);

        assert!(!rig.keeps(), "{repeat:?}");
    }
}

#[test]
fn a_song_chosen_from_spotify_that_repeats_keeps_its_window() {
    for repeat in [Repeat::One, Repeat::All] {
        let mut rig = rig(1, &[1], &[]);
        rig.play_spotify(1, 0);
        rig.opens(200);
        assert!(!rig.keeps(), "{repeat:?}");

        rig.player.set_repeat(repeat);

        assert!(rig.keeps(), "{repeat:?}");
    }
}

#[test]
fn shuffle_changes_what_comes_next() {
    // With this seed the order changes; both states are checked against it.
    let mut rig = rig(6, &[], &[2]);
    rig.player.queue = Queue::seeded(7);
    rig.play(6, 0);
    rig.looks_up();
    assert!(rig.keeps());

    rig.player.set_shuffle(true);
    rig.looks_up();
    let next = rig.player.queue_slice(0, 1).items[0].track.id;
    assert_ne!(next, Uuid::from_u128(2), "the seed must move the song");
    assert!(!rig.keeps());

    rig.player.set_shuffle(false);
    rig.looks_up();
    assert!(rig.keeps());
}

#[test]
fn a_song_not_yet_read_from_the_library_may_come_next() {
    let mut rig = rig(2, &[1], &[]);

    rig.play(2, 0);

    assert!(rig.keeps());
    rig.looks_up();
    assert!(!rig.keeps());
}

#[test]
fn a_window_for_no_account_is_not_kept() {
    let mut rig = Rig::playing(2, &[1, 2]);

    rig.library.connected.store(false, Ordering::SeqCst);
    rig.player.set_repeat(Repeat::All);

    assert!(!rig.keeps());
}

#[test]
fn the_engine_hears_what_comes_next_before_the_song_is_let_go_of() {
    // On to a match, with a Spotify song after it, and with none.
    for (spotify, kept) in [(&[1, 3][..], true), (&[1][..], false)] {
        let mut rig = Rig::playing(3, spotify);

        rig.player.next_track().unwrap();

        let stops = rig.engine.fake().kept_at_stops.clone();
        assert_eq!(stops.last(), Some(&kept), "{spotify:?}");
    }
}

#[test]
fn a_song_played_by_itself_keeps_no_window() {
    let mut rig = Rig::playing(2, &[1, 2]);

    rig.player.play_media(
        Media::File("a.mp3".into()),
        crate::catalog::TrackRow::untagged("A file".to_owned()),
    );

    assert!(!rig.keeps());
}

#[test]
fn the_repeat_check_of_the_current_song_reads_no_library() {
    // Repeat brings the current song round to itself on every commit, so what
    // keeps the window must be held on the song's own entry, read or not. A
    // matched song is on its match, and keeps no window.
    let mut matched = rig(1, &[1], &[]);
    matched.play(1, 0);
    matched.resolve();
    matched.opens(200);
    matched.player.set_repeat(Repeat::All);

    let reads = matched.library.reads();
    for _ in 0..3 {
        assert!(!matched.player.web_comes_next());
    }
    assert_eq!(matched.library.reads(), reads);

    // A Spotify-only song that cannot start yet is its own answer: it keeps
    // the window, with no library read all the same.
    let mut paused = rig(1, &[], &[1]);
    paused.ready(false);
    paused.play(1, 0);
    paused.player.set_repeat(Repeat::All);

    let reads = paused.library.reads();
    for _ in 0..3 {
        assert!(paused.player.web_comes_next());
    }
    assert_eq!(paused.library.reads(), reads);

    // A song already in the web player is kept as it was.
    let mut on_it = rig(1, &[], &[1]);
    on_it.play(1, 0);
    on_it.opens(200);
    on_it.player.set_repeat(Repeat::All);

    assert!(on_it.player.web_comes_next());
}

#[test]
fn a_match_found_for_a_paused_spotify_only_song_releases_the_window_without_library_reads() {
    let mut rig = rig(1, &[], &[1]);
    rig.library.waiting.lock().unwrap().push(Uuid::from_u128(1));
    rig.ready(false);
    rig.play(1, 0);
    let request = rig.player.due_match().expect("a match is asked for");
    rig.library.spotify(1, true);
    rig.player.set_repeat(Repeat::One);

    rig.player
        .finish_match(request.ticket)
        .expect("the match is installed");

    let reads = rig.library.reads();
    assert!(!rig.player.web_comes_next());
    assert_eq!(rig.library.reads(), reads);
}

#[test]
fn a_song_played_by_itself_is_loaded_into_the_window_that_was_kept() {
    let mut rig = Rig::playing(2, &[1, 2]);
    assert!(rig.keeps());

    rig.player.play_spotify(Uuid::from_u128(2)).unwrap();

    // The window is not let go of between the songs, only once the song is in.
    assert_eq!(rig.last_load(), (web(2), 0));
    assert_eq!(rig.engine.fake().kept_at_loads.last(), Some(&true));
    assert!(!rig.keeps());
}
