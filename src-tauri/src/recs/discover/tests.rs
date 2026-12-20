//! Discover's sections, over an in-memory library and a clock the test moves.

use std::time::Duration;

use uuid::Uuid;

use super::*;
use crate::catalog::{SourceRef, Track};
use crate::library::PlaylistSummary;
use crate::library::testing::{memory, song as base};
use crate::library::{EndReason, Match, MatchScores};
use crate::recs::SharedCopy;
use crate::sources::youtube::testing::FakeClock;

const DAY: Duration = Duration::from_secs(24 * 3_600);
const LOGIN: &str = "login-a";

/// A YouTube song nothing else here is by or like.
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

fn from(n: u128, kind: SourceKind) -> Track {
    Track {
        sources: vec![SourceRef {
            kind,
            id: format!("{kind:?}{n}"),
        }],
        ..song(n)
    }
}

fn numbers(songs: &[Uuid]) -> Vec<u128> {
    songs.iter().map(Uuid::as_u128).collect()
}

/// The sections over the library as it stands.
fn rows(
    library: &Library,
    logins: &Logins,
    source: Option<SourceKind>,
) -> Result<DiscoverRecs, LibraryError> {
    let copy = SharedCopy::default().current(library)?;
    super::rows(library, &copy, logins, source)
}

fn ids(lists: &[PlaylistSummary]) -> Vec<String> {
    lists.iter().map(|list| list.id.clone()).collect()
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

    fn answer(&self, seed: &Track, songs: &[Track]) {
        let seed = &seed.sources[0];
        self.library
            .keep_radio(seed.kind, LOGIN, &seed.id, songs)
            .unwrap();
    }

    fn match_to_youtube(&self, track: &Track) {
        self.library
            .keep_match(&Match {
                from: track.sources[0].clone(),
                to: SourceRef {
                    kind: SourceKind::YouTube,
                    id: format!("match-{}", track.id.as_u128()),
                },
                scores: MatchScores {
                    title: 100.0,
                    artist: 100.0,
                    duration: 100.0,
                    overall: 100.0,
                },
            })
            .unwrap();
    }

    fn playlist(&self, name: &str, tracks: &[Track]) -> String {
        let list = self.library.create_playlist(name).unwrap();
        for track in tracks {
            self.library.add_to_playlist(&list.id, track).unwrap();
        }
        list.id
    }

    fn rows(&self, source: Option<SourceKind>) -> DiscoverRecs {
        let logins = Logins {
            youtube: Some(LOGIN),
            soundcloud: Some(LOGIN),
        };
        rows(&self.library, &logins, source).unwrap()
    }
}

#[test]
fn an_empty_library_has_nothing_to_discover() {
    let shelf = Shelf::new();

    assert_eq!(shelf.rows(None), DiscoverRecs::default());
}

#[test]
fn the_seeds_are_the_eight_playable_songs_heard_latest() {
    let mut shelf = Shelf::new();
    for n in 1..=10 {
        shelf.finish(&song(n));
    }
    shelf.finish(&from(11, SourceKind::Spotify));
    shelf.play(&song(12), 4_000, EndReason::Skipped);

    let found = shelf.rows(None);

    assert_eq!(numbers(&found.recent_seeds), [10, 9, 8, 7, 6, 5, 4, 3]);
}

#[test]
fn two_because_rows_come_from_the_latest_seeds_with_a_kept_radio() {
    let mut shelf = Shelf::new();
    for n in 1..=4 {
        shelf.finish(&song(n));
    }
    shelf.answer(&song(1), &[song(20)]);
    shelf.answer(&song(2), &[song(21), song(22)]);
    shelf.answer(&song(3), &[song(22), song(23)]);

    let found = shelf.rows(None);

    let shown: Vec<(&str, Vec<u128>)> = found
        .because
        .iter()
        .map(|row| (row.seed.as_str(), numbers(&row.songs)))
        .collect();
    // Song 22 is in the first row only.
    assert_eq!(shown, [("Song 3", vec![22, 23]), ("Song 2", vec![21])]);
    assert!(shelf.library.track(song(23).id).unwrap().is_some());
    assert_eq!(shelf.library.track(song(20).id).unwrap(), None);
}

#[test]
fn without_a_login_no_kept_radio_is_shown() {
    let mut shelf = Shelf::new();
    shelf.like(&song(1));
    shelf.finish(&song(1));
    shelf.answer(&song(1), &[song(20)]);

    let found = rows(&shelf.library, &Logins::default(), None).unwrap();

    assert!(found.because.is_empty());
    assert!(!found.for_you.contains(&song(20).id));
}

#[test]
fn the_picks_blend_the_radios_of_liked_songs_with_liked_artists_songs() {
    let shelf = Shelf::new();
    let liked = by(1, "Mira");
    shelf.like(&liked);
    // By a liked artist, never played.
    shelf.library.keep(&by(2, "Mira")).unwrap();
    // Offered for the liked song, one of them by a liked artist.
    shelf.answer(&liked, &[song(30), by(31, "Mira")]);
    // Unrelated.
    shelf.library.keep(&song(3)).unwrap();
    shelf.clock.advance(DAY);
    shelf.answer(&liked, &[song(30), by(31, "Mira")]);

    let found = shelf.rows(None);

    let mut picks = numbers(&found.for_you);
    // The liked one scores highest.
    assert_eq!(picks[0], 1);
    picks.sort_unstable();
    assert_eq!(picks, [1, 2, 30, 31]);
    assert!(shelf.library.track(song(30).id).unwrap().is_some());
}

#[test]
fn the_picks_are_bounded_spaced_by_artist_and_apart_from_because() {
    let mut shelf = Shelf::new();
    for n in 1..=20 {
        shelf.like(&song(n));
    }
    for n in 101..=106 {
        shelf.like(&by(n, "Same"));
    }
    let seed = song(50);
    shelf.finish(&seed);
    shelf.answer(&seed, &[song(1), song(2)]);

    let found = shelf.rows(None);

    assert_eq!(found.for_you.len(), 12);
    assert!(!found.for_you.contains(&song(1).id));
    assert!(!found.for_you.contains(&song(2).id));
    let same: Vec<bool> = numbers(&found.for_you).iter().map(|&n| n > 100).collect();
    assert!(!same.windows(3).any(|run| run.iter().all(|&same| same)));
}

#[test]
fn a_song_only_spotify_knows_is_not_picked_or_rediscovered() {
    let shelf = Shelf::new();
    let unmatched = from(1, SourceKind::Spotify);
    shelf.like(&unmatched);
    shelf.clock.advance(DAY * 40);

    let found = shelf.rows(None);

    assert!(found.for_you.is_empty());
    assert!(found.rediscover.is_empty());
}

#[test]
fn rediscover_holds_rested_songs_the_picks_left() {
    let shelf = Shelf::new();
    for n in 1..=20 {
        shelf.like(&song(n));
    }
    shelf.clock.advance(DAY * 40);

    let found = shelf.rows(None);

    assert_eq!(found.rediscover.len(), 8);
    assert!(
        found
            .rediscover
            .iter()
            .all(|id| !found.for_you.contains(id))
    );
}

#[test]
fn playlists_are_ranked_by_liked_artists_and_by_how_long_they_rested() {
    let shelf = Shelf::new();
    shelf.like(&by(1, "Mira"));
    let other = shelf.playlist("Other", &[song(2)]);
    let half = shelf.playlist("Half", &[by(3, "Mira"), song(4)]);
    let all = shelf.playlist("All", &[by(5, "Mira")]);
    let played = shelf.playlist("Played", &[song(6)]);
    shelf.playlist("Empty", &[]);
    shelf.library.mark_playlist_played(&played).unwrap();
    shelf.clock.advance(DAY);

    let found = shelf.rows(None);

    assert_eq!(ids(&found.playlists), [all, half, other, played]);
}

#[test]
fn at_most_eight_playlists_are_shown() {
    let shelf = Shelf::new();
    for n in 1..=10 {
        shelf.playlist(&format!("List {n}"), &[song(n)]);
    }

    assert_eq!(shelf.rows(None).playlists.len(), 8);
}

#[test]
fn a_source_narrows_every_section_and_counts_matched_songs() {
    let mut shelf = Shelf::new();
    let tube = song(1);
    let cloud = from(2, SourceKind::SoundCloud);
    let matched = from(3, SourceKind::Spotify);
    for track in [&tube, &cloud, &matched] {
        shelf.like(track);
        shelf.finish(track);
    }
    shelf.match_to_youtube(&matched);
    shelf.answer(&tube, &[song(20)]);
    shelf.answer(&cloud, &[from(21, SourceKind::SoundCloud)]);
    let tube_list = shelf.playlist("Tube", std::slice::from_ref(&tube));
    let cloud_list = shelf.playlist("Cloud", std::slice::from_ref(&cloud));

    let found = shelf.rows(Some(SourceKind::SoundCloud));

    assert_eq!(numbers(&found.recent_seeds), [2]);
    assert_eq!(found.because.len(), 1);
    assert_eq!(numbers(&found.because[0].songs), [21]);
    assert_eq!(numbers(&found.for_you), [2]);
    assert_eq!(ids(&found.playlists), [cloud_list]);

    let found = shelf.rows(Some(SourceKind::Spotify));
    assert_eq!(numbers(&found.recent_seeds), [3]);
    assert_eq!(numbers(&found.for_you), [3]);
    assert!(found.because.is_empty());
    assert!(found.playlists.is_empty());

    let found = shelf.rows(Some(SourceKind::YouTube));
    assert_eq!(numbers(&found.recent_seeds), [3, 1]);
    assert_eq!(ids(&found.playlists), [tube_list]);

    shelf.clock.advance(DAY * 40);
    let found = shelf.rows(Some(SourceKind::SoundCloud));
    assert!(found.rediscover.iter().all(|&id| id == cloud.id));
}
