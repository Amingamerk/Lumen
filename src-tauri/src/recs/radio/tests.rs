//! A radio's rules, over an in-memory library and a clock the test moves.

use std::time::Duration;

use uuid::Uuid;

use super::*;
use crate::catalog::{SourceKind, SourceRef, Track};
use crate::library::testing::{memory, song as base};
use crate::library::{EndReason, Library};
use crate::sources::youtube::testing::FakeClock;

/// A song nothing else here is by or like.
fn song(n: u128) -> Track {
    Track {
        artists: vec![format!("Artist {n}")],
        ..base(n)
    }
}

fn by(n: u128, artist: &str) -> Track {
    Track {
        artists: vec![artist.to_owned()],
        ..song(n)
    }
}

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

fn numbers(songs: &[Uuid]) -> Vec<u128> {
    songs.iter().map(Uuid::as_u128).collect()
}

struct Shelf {
    library: Library,
    clock: FakeClock,
    plays: u64,
}

impl Shelf {
    /// A library holding the song 1, which radios here start from.
    fn new() -> Self {
        let (library, clock) = memory();
        library.keep(&song(1)).unwrap();
        Self {
            library,
            clock,
            plays: 0,
        }
    }

    fn play(&mut self, track: &Track, listened_ms: u64, reason: EndReason) {
        self.plays += 1;
        let now = self.library.now_ms();
        self.library.begin_play(self.plays, track, now).unwrap();
        self.library
            .end_play(self.plays, Duration::from_millis(listened_ms), reason)
            .unwrap();
        self.clock.advance(Duration::from_secs(1));
    }

    fn finish(&mut self, n: u128) {
        self.play(&song(n), 200_000, EndReason::Finished);
    }

    /// The radio of song 1 over what a service offered.
    fn radio(&self, offered: &[Track]) -> Radio {
        self.after(&[], &[], offered)
    }

    fn after(&self, history: &[u128], upcoming: &[u128], offered: &[Track]) -> Radio {
        let ids = |list: &[u128]| list.iter().copied().map(id).collect::<Vec<_>>();
        pick(&self.library, &ids(history), id(1), &ids(upcoming), offered).unwrap()
    }
}

#[test]
fn the_offered_songs_come_in_their_order_and_are_kept_in_the_library() {
    let shelf = Shelf::new();
    let offered = [song(12), song(10), song(11)];

    let radio = shelf.radio(&offered);

    assert_eq!(numbers(&radio.songs), [12, 10, 11]);
    assert!(!radio.own);
    for track in offered {
        assert_eq!(shelf.library.track(track.id).unwrap(), Some(track));
    }
}

#[test]
fn only_the_queued_songs_are_kept() {
    let shelf = Shelf::new();
    let copy = Track {
        id: id(11),
        ..song(10)
    };

    shelf.radio(&[song(10), copy]);

    assert_eq!(shelf.library.track(id(11)).unwrap(), None);
}

#[test]
fn no_song_comes_twice_nor_a_copy_of_the_seed() {
    let shelf = Shelf::new();
    let isrc = |n: u128| Track {
        isrc: Some("DKABC2400001".to_owned()),
        ..song(n)
    };
    // The same title, artist and length as another, under refs of their own.
    let twin = |n: u128, of: u128| Track {
        id: id(n),
        sources: vec![SourceRef {
            kind: SourceKind::YouTube,
            id: format!("twin{n}"),
        }],
        ..song(of)
    };
    let offered = [
        song(1),
        twin(2, 1),
        song(10),
        song(10),
        twin(11, 10),
        isrc(12),
        isrc(13),
        song(14),
    ];

    let radio = shelf.radio(&offered);

    assert_eq!(numbers(&radio.songs), [10, 12, 14]);
}

#[test]
fn a_song_the_library_knows_is_queued_under_its_id_there() {
    let shelf = Shelf::new();
    shelf.library.keep(&song(10)).unwrap();
    let seen_again = Track {
        id: id(99),
        ..song(10)
    };

    let radio = shelf.radio(&[seen_again, song(11)]);

    assert_eq!(numbers(&radio.songs), [10, 11]);
    assert_eq!(shelf.library.track(id(99)).unwrap(), None);
}

#[test]
fn at_most_two_songs_by_one_artist_come_in_a_row() {
    let shelf = Shelf::new();
    shelf.library.keep(&by(1, "Ada")).unwrap();
    let offered = [by(10, "Ada"), by(11, "Ada"), by(12, "Ada"), by(13, "Bo")];

    let radio = shelf.radio(&offered);

    // The seed and one more, then another artist before the next two.
    assert_eq!(numbers(&radio.songs), [10, 13, 11, 12]);
}

#[test]
fn a_song_that_would_be_a_third_in_a_row_with_nothing_between_is_left_out() {
    let shelf = Shelf::new();
    shelf.library.keep(&by(1, "Ada")).unwrap();
    shelf.library.keep(&by(2, "Ada")).unwrap();
    let offered = [by(10, "Ada"), by(11, "Bo"), by(12, "Ada"), by(13, "Ada")];

    // The song before the seed is by Ada too.
    let radio = shelf.after(&[2], &[], &offered);

    assert_eq!(numbers(&radio.songs), [11, 10, 12]);
}

#[test]
fn songs_played_lately_or_already_in_the_queue_are_left_out() {
    let mut shelf = Shelf::new();
    shelf.library.keep(&song(10)).unwrap();
    shelf.finish(10);
    shelf.library.keep(&song(11)).unwrap();
    shelf.library.keep(&song(12)).unwrap();
    let offered = [song(10), song(11), song(12), song(13)];

    let radio = shelf.after(&[11], &[12], &offered);

    assert_eq!(numbers(&radio.songs), [13]);
}

#[test]
fn songs_played_lately_come_back_when_there_is_nothing_else_longest_ago_first() {
    let mut shelf = Shelf::new();
    for n in [10, 11] {
        shelf.library.keep(&song(n)).unwrap();
    }
    shelf.finish(11);
    shelf.finish(10);

    let radio = shelf.radio(&[song(10), song(11)]);

    assert_eq!(numbers(&radio.songs), [11, 10]);
    assert!(!radio.own);
}

#[test]
fn skipped_songs_are_ranked_down() {
    let mut shelf = Shelf::new();
    for n in [10, 11] {
        shelf.library.keep(&song(n)).unwrap();
    }
    shelf.play(&song(10), 1_000, EndReason::Skipped);
    shelf.play(&song(10), 1_000, EndReason::Skipped);
    shelf.play(&song(11), 1_000, EndReason::Skipped);
    // Enough other songs since that neither was played lately.
    for n in 100..150 {
        shelf.library.keep(&song(n)).unwrap();
        shelf.finish(n);
    }

    let radio = shelf.radio(&[song(10), song(11), song(12), song(13)]);

    assert_eq!(numbers(&radio.songs), [12, 13, 11, 10]);
}

#[test]
fn without_offered_songs_the_radio_comes_from_the_users_own_history() {
    let mut shelf = Shelf::new();
    for n in 2..=40 {
        shelf.library.keep(&song(n)).unwrap();
    }
    shelf.library.like(&song(30)).unwrap();
    shelf.finish(2);

    let radio = shelf.radio(&[]);

    assert!(radio.own);
    let songs = numbers(&radio.songs);
    assert_eq!(songs.len(), OWN_LENGTH);
    assert_eq!(songs[0], 30);
    assert!(!songs.contains(&1) && !songs.contains(&2), "{songs:?}");
    let mut once = songs.clone();
    once.sort_unstable();
    once.dedup();
    assert_eq!(once.len(), songs.len());
}

#[test]
fn offered_songs_that_all_drop_out_leave_the_users_own_history() {
    let shelf = Shelf::new();
    shelf.library.keep(&song(2)).unwrap();

    let radio = shelf.radio(&[song(1)]);

    assert!(radio.own);
    assert_eq!(numbers(&radio.songs), [2]);
}

#[test]
fn a_library_with_nothing_else_gives_no_songs() {
    let shelf = Shelf::new();

    let radio = shelf.radio(&[]);

    assert!(radio.songs.is_empty());
}
