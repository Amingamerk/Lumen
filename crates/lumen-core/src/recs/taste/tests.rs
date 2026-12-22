//! The rules, over an in-memory library and a clock the test moves.

use std::time::Duration;

use uuid::Uuid;

use super::*;
use crate::catalog::{
    Catalog, LONG_PLAYLIST_ID, Playability, SourceKind, SourceRef, Track, Unplayable,
};
use crate::library::testing::{START_MS, library_at, memory, song as base};
use crate::library::{EndReason, Library, Match, MatchScores, SoundcloudSong};
use crate::sources::youtube::testing::FakeClock;

/// A song nothing else here is by or like.
fn song(n: u128) -> Track {
    Track {
        artists: vec![format!("Artist {n}")],
        ..base(n)
    }
}

fn by(n: u128, artists: &[&str]) -> Track {
    Track {
        artists: artists.iter().map(|&a| a.to_owned()).collect(),
        ..song(n)
    }
}

/// Song `n` as another service knows it: the same title, artist and length,
/// under an id of its own.
fn twin(n: u128, of: u128, kind: SourceKind) -> Track {
    Track {
        id: Uuid::from_u128(n),
        sources: vec![SourceRef {
            kind,
            id: format!("twin{n}"),
        }],
        ..song(of)
    }
}

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

/// No song is held back for having played, so only the ranking shows.
const RANKING: Weights = Weights {
    no_repeat: 0,
    ..WEIGHTS
};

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

    /// A shelf holding the songs 1 to `count`.
    fn of(count: u128) -> Self {
        let shelf = Self::new();
        for n in 1..=count {
            shelf.add(&song(n));
        }
        shelf
    }

    fn add(&self, track: &Track) {
        self.library.keep(track).unwrap();
    }

    /// Plays song `n` now; the clock moves on by a second.
    fn play(&mut self, n: u128, listened_ms: u64, reason: EndReason) {
        let track = self.library.track(id(n)).unwrap().expect("a kept song");
        self.plays += 1;
        self.library
            .begin_play(self.plays, &track, self.library.now_ms())
            .unwrap();
        self.library
            .end_play(self.plays, Duration::from_millis(listened_ms), reason)
            .unwrap();
        self.clock.advance(Duration::from_secs(1));
    }

    fn finish(&mut self, n: u128) {
        self.play(n, 200_000, EndReason::Finished);
    }

    fn later(&self, hours: u64) {
        self.clock.advance(Duration::from_secs(hours * 3_600));
    }

    fn snapshot(&self, weights: &Weights) -> Snapshot {
        Snapshot::new(weights, &self.library.listening().unwrap())
    }

    fn signals(&self, n: u128) -> Signals {
        self.snapshot(&WEIGHTS).signals(id(n)).unwrap().clone()
    }

    fn pick_with_tail(
        &self,
        weights: &Weights,
        recent: &[u128],
        tail: &[u128],
        current: u128,
        upcoming: &[u128],
    ) -> Option<u128> {
        let ids = |list: &[u128]| list.iter().copied().map(id).collect::<Vec<_>>();
        let recent = ids(recent);
        let tail = ids(tail);
        let upcoming = ids(upcoming);
        self.snapshot(weights)
            .pick_with_tail(
                weights,
                self.library.now_ms(),
                PickContext {
                    recently_played: &recent,
                    tail: &tail,
                    current: id(current),
                    upcoming: &upcoming,
                    failed: &[],
                    heard: &[],
                    near: Near::default(),
                },
            )
            .map(|id| id.as_u128())
    }

    fn pick_with(
        &self,
        weights: &Weights,
        history: &[u128],
        current: u128,
        upcoming: &[u128],
    ) -> Option<u128> {
        let ids = |list: &[u128]| list.iter().copied().map(id).collect::<Vec<_>>();
        self.snapshot(weights)
            .pick(
                weights,
                self.library.now_ms(),
                &ids(history),
                id(current),
                &ids(upcoming),
            )
            .map(|id| id.as_u128())
    }

    /// A pick after a current song the library does not hold.
    fn pick(&self, upcoming: &[u128]) -> Option<u128> {
        self.pick_with(&WEIGHTS, &[], 999_999, upcoming)
    }

    fn top(&self) -> Option<u128> {
        self.pick_with(&RANKING, &[], 999_999, &[])
    }

    /// Picks one after the other, each queued, until there is none.
    fn all_picks(&self) -> Vec<u128> {
        let mut picked = Vec::new();
        while let Some(next) = self.pick(&picked) {
            assert!(!picked.contains(&next), "picked {next} twice");
            picked.push(next);
        }
        picked
    }
}

#[test]
fn a_skip_is_a_play_moved_on_from_in_under_thirty_seconds() {
    let mut shelf = Shelf::of(2);
    shelf.play(1, 29_999, EndReason::Skipped);
    shelf.play(1, 30_000, EndReason::Skipped);
    shelf.play(2, 1_000, EndReason::Skipped);

    let first = shelf.signals(1);
    assert_eq!((first.plays, first.skips, first.heard), (2, 1, 1));
    assert_eq!(shelf.signals(2).skips, 1);
}

#[test]
fn replaced_failed_exit_and_interrupted_plays_are_never_skips() {
    let mut shelf = Shelf::of(1);
    shelf.play(1, 1_000, EndReason::Replaced);
    shelf.play(1, 1_000, EndReason::Failed);
    shelf.play(1, 1_000, EndReason::Exit);
    // A crash leaves a play open; the next start closes it as interrupted.
    shelf
        .library
        .begin_play(40, &song(1), shelf.library.now_ms())
        .unwrap();

    let signals = shelf.signals(1);

    assert_eq!((signals.plays, signals.skips), (4, 0));
    // A failed play was not heard.
    assert_eq!((signals.heard, signals.finished), (3, 0));
}

#[test]
fn an_interrupted_play_reads_as_no_skip_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lumen.db");
    let (library, _) = library_at(&path);
    library.begin_play(1, &song(1), library.now_ms()).unwrap();
    drop(library);
    let (library, _) = library_at(&path);

    let snapshot = Snapshot::new(&WEIGHTS, &library.listening().unwrap());

    let signals = snapshot.signals(id(1)).unwrap();
    assert_eq!((signals.plays, signals.skips), (1, 0));
}

#[test]
fn finished_plays_and_the_last_play_are_counted() {
    let mut shelf = Shelf::of(1);
    shelf.finish(1);
    let last = shelf.library.now_ms();
    shelf.finish(1);

    let signals = shelf.signals(1);

    assert_eq!((signals.plays, signals.finished, signals.heard), (2, 2, 2));
    assert_eq!(signals.last_played_ms, Some(last));
    assert_eq!(signals.hours.iter().sum::<u32>(), 2);
    assert!(!signals.liked);
}

#[test]
fn a_song_liked_in_lumen_ranks_up() {
    let shelf = Shelf::of(3);
    shelf.library.like(&song(2)).unwrap();

    assert!(shelf.signals(2).liked);
    assert_eq!(shelf.top(), Some(2));
}

#[test]
fn a_song_imported_from_the_spotify_likes_ranks_up() {
    let shelf = Shelf::of(3);
    let mut imported = song(2);
    imported.sources.push(SourceRef {
        kind: SourceKind::Spotify,
        id: "liked".to_owned(),
    });
    let import = shelf.library.begin_spotify_import().unwrap();
    shelf
        .library
        .store_spotify_page(&[(0, imported)], import)
        .unwrap();

    assert!(shelf.signals(2).liked);
    assert_eq!(shelf.top(), Some(2));
}

#[test]
fn a_song_imported_from_the_soundcloud_likes_ranks_up() {
    let shelf = Shelf::of(3);
    let import = shelf.library.begin_soundcloud_import(7).unwrap();
    let liked = SoundcloudSong {
        track: song(2),
        playability: Playability::Whole,
    };
    shelf
        .library
        .store_soundcloud_likes(&[(0, liked)], &import)
        .unwrap();

    assert!(shelf.signals(2).liked);
    assert_eq!(shelf.top(), Some(2));
}

#[test]
fn a_song_often_finished_ranks_above_one_finished_once() {
    let mut shelf = Shelf::of(3);
    shelf.finish(3);
    for _ in 0..4 {
        shelf.finish(2);
    }

    assert_eq!(shelf.top(), Some(2));
    assert_eq!(shelf.pick_with(&RANKING, &[], 999_999, &[2]), Some(3));
}

#[test]
fn a_skipped_song_ranks_below_one_never_played() {
    let mut shelf = Shelf::of(3);
    shelf.play(1, 2_000, EndReason::Skipped);
    shelf.play(2, 2_000, EndReason::Skipped);

    assert_eq!(shelf.top(), Some(3));
}

#[test]
fn a_song_that_has_rested_ranks_above_one_just_heard() {
    let mut shelf = Shelf::of(2);
    shelf.finish(2);
    shelf.later(24 * 40);
    shelf.finish(1);

    assert_eq!(shelf.top(), Some(2));
}

#[test]
fn a_song_heard_at_this_time_of_day_ranks_up() {
    let mut shelf = Shelf::of(2);
    shelf.finish(1);
    shelf.later(12);
    shelf.finish(2);
    // A day on, at the time song 1 was heard, then at song 2's.
    let only_the_time = Weights {
        rested: 0.0,
        ..RANKING
    };
    shelf.later(12);
    assert_eq!(shelf.pick_with(&only_the_time, &[], 999_999, &[]), Some(1));

    shelf.later(12);
    assert_eq!(shelf.pick_with(&only_the_time, &[], 999_999, &[]), Some(2));
}

#[test]
fn the_current_and_the_upcoming_songs_are_not_picked() {
    let shelf = Shelf::of(3);

    assert_eq!(shelf.pick_with(&WEIGHTS, &[], 1, &[2]), Some(3));
    assert_eq!(shelf.pick_with(&WEIGHTS, &[], 1, &[2, 3]), None);
}

#[test]
fn none_of_the_last_fifty_songs_played_repeats() {
    let mut shelf = Shelf::of(52);
    // Song 52 is never played; song 1 is the 51st latest, so it may come back.
    for n in 1..=51 {
        shelf.finish(n);
    }
    shelf.library.like(&song(2)).unwrap();

    assert_eq!(shelf.pick(&[]), Some(1));
    assert_eq!(shelf.pick(&[1]), Some(52));
    // Nothing else is left: the one heard longest ago comes first.
    assert_eq!(shelf.pick(&[1, 52]), Some(2));
    assert_eq!(shelf.pick(&[1, 52, 2]), Some(3));
}

#[test]
fn recent_songs_come_back_oldest_first_when_nothing_else_is_left() {
    let mut shelf = Shelf::of(3);
    for n in [2, 3, 1] {
        shelf.finish(n);
    }
    shelf.library.like(&song(1)).unwrap();

    assert_eq!(shelf.all_picks(), [2, 3, 1]);
}

#[test]
fn the_fifty_are_different_songs_however_often_each_played() {
    let mut shelf = Shelf::of(3);
    shelf.finish(1);
    for _ in 0..60 {
        shelf.finish(2);
    }

    assert_eq!(shelf.all_picks(), [3, 1, 2]);
}

#[test]
fn unplayed_history_does_not_hold_a_song_back_but_still_counts_for_artist_spacing() {
    let shelf = Shelf::of(3);
    shelf.library.like(&song(1)).unwrap();
    let same_artist = Shelf::new();
    same_artist.add(&by(1, &["Mira Sol"]));
    same_artist.add(&by(2, &["Mira Sol"]));
    same_artist.add(&by(3, &["Mira Sol"]));
    same_artist.add(&song(4));

    assert_eq!(
        shelf.pick_with_tail(&WEIGHTS, &[], &[2, 3], 999_999, &[]),
        Some(1)
    );
    assert_eq!(
        same_artist.pick_with_tail(&WEIGHTS, &[], &[1, 2], 999_999, &[1, 2]),
        Some(4)
    );
}

#[test]
fn a_song_the_queue_has_passed_counts_as_played_lately() {
    // One that failed before it made a sound is in no history.
    let shelf = Shelf::of(2);
    shelf.library.like(&song(1)).unwrap();

    assert_eq!(shelf.pick_with(&WEIGHTS, &[1], 999_999, &[]), Some(2));
    assert_eq!(shelf.pick_with(&WEIGHTS, &[1], 999_999, &[2]), Some(1));
}

/// Songs 1 to 3 by Mira, the third liked, and song 4 by someone else.
fn one_artist() -> Shelf {
    let shelf = Shelf::new();
    for n in 1..=3 {
        shelf.add(&by(n, &["Mira Sol"]));
    }
    shelf.add(&song(4));
    shelf.library.like(&by(3, &["Mira Sol"])).unwrap();
    shelf
}

#[test]
fn no_third_song_by_one_artist_follows_two_in_the_queue_tail() {
    let shelf = one_artist();

    // The current song and the one upcoming; two upcoming; history and current.
    assert_eq!(shelf.pick_with(&WEIGHTS, &[], 1, &[2]), Some(4));
    assert_eq!(shelf.pick_with(&WEIGHTS, &[], 4, &[1, 2]), None);
    assert_eq!(shelf.pick_with(&WEIGHTS, &[1], 2, &[]), Some(4));
}

#[test]
fn a_second_song_by_one_artist_may_follow() {
    let shelf = one_artist();

    assert_eq!(shelf.pick_with(&WEIGHTS, &[], 4, &[1]), Some(3));
    assert_eq!(shelf.pick_with(&WEIGHTS, &[], 1, &[]), Some(3));
}

#[test]
fn a_shared_artist_counts_whoever_else_is_on_the_song() {
    let shelf = Shelf::new();
    shelf.add(&by(1, &["Mira Sol"]));
    shelf.add(&by(2, &["Bo", "mira sol"]));
    shelf.add(&by(3, &["Cleo", "Mira Sol"]));
    shelf.add(&song(4));
    shelf.library.like(&by(3, &["Cleo", "Mira Sol"])).unwrap();

    assert_eq!(shelf.pick_with(&WEIGHTS, &[], 1, &[2]), Some(4));
}

#[test]
fn the_artist_limit_holds_even_when_only_a_recent_song_obeys_it() {
    let mut shelf = one_artist();
    shelf.finish(4);

    assert_eq!(shelf.pick_with(&WEIGHTS, &[], 1, &[2]), Some(4));
}

#[test]
fn songs_that_share_a_ref_are_picked_once() {
    let shelf = Shelf::new();
    shelf.add(&song(1));
    let spotify = Track {
        sources: vec![SourceRef {
            kind: SourceKind::Spotify,
            id: "sp1".to_owned(),
        }],
        title: "Another name".to_owned(),
        ..song(2)
    };
    shelf.add(&spotify);
    shelf
        .library
        .keep_match(&Match {
            from: spotify.sources[0].clone(),
            to: song(1).sources[0].clone(),
            scores: MatchScores {
                artist: 100.0,
                title: 100.0,
                duration: 100.0,
                overall: 100.0,
            },
        })
        .unwrap();

    assert_eq!(shelf.all_picks().len(), 1);
    assert_eq!(shelf.pick_with(&WEIGHTS, &[], 2, &[]), None);
}

#[test]
fn songs_that_share_an_isrc_are_picked_once() {
    let shelf = Shelf::new();
    shelf.add(&Track {
        isrc: Some("USRC17607839".to_owned()),
        ..song(1)
    });
    shelf.add(&Track {
        isrc: Some("us-rc1-76-07839".to_owned()),
        ..song(2)
    });

    assert_eq!(shelf.all_picks().len(), 1);
}

#[test]
fn one_title_and_artist_within_three_seconds_is_one_song() {
    let shelf = Shelf::of(1);
    let mut near = twin(2, 1, SourceKind::SoundCloud);
    near.title = "SONG 1!".to_owned();
    near.duration_ms += 3_000;
    shelf.add(&near);

    assert_eq!(shelf.all_picks().len(), 1);
}

#[test]
fn a_longer_gap_another_artist_or_an_unknown_length_keeps_songs_apart() {
    let shelf = Shelf::of(1);
    let mut longer = twin(2, 1, SourceKind::SoundCloud);
    longer.duration_ms += 3_001;
    shelf.add(&longer);
    let mut other = twin(3, 1, SourceKind::SoundCloud);
    other.artists = vec!["Someone".to_owned()];
    shelf.add(&other);
    let mut unknown = twin(4, 1, SourceKind::SoundCloud);
    unknown.duration_ms = 0;
    shelf.add(&unknown);

    assert_eq!(shelf.all_picks().len(), 4);
}

#[test]
fn the_copy_from_youtube_music_stands_for_a_song() {
    let shelf = Shelf::new();
    shelf.add(&twin(1, 7, SourceKind::SoundCloud));
    shelf.add(&twin(2, 7, SourceKind::YouTube));

    assert_eq!(shelf.all_picks(), [2]);
}

#[test]
fn a_native_youtube_music_copy_stands_before_a_matched_spotify_one() {
    let mut shelf = Shelf::new();
    shelf.add(&twin(1, 7, SourceKind::YouTube));
    let mut matched = twin(2, 7, SourceKind::Spotify);
    matched.sources.push(SourceRef {
        kind: SourceKind::YouTube,
        id: "match2".to_owned(),
    });
    shelf.add(&matched);
    shelf.finish(2);
    shelf.later(24);

    assert_eq!(shelf.all_picks(), [1]);
}

#[test]
fn a_song_played_lately_holds_its_copies_back_too() {
    let mut shelf = Shelf::of(2);
    shelf.add(&twin(3, 1, SourceKind::SoundCloud));
    shelf.finish(3);

    assert_eq!(shelf.pick(&[]), Some(2));
    assert_eq!(shelf.signals(1).plays, 1);
}

#[test]
fn a_like_and_a_skip_on_one_copy_count_for_the_song() {
    let mut shelf = Shelf::of(2);
    shelf.add(&twin(3, 2, SourceKind::Spotify));
    shelf
        .library
        .like(&twin(3, 2, SourceKind::Spotify))
        .unwrap();

    assert_eq!(shelf.top(), Some(2));

    for _ in 0..3 {
        shelf.play(3, 1_000, EndReason::Skipped);
    }
    assert_eq!(shelf.top(), Some(1));
}

#[test]
fn a_song_with_nothing_to_play_from_is_never_picked() {
    let shelf = Shelf::new();
    let unmatched = Track {
        sources: vec![SourceRef {
            kind: SourceKind::Spotify,
            id: "sp1".to_owned(),
        }],
        ..song(1)
    };
    let import = shelf.library.begin_spotify_import().unwrap();
    shelf
        .library
        .store_spotify_page(&[(0, unmatched)], import)
        .unwrap();
    let preview = Track {
        sources: vec![SourceRef {
            kind: SourceKind::SoundCloud,
            id: "2".to_owned(),
        }],
        ..song(2)
    };
    let import = shelf.library.begin_soundcloud_import(7).unwrap();
    let barred = SoundcloudSong {
        track: preview,
        playability: Playability::No(Unplayable::Preview),
    };
    shelf
        .library
        .store_soundcloud_likes(&[(0, barred)], &import)
        .unwrap();

    assert_eq!(shelf.pick(&[]), None);

    shelf.add(&song(3));
    assert_eq!(shelf.all_picks(), [3]);
}

#[test]
fn a_made_up_sample_song_is_never_picked() {
    // A `--list` run's library holds them: a pick would ask a service for a
    // song that does not exist.
    let shelf = Shelf::new();
    let samples = Catalog::default();
    for &id in samples
        .playlist(LONG_PLAYLIST_ID)
        .unwrap()
        .tracks
        .iter()
        .take(20)
    {
        shelf.add(samples.track(id).unwrap());
    }

    assert_eq!(shelf.pick(&[]), None);

    shelf.add(&song(3));
    assert_eq!(shelf.all_picks(), [3]);
}

#[test]
fn an_empty_library_has_nothing_to_pick() {
    assert_eq!(Shelf::new().pick(&[]), None);
}

/// The pick after the song 1 that stays near the songs `near` and the
/// `offered` ones.
fn pick_near(shelf: &Shelf, near: &[u128], offered: &[u128], upcoming: &[u128]) -> Option<u128> {
    let ids = |list: &[u128]| list.iter().copied().map(id).collect::<Vec<_>>();
    let (near, offered) = (ids(near), ids(offered).into_iter().collect());
    let upcoming = ids(upcoming);
    let context = PickContext {
        recently_played: &[],
        tail: &[],
        current: id(1),
        upcoming: &upcoming,
        failed: &[],
        heard: &[],
        near: Near {
            songs: &near,
            offered: Some(&offered),
        },
    };
    let snapshot = shelf.snapshot(&RANKING);
    let pick = snapshot.pick_with_tail(&RANKING, shelf.library.now_ms(), context);
    pick.map(|id| id.as_u128())
}

#[test]
fn related_songs_come_before_better_liked_ones_and_then_the_rest() {
    let shelf = Shelf::of(2);
    shelf.add(&by(3, &["Artist 1", "Guest"]));
    shelf.add(&song(4));
    shelf.library.like(&song(4)).unwrap();

    // By an artist of a song named, then one a service offered.
    assert_eq!(pick_near(&shelf, &[1], &[2], &[]), Some(2));
    assert_eq!(pick_near(&shelf, &[1], &[2], &[2]), Some(3));
    // Nothing related is left.
    assert_eq!(pick_near(&shelf, &[1], &[2], &[2, 3]), Some(4));
}

#[test]
fn a_copy_of_an_offered_song_is_related() {
    let shelf = Shelf::of(3);
    shelf.add(&twin(20, 3, SourceKind::SoundCloud));
    shelf.library.like(&song(2)).unwrap();

    assert_eq!(pick_near(&shelf, &[], &[20], &[]), Some(3));
}

/// The next of a fixed run of numbers below `below` (xorshift), so that a
/// failure comes again.
fn roll(state: &mut u64, below: u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state % below
}

/// With a copy that has every play, a pick is the one of the rule before the
/// copy could be older: of songs all held back, the first that may come, in the
/// order of the copy's plays and then of what else the Queue passed.
#[test]
fn a_pick_from_a_current_copy_follows_the_order_of_the_copy() {
    let mut state = 0x9e37_79b9_7f4a_7c15;
    for case in 0..20_000 {
        let count = 3 + u128::from(roll(&mut state, 4));
        let songs = (1..=count)
            .map(|n| LibrarySong {
                track: song(n),
                liked: roll(&mut state, 3) == 0,
                barred: false,
            })
            .collect();
        // The plays of earlier launches, then those of this one.
        let earlier: Vec<u128> = (0..roll(&mut state, 8))
            .map(|_| 1 + u128::from(roll(&mut state, count as u64)))
            .collect();
        let launch: Vec<u128> = (0..roll(&mut state, 6))
            .map(|_| 1 + u128::from(roll(&mut state, count as u64)))
            .collect();
        let plays = earlier.iter().chain(&launch).zip(0..).map(|(&n, at)| Play {
            track_id: id(n),
            started_at_ms: at * 1_000,
            listened_ms: 200_000,
            end: Some(EndReason::Finished),
        });
        let listening = Listening {
            songs,
            plays: plays.collect(),
        };
        // What sounded in this launch, each once, the latest last.
        let mut sounded: Vec<u128> = Vec::new();
        for &n in &launch {
            sounded.retain(|&has| has != n);
            sounded.push(n);
        }
        // Passed without a sound here: a restored or a failed pick. Every song
        // with no play is one, so that all are held back.
        let played = |n: &u128| earlier.contains(n) || launch.contains(n);
        let mut passed: Vec<u128> = (1..=count)
            .filter(|n| !sounded.contains(n) && (!played(n) || roll(&mut state, 2) == 0))
            .collect();
        passed.extend(&sounded);
        let current = 1 + u128::from(roll(&mut state, count as u64));

        // The copy's songs, the one heard longest ago first.
        let mut order: Vec<u128> = Vec::new();
        for &n in earlier.iter().chain(&launch) {
            order.retain(|&has| has != n);
            order.push(n);
        }
        let unheard: Vec<u128> = passed
            .iter()
            .copied()
            .filter(|n| !order.contains(n))
            .collect();
        order.extend(unheard);
        let before = order.into_iter().find(|&n| n != current);

        let recent: Vec<Uuid> = passed.iter().copied().map(id).collect();
        let heard: Vec<Uuid> = sounded.iter().copied().map(id).collect();
        let pick = Snapshot::new(&WEIGHTS, &listening).pick_with_tail(
            &WEIGHTS,
            START_MS,
            PickContext {
                recently_played: &recent,
                tail: &[],
                current: id(current),
                upcoming: &[],
                failed: &[],
                heard: &heard,
                near: Near::default(),
            },
        );

        assert_eq!(
            pick.map(|id| id.as_u128()),
            before,
            "case {case}: earlier {earlier:?}, launch {launch:?}, passed {passed:?}, current {current}"
        );
    }
}
