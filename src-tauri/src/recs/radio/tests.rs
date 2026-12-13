//! A radio's rules, over an in-memory library and a clock the test moves.

use std::time::Duration;

use uuid::Uuid;

use super::*;
use crate::catalog::{SourceKind, SourceRef, Track, Unplayable};
use crate::library::testing::{mark_soundcloud, memory, song as base};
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
        let offered = Offered {
            youtube: offered.to_vec(),
            soundcloud: Vec::new(),
        };
        self.mix(history, upcoming, &offered)
    }

    /// The radio of song 1 over what both services offered.
    fn both(&self, youtube: &[Track], soundcloud: &[Track]) -> Radio {
        let offered = Offered {
            youtube: youtube.to_vec(),
            soundcloud: soundcloud.to_vec(),
        };
        self.mix(&[], &[], &offered)
    }

    fn mix(&self, history: &[u128], upcoming: &[u128], offered: &Offered) -> Radio {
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

/// The song `n` as SoundCloud offers it.
fn cloud(n: u128) -> Track {
    Track {
        sources: vec![SourceRef {
            kind: SourceKind::SoundCloud,
            id: n.to_string(),
        }],
        ..song(n)
    }
}

/// The song `of` as SoundCloud offers it: the same title, artist and length,
/// under an id and a ref of its own.
fn cloud_copy(n: u128, of: u128) -> Track {
    Track {
        id: id(n),
        sources: cloud(n).sources,
        ..song(of)
    }
}

fn kinds(shelf: &Shelf, song: Uuid) -> Vec<SourceKind> {
    let track = shelf.library.track(song).unwrap().unwrap();
    track.sources.iter().map(|source| source.kind).collect()
}

#[test]
fn the_services_songs_are_interleaved_youtube_music_twice_as_often() {
    let shelf = Shelf::new();
    let youtube = [song(10), song(11), song(12), song(13)];

    let radio = shelf.both(&youtube, &[cloud(20), cloud(21), cloud(22)]);

    assert_eq!(numbers(&radio.songs), [10, 11, 20, 12, 13, 21, 22]);
    assert!(!radio.own);
    assert_eq!(shelf.library.track(id(20)).unwrap(), Some(cloud(20)));
}

#[test]
fn soundcloud_alone_makes_a_radio_in_its_own_order() {
    let shelf = Shelf::new();

    let radio = shelf.both(&[], &[cloud(21), cloud(20)]);

    assert_eq!(numbers(&radio.songs), [21, 20]);
    assert!(!radio.own);
}

#[test]
fn a_song_both_services_offer_is_queued_once_with_both_refs_and_moves_up() {
    let shelf = Shelf::new();
    let youtube = [song(10), song(11), song(12)];

    let radio = shelf.both(&youtube, &[cloud_copy(30, 12), cloud(20)]);

    assert_eq!(numbers(&radio.songs), [10, 12, 11, 20]);
    assert_eq!(
        kinds(&shelf, id(12)),
        [SourceKind::YouTube, SourceKind::SoundCloud]
    );
    assert_eq!(shelf.library.track(id(30)).unwrap(), None);
}

#[test]
fn a_shared_isrc_makes_two_offers_one_song() {
    let shelf = Shelf::new();
    let isrc = Some("ZZFAK2400001".to_owned());
    let ours = Track {
        isrc: isrc.clone(),
        ..song(10)
    };
    let theirs = Track { isrc, ..cloud(20) };

    let radio = shelf.both(&[ours], &[theirs]);

    assert_eq!(numbers(&radio.songs), [10]);
    assert_eq!(
        kinds(&shelf, id(10)),
        [SourceKind::YouTube, SourceKind::SoundCloud]
    );
}

#[test]
fn a_song_the_library_has_from_one_service_gains_the_others_ref() {
    for known_is_youtube in [true, false] {
        let shelf = Shelf::new();
        let (ours, theirs) = (song(10), cloud_copy(30, 10));
        let known = if known_is_youtube { &ours } else { &theirs };
        shelf.library.keep(known).unwrap();
        let (youtube, soundcloud): (&[Track], &[Track]) = if known_is_youtube {
            (&[], std::slice::from_ref(&theirs))
        } else {
            (std::slice::from_ref(&ours), &[])
        };

        let radio = shelf.both(youtube, soundcloud);

        assert_eq!(radio.songs, [known.id]);
        let mut found = kinds(&shelf, known.id);
        found.sort_by_key(|kind| kind.badge());
        assert_eq!(found, [SourceKind::SoundCloud, SourceKind::YouTube]);
    }
}

#[test]
fn a_spotify_song_gains_no_ref_from_a_radio() {
    let shelf = Shelf::new();
    let spotify = Track {
        sources: vec![
            SourceRef {
                kind: SourceKind::Spotify,
                id: "sp".to_owned(),
            },
            SourceRef::youtube("matchedVid1"),
        ],
        ..song(10)
    };
    shelf.library.keep(&spotify).unwrap();

    let radio = shelf.both(&[], &[cloud_copy(30, 10)]);

    assert_eq!(radio.songs.len(), 1);
    assert_eq!(
        kinds(&shelf, id(10)),
        [SourceKind::Spotify, SourceKind::YouTube]
    );
}

#[test]
fn the_users_own_songs_by_the_seeds_artist_are_mixed_in() {
    let mut shelf = Shelf::new();
    let theirs = |n: u128| by(n, "Artist 1");
    shelf.library.like(&theirs(2)).unwrap();
    // Known, but never liked or heard: no sign of the user's taste.
    shelf.library.keep(&theirs(3)).unwrap();
    shelf.play(&theirs(4), 200_000, EndReason::Finished);
    // A favourite that has nothing to do with the seed.
    shelf.library.like(&song(5)).unwrap();
    for n in 100..150 {
        shelf.library.keep(&song(n)).unwrap();
        shelf.play(&song(n), 1_000, EndReason::Skipped);
    }

    let radio = shelf.both(&[song(10), song(11), song(12)], &[cloud(20)]);

    let songs = numbers(&radio.songs);
    assert_eq!(songs[0], 10);
    assert!(songs.contains(&2) && songs.contains(&4), "{songs:?}");
    assert!(!songs.contains(&3) && !songs.contains(&5), "{songs:?}");
    assert!(!radio.own);
}

#[test]
fn a_favourite_offered_for_an_earlier_seed_is_mixed_into_a_refill() {
    let shelf = Shelf::new();
    for n in [7, 8] {
        shelf.library.like(&song(n)).unwrap();
    }
    let seed = Seed {
        track: id(1),
        earlier: Offered {
            youtube: vec![song(7)],
            soundcloud: Vec::new(),
        },
    };
    let offered = Offered {
        youtube: vec![song(10)],
        soundcloud: Vec::new(),
    };

    let songs = refill_with_tail(&shelf.library, &[], &[], id(1), &[], &seed, &offered).unwrap();

    assert_eq!(numbers(&songs.songs), [10, 7]);
}

#[test]
fn a_song_the_history_and_a_service_both_name_moves_up() {
    let shelf = Shelf::new();
    shelf.library.like(&song(12)).unwrap();

    let radio = shelf.radio(&[song(10), song(11), song(12)]);

    // Last as YouTube Music has it, but ahead of its second: both name it.
    assert_eq!(numbers(&radio.songs), [10, 12, 11]);
}

#[test]
fn the_artist_limit_holds_across_the_sources() {
    let shelf = Shelf::new();
    shelf.library.keep(&by(1, "Ada")).unwrap();
    shelf.library.like(&by(2, "Ada")).unwrap();
    let ada = Track {
        sources: cloud(20).sources,
        ..by(20, "Ada")
    };

    let radio = shelf.both(&[by(10, "Ada"), by(11, "Bo")], &[ada]);

    let run: Vec<&str> = radio
        .songs
        .iter()
        .map(|&song| {
            let track = shelf.library.track(song).unwrap().unwrap();
            if track.artists == ["Ada"] {
                "Ada"
            } else {
                "other"
            }
        })
        .collect();
    // The seed is by Ada too: only one more may follow it.
    assert_eq!(run[..2], ["Ada", "other"]);
    assert!(
        !run.windows(3).any(|three| three == ["Ada", "Ada", "Ada"]),
        "{run:?}"
    );
}

#[test]
fn recent_songs_stay_out_of_every_source() {
    let mut shelf = Shelf::new();
    shelf.library.keep(&song(10)).unwrap();
    shelf.finish(10);
    shelf.library.keep(&cloud(20)).unwrap();
    shelf.play(&cloud(20), 200_000, EndReason::Finished);

    let radio = shelf.both(&[song(10), song(11)], &[cloud(20), cloud(21)]);

    assert_eq!(numbers(&radio.songs), [11, 21]);
}

#[test]
fn an_offer_sharing_a_barred_soundcloud_ref_is_barred_under_its_own_id() {
    let shelf = Shelf::new();
    let barred = mark_soundcloud(&shelf.library, 10);
    let duplicate = Track {
        id: id(99),
        ..barred
    };
    let mut listening = shelf.library.listening().unwrap();
    let offered = Offered {
        soundcloud: vec![duplicate],
        ..Offered::default()
    };

    let held = add_offers(&mut listening, &offered);

    assert!(listening.songs[held].barred);
}

#[test]
fn a_playable_soundcloud_upload_is_kept_over_a_barred_copy() {
    let shelf = Shelf::new();
    let barred = mark_soundcloud(&shelf.library, 10);
    let playable = Track {
        id: id(30),
        sources: cloud(30).sources,
        ..barred.clone()
    };

    let radio = shelf.both(&[], std::slice::from_ref(&playable));

    assert_eq!(radio.songs, [playable.id]);
    assert_eq!(shelf.library.track(playable.id).unwrap(), Some(playable));
    assert_eq!(
        shelf.library.unplayable(&barred).unwrap(),
        Some(Unplayable::Preview)
    );
}

#[test]
fn a_barred_soundcloud_copy_that_gains_a_youtube_ref_stays_one_song() {
    let shelf = Shelf::new();
    let barred = mark_soundcloud(&shelf.library, 10);
    let youtube = Track {
        id: id(40),
        sources: song(40).sources,
        ..barred.clone()
    };

    let radio = shelf.both(&[youtube], &[]);

    assert_eq!(radio.songs, [barred.id]);
    let mut found = kinds(&shelf, barred.id);
    found.sort_by_key(|kind| kind.badge());
    assert_eq!(found, [SourceKind::SoundCloud, SourceKind::YouTube]);
    assert_eq!(shelf.library.track(id(40)).unwrap(), None);
}

impl Shelf {
    /// A refill of song 1 over what YouTube Music offered.
    fn refill(&self, history: &[u128], upcoming: &[u128], offered: &[Track]) -> Vec<u128> {
        let ids = |list: &[u128]| list.iter().copied().map(id).collect::<Vec<_>>();
        let offered = Offered {
            youtube: offered.to_vec(),
            soundcloud: Vec::new(),
        };
        let (history, upcoming) = (ids(history), ids(upcoming));
        let songs = refill(&self.library, &history, id(1), &upcoming, &offered).unwrap();
        numbers(&songs)
    }
}

#[test]
fn a_refill_mixes_and_keeps_the_offered_songs_like_a_radio() {
    let mut shelf = Shelf::new();
    shelf.play(&by(2, "Artist 1"), 200_000, EndReason::Finished);
    for n in 100..150 {
        shelf.library.keep(&song(n)).unwrap();
        shelf.finish(n);
    }

    let songs = shelf.refill(&[], &[], &[song(10), song(11)]);

    // The user's own song by that artist is mixed in behind the offered ones it
    // ties with; no other song of theirs is.
    assert_eq!(songs, [10, 11, 2]);
    assert_eq!(shelf.library.track(id(11)).unwrap(), Some(song(11)));
}

#[test]
fn a_refill_leaves_out_what_is_queued_or_was_played_lately() {
    let mut shelf = Shelf::new();
    shelf.library.keep(&song(10)).unwrap();
    shelf.finish(10);
    shelf.library.keep(&song(11)).unwrap();
    shelf.library.keep(&song(12)).unwrap();
    let offered = [song(10), song(11), song(12), song(13)];

    assert_eq!(shelf.refill(&[11], &[12], &offered), [13]);
}

#[test]
fn a_refill_keeps_the_artist_limit_across_its_start() {
    let shelf = Shelf::new();
    shelf.library.keep(&by(2, "Ada")).unwrap();
    shelf.library.keep(&by(3, "Ada")).unwrap();

    let songs = shelf.refill(&[], &[2, 3], &[by(10, "Ada"), song(11)]);

    assert_eq!(songs, [11, 10]);
}

#[test]
fn a_refill_with_nothing_new_offered_is_empty() {
    let mut shelf = Shelf::new();
    for n in [2, 10, 11] {
        shelf.library.keep(&song(n)).unwrap();
    }
    shelf.finish(10);
    shelf.finish(11);
    shelf.library.like(&song(2)).unwrap();

    // Nothing offered, only what has played lately, only what is queued: the
    // user's own songs are left to autoplay, and nothing comes back early.
    assert!(shelf.refill(&[], &[], &[]).is_empty());
    assert!(shelf.refill(&[], &[], &[song(10), song(11)]).is_empty());
    assert!(shelf.refill(&[], &[12], &[song(12)]).is_empty());
}

#[test]
fn a_mix_tells_every_copy_of_what_was_offered() {
    let shelf = Shelf::new();
    // The library has song 10 under another id too.
    let copy = Track {
        id: id(20),
        sources: vec![SourceRef {
            kind: SourceKind::SoundCloud,
            id: "twin20".to_owned(),
        }],
        ..song(10)
    };
    shelf.library.keep(&copy).unwrap();
    shelf.library.keep(&song(30)).unwrap();

    let radio = shelf.radio(&[song(10), song(11)]);

    assert_eq!(numbers(&sorted(radio.related)), [10, 11, 20]);
}

fn sorted(mut ids: Vec<Uuid>) -> Vec<Uuid> {
    ids.sort_unstable();
    ids
}
