//! Home's rows, over an in-memory library and a clock the test moves.

use std::time::Duration;

use uuid::Uuid;

use super::*;
use crate::catalog::{SourceKind, SourceRef, Track};
use crate::library::testing::{mark_soundcloud, memory, song as base};
use crate::library::{EndReason, Library, Match, MatchScores};
use crate::recs::SharedCopy;
use crate::sources::youtube::testing::FakeClock;

const DAY: Duration = Duration::from_secs(24 * 3_600);
const LOGIN: &str = "login-a";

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

fn spotify(n: u128) -> Track {
    Track {
        sources: vec![SourceRef {
            kind: SourceKind::Spotify,
            id: format!("spotify{n}"),
        }],
        ..song(n)
    }
}

/// The one `login` on both services that keep radios.
fn signed_in(login: &str) -> Logins<'_> {
    Logins {
        youtube: Some(login),
        soundcloud: Some(login),
    }
}

fn soundcloud(n: u128) -> Track {
    Track {
        sources: vec![SourceRef {
            kind: SourceKind::SoundCloud,
            id: n.to_string(),
        }],
        ..song(n)
    }
}

fn numbers(songs: &[Uuid]) -> Vec<u128> {
    songs.iter().map(Uuid::as_u128).collect()
}

fn sorted(songs: &[Uuid]) -> Vec<u128> {
    let mut songs = numbers(songs);
    songs.sort_unstable();
    songs
}

/// The rows over the library as it stands.
fn rows(library: &Library, logins: &Logins) -> Result<HomeRecs, LibraryError> {
    let copy = SharedCopy::default().current(library)?;
    super::rows(library, &copy, logins)
}

struct Shelf {
    library: Library,
    clock: FakeClock,
    plays: u64,
}

impl Shelf {
    fn new() -> Self {
        let (library, clock) = memory();
        Self {
            library,
            clock,
            plays: 0,
        }
    }

    fn add(&self, track: &Track) {
        self.library.keep(track).unwrap();
    }

    fn like(&self, track: &Track) {
        self.library.like(track).unwrap();
    }

    fn play(&mut self, track: &Track, listened_ms: u64, reason: EndReason) {
        self.plays += 1;
        let now = self.library.now_ms();
        self.library.begin_play(self.plays, track, now).unwrap();
        self.library
            .end_play(self.plays, Duration::from_millis(listened_ms), reason)
            .unwrap();
        self.clock.advance(Duration::from_secs(60));
    }

    fn finish(&mut self, track: &Track) {
        self.play(track, 200_000, EndReason::Finished);
    }

    fn skip(&mut self, track: &Track) {
        self.play(track, 4_000, EndReason::Skipped);
    }

    fn answer(&self, seed: &Track, songs: &[Track]) {
        let seed = &seed.sources[0];
        self.library
            .keep_radio(seed.kind, LOGIN, &seed.id, songs)
            .unwrap();
    }

    fn rows(&self) -> HomeRecs {
        rows(&self.library, &signed_in(LOGIN)).unwrap()
    }

    fn because(&self) -> (String, Vec<u128>) {
        let because = self.rows().because.expect("a Because row");
        (because.seed, numbers(&because.songs))
    }
}

#[test]
fn an_empty_library_has_no_rows() {
    let shelf = Shelf::new();

    assert_eq!(shelf.rows(), HomeRecs::default());
}

// Because you played X.

#[test]
fn because_holds_the_stored_radio_of_a_played_song_in_its_order() {
    let mut shelf = Shelf::new();
    shelf.finish(&song(1));
    shelf.answer(&song(1), &[song(4), song(2), song(3)]);

    assert_eq!(shelf.because(), ("Song 1".to_owned(), vec![4, 2, 3]));
}

#[test]
fn the_songs_shown_from_a_radio_are_kept_in_the_library_and_no_others() {
    let mut shelf = Shelf::new();
    shelf.finish(&song(1));
    let offered: Vec<Track> = (2..=12).map(song).collect();
    shelf.answer(&song(1), &offered);

    let (_, shown) = shelf.because();

    assert_eq!(shown, (2..=9).collect::<Vec<u128>>());
    assert!(shelf.library.track(song(9).id).unwrap().is_some());
    assert_eq!(shelf.library.track(song(10).id).unwrap(), None);
}

#[test]
fn because_needs_a_stored_answer_of_this_login_that_has_not_expired() {
    let mut shelf = Shelf::new();
    shelf.finish(&song(1));
    shelf.add(&song(5));
    assert_eq!(shelf.rows().because, None);
    // A song that was never played gives no row, whatever is stored for it.
    shelf.answer(&song(5), &[song(2)]);
    assert_eq!(shelf.rows().because, None);

    shelf.answer(&song(1), &[song(2)]);

    let signed_out = rows(&shelf.library, &Logins::default()).unwrap();
    assert_eq!(signed_out.because, None);
    let other = rows(&shelf.library, &signed_in("login-b")).unwrap();
    assert_eq!(other.because, None);
    assert!(shelf.rows().because.is_some());
    shelf.clock.advance(DAY);
    assert_eq!(shelf.rows().because, None);
}

#[test]
fn the_latest_played_song_with_an_answer_names_the_row() {
    let mut shelf = Shelf::new();
    for n in 1..=3 {
        shelf.finish(&song(n));
    }
    shelf.answer(&song(1), &[song(10)]);
    shelf.answer(&song(2), &[song(11)]);

    assert_eq!(shelf.because(), ("Song 2".to_owned(), vec![11]));
}

#[test]
fn a_song_skipped_or_failed_is_not_one_that_was_played() {
    let mut shelf = Shelf::new();
    shelf.skip(&song(1));
    shelf.play(&song(2), 0, EndReason::Failed);
    shelf.answer(&song(1), &[song(10)]);
    shelf.answer(&song(2), &[song(11)]);

    assert_eq!(shelf.rows().because, None);
}

#[test]
fn only_a_recently_played_song_names_the_row() {
    let mut shelf = Shelf::new();
    shelf.finish(&song(1));
    for n in 100..150 {
        shelf.finish(&song(n));
    }
    shelf.answer(&song(1), &[song(2)]);

    assert_eq!(shelf.rows().because, None);
}

#[test]
fn an_answer_that_leaves_no_song_gives_way_to_an_older_one() {
    let mut shelf = Shelf::new();
    shelf.finish(&song(1));
    shelf.finish(&song(2));
    shelf.answer(&song(1), &[song(10)]);
    // Nothing but the seed itself.
    shelf.answer(&song(2), &[song(2)]);

    assert_eq!(shelf.because(), ("Song 1".to_owned(), vec![10]));
}

#[test]
fn a_matched_spotify_song_finds_the_answer_of_its_match() {
    let mut shelf = Shelf::new();
    shelf.finish(&spotify(1));
    let to = SourceRef::youtube("matched0001");
    shelf
        .library
        .keep_match(&Match {
            from: spotify(1).sources[0].clone(),
            to: to.clone(),
            scores: MatchScores {
                artist: 100.0,
                title: 100.0,
                duration: 100.0,
                overall: 100.0,
            },
        })
        .unwrap();
    shelf
        .library
        .keep_radio(to.kind, LOGIN, &to.id, &[song(2)])
        .unwrap();

    assert_eq!(shelf.because(), ("Song 1".to_owned(), vec![2]));
}

#[test]
fn because_holds_a_soundcloud_radio_for_that_login_only() {
    let mut shelf = Shelf::new();
    shelf.finish(&soundcloud(1));
    shelf.answer(&soundcloud(1), &[soundcloud(2), soundcloud(3)]);

    assert_eq!(shelf.because().1, [2, 3]);
    let youtube_only = Logins {
        youtube: Some(LOGIN),
        soundcloud: None,
    };
    assert_eq!(rows(&shelf.library, &youtube_only).unwrap().because, None);
}

#[test]
fn because_mixes_the_radios_both_services_keep_for_a_song() {
    let mut shelf = Shelf::new();
    let both = Track {
        sources: vec![song(1).sources[0].clone(), soundcloud(1).sources[0].clone()],
        ..song(1)
    };
    shelf.finish(&both);
    let four = Track {
        id: Uuid::from_u128(104),
        ..soundcloud(4)
    };
    shelf.answer(&song(1), &[song(2), song(3), song(4)]);
    shelf.answer(&soundcloud(1), &[four, soundcloud(5)]);

    // YouTube Music's list weighs double; 4 has a share of both.
    assert_eq!(shelf.because().1, [2, 4, 3, 5]);
    let kept = shelf.library.track(song(4).id).unwrap().unwrap();
    assert_eq!(kept.sources.len(), 2);
}

#[test]
fn because_keeps_the_recommenders_rules() {
    let mut shelf = Shelf::new();
    // Skipped songs go further back, lately played ones are left out.
    shelf.skip(&song(2));
    for n in 100..150 {
        shelf.finish(&song(n));
    }
    shelf.finish(&song(3));
    shelf.finish(&song(1));
    let twin = Track {
        id: Uuid::from_u128(40),
        ..song(4)
    };
    shelf.answer(
        &song(1),
        &[
            by(5, "Ada"),
            by(6, "Ada"),
            by(7, "Ada"),
            song(2),
            song(3),
            song(4),
            twin,
            song(1),
        ],
    );

    // 3 played lately, 40 is 4 again, 7 is a third by one artist in a row.
    assert_eq!(shelf.because().1, [5, 6, 4, 7, 2]);
}

#[test]
fn a_song_the_library_knows_is_shown_under_the_librarys_id() {
    let mut shelf = Shelf::new();
    shelf.finish(&song(1));
    shelf.add(&song(2));
    let seen_again = Track {
        id: Uuid::from_u128(999),
        ..song(2)
    };
    shelf.answer(&song(1), &[seen_again]);

    assert_eq!(shelf.because().1, [2]);
}

// More from artists you like.

#[test]
fn more_holds_songs_by_artists_who_are_liked_or_often_finished() {
    let mut shelf = Shelf::new();
    // Ada has a liked song, Bo three finished plays, Cy only two.
    shelf.like(&by(1, "Ada"));
    shelf.add(&by(2, "Ada"));
    for _ in 0..3 {
        shelf.finish(&by(3, "Bo"));
    }
    shelf.add(&by(4, "Bo"));
    for _ in 0..2 {
        shelf.finish(&by(5, "Cy"));
    }
    shelf.add(&by(6, "Cy"));
    shelf.add(&by(7, "Dee"));
    // Pushes the played ones out of the songs played last.
    for n in 100..150 {
        shelf.finish(&song(n));
    }

    let rows = shelf.rows();

    // The liked song is Rediscover's, and the played ones rank above.
    assert_eq!(numbers(&rows.rediscover), [1]);
    assert_eq!(sorted(&rows.more), [2, 3, 4]);
    assert_eq!(rows.more[0], by(3, "Bo").id);
}

#[test]
fn more_leaves_out_songs_played_lately_unless_nothing_else_is_left() {
    let mut shelf = Shelf::new();
    for _ in 0..3 {
        shelf.finish(&by(1, "Ada"));
    }
    shelf.finish(&by(2, "Ada"));
    assert_eq!(numbers(&shelf.rows().more), [1, 2], "longest ago first");

    shelf.add(&by(3, "Ada"));

    assert_eq!(numbers(&shelf.rows().more), [3]);
}

#[test]
fn more_ranks_skipped_songs_down() {
    let mut shelf = Shelf::new();
    for n in 1..=3 {
        shelf.add(&by(n, ["Ada", "Bo", "Cy"][n as usize - 1]));
    }
    for _ in 0..3 {
        shelf.finish(&by(10, "Ada"));
        shelf.finish(&by(11, "Bo"));
        shelf.finish(&by(12, "Cy"));
    }
    shelf.skip(&by(1, "Ada"));
    shelf.skip(&by(1, "Ada"));
    shelf.skip(&by(2, "Bo"));
    // Pushes the skipped ones out of the songs played last.
    for n in 100..150 {
        shelf.finish(&song(n));
    }

    let more = numbers(&shelf.rows().more);

    let place = |n| more.iter().position(|&s| s == n).unwrap();
    assert!(place(3) < place(2) && place(2) < place(1), "{more:?}");
}

#[test]
fn more_holds_each_song_once_and_only_what_can_be_played() {
    let shelf = Shelf::new();
    shelf.like(&by(1, "Ada"));
    let copied = by(2, "Ada");
    shelf.add(&copied);
    shelf.add(&Track {
        id: Uuid::from_u128(3),
        sources: vec![SourceRef {
            kind: SourceKind::SoundCloud,
            id: "33".to_owned(),
        }],
        ..copied.clone()
    });
    shelf.add(&Track {
        artists: vec!["Ada".to_owned()],
        ..spotify(4)
    });
    let barred = mark_soundcloud(&shelf.library, 5);
    shelf.like(&barred);
    shelf.add(&Track {
        artists: vec!["Ada".to_owned()],
        sources: vec![SourceRef {
            kind: SourceKind::YouTube,
            id: "fixture-6".to_owned(),
        }],
        ..song(6)
    });

    let rows = shelf.rows();

    let sample = shelf.library.track(song(6).id).unwrap().unwrap();
    assert!(sample.playable_source().unwrap().is_sample());
    assert_eq!(numbers(&rows.rediscover), [1]);
    assert_eq!(numbers(&rows.more), [2]);
}

#[test]
fn more_lets_one_artist_come_twice_in_a_row_at_most() {
    let shelf = Shelf::new();
    shelf.like(&by(1, "Ada"));
    for n in 2..=6 {
        shelf.add(&by(n, "Ada"));
    }

    assert_eq!(shelf.rows().more.len(), 2);
}

// Rediscover.

#[test]
fn rediscover_holds_liked_and_often_played_songs_that_rested_a_month() {
    let mut shelf = Shelf::new();
    for _ in 0..3 {
        shelf.finish(&song(1));
    }
    for _ in 0..2 {
        shelf.finish(&song(2));
    }
    // Skips are no plays that count towards "often".
    for _ in 0..5 {
        shelf.skip(&song(3));
    }
    shelf.like(&song(4));
    shelf.finish(&song(4));
    shelf.like(&song(5));
    shelf.add(&song(6));
    shelf.clock.advance(29 * DAY);
    assert_eq!(numbers(&shelf.rows().rediscover), [5], "never played");

    shelf.clock.advance(DAY);

    assert_eq!(sorted(&shelf.rows().rediscover), [1, 4, 5]);
}

#[test]
fn a_play_of_any_kind_ends_the_rest() {
    let mut shelf = Shelf::new();
    shelf.like(&song(1));
    shelf.clock.advance(31 * DAY);
    shelf.skip(&song(1));

    assert!(shelf.rows().rediscover.is_empty());
}

#[test]
fn rediscover_ranks_by_the_listening_with_skipped_songs_down() {
    let mut shelf = Shelf::new();
    for n in 1..=3 {
        shelf.like(&song(n));
    }
    for _ in 0..4 {
        shelf.finish(&song(2));
    }
    shelf.skip(&song(3));
    shelf.skip(&song(3));
    shelf.clock.advance(31 * DAY);

    assert_eq!(numbers(&shelf.rows().rediscover), [2, 1, 3]);
}

#[test]
fn rediscover_holds_each_song_once_a_row_at_most_with_artists_spread() {
    let shelf = Shelf::new();
    for n in 1..=12 {
        shelf.like(&song(n));
    }
    shelf.like(&Track {
        id: Uuid::from_u128(100),
        ..song(1)
    });

    let rediscover = shelf.rows().rediscover;

    assert_eq!(rediscover.len(), 8);
    let mut once = sorted(&rediscover);
    once.dedup();
    assert_eq!(once.len(), 8);
    assert!(!once.contains(&100) || !once.contains(&1));

    let shelf = Shelf::new();
    for n in 1..=5 {
        shelf.like(&by(n, "Ada"));
    }
    assert_eq!(shelf.rows().rediscover.len(), 2);
}

// All together.

#[test]
fn more_holds_a_row_of_songs_at_most() {
    let shelf = Shelf::new();
    for n in 1..=12 {
        shelf.like(&by(n, &format!("Band {n}")));
        shelf.add(&by(n + 100, &format!("Band {n}")));
    }

    assert_eq!(shelf.rows().more.len(), 8);
}

#[test]
fn no_song_is_in_two_rows() {
    let mut shelf = Shelf::new();
    shelf.like(&by(1, "Ada"));
    shelf.like(&by(2, "Bo"));
    shelf.add(&by(3, "Ada"));
    shelf.add(&by(4, "Bo"));
    shelf.finish(&song(9));
    // The radio offers a song of Rediscover's and one of More's.
    shelf.answer(&song(9), &[by(1, "Ada"), by(3, "Ada")]);

    let rows = shelf.rows();

    assert_eq!(numbers(&rows.because.unwrap().songs), [1, 3]);
    assert_eq!(numbers(&rows.rediscover), [2]);
    assert_eq!(numbers(&rows.more), [4]);
}
