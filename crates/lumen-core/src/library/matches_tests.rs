use rusqlite::StatementStatus;
use uuid::Uuid;

use super::super::testing::{memory, reopen, song};
use super::*;
use crate::catalog::{SourceKind, Track};
use crate::library::{QueuedPlaylist, SpotifyPlaylist};

fn found() -> Match {
    Match {
        from: SourceRef {
            kind: SourceKind::Spotify,
            id: "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
        },
        to: SourceRef {
            kind: SourceKind::YouTube,
            id: "dQw4w9WgXcQ".to_owned(),
        },
        scores: MatchScores {
            artist: 100.0,
            title: 91.5,
            duration: 74.081_822_068_171_79,
            overall: 87.25,
        },
    }
}

#[test]
fn a_match_comes_back_with_its_scores_after_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lumen.db");
    let first = reopen(&path);
    first.keep_match(&found()).unwrap();
    drop(first);

    let again = reopen(&path).match_for(&found().from).unwrap();

    assert_eq!(again, Some(found()));
}

/// The second of two automatic saves for the same song is dropped,
/// whatever the kind it points at.
#[test]
fn a_later_automatic_save_is_dropped_whatever_its_kind() {
    let from = found().from;
    let saves = [
        (
            SourceRef {
                kind: SourceKind::YouTube,
                id: "dQw4w9WgXcQ".to_owned(),
            },
            SourceRef {
                kind: SourceKind::SoundCloud,
                id: "42".to_owned(),
            },
        ),
        (
            SourceRef {
                kind: SourceKind::SoundCloud,
                id: "42".to_owned(),
            },
            SourceRef {
                kind: SourceKind::YouTube,
                id: "dQw4w9WgXcQ".to_owned(),
            },
        ),
    ];
    for (first_to, later_to) in saves {
        let (library, _) = memory();
        let first = Match {
            from: from.clone(),
            to: first_to,
            ..found()
        };
        library.keep_match(&first).unwrap();
        let later = Match {
            from: from.clone(),
            to: later_to,
            ..found()
        };

        library.keep_match(&later).unwrap();

        assert_eq!(library.match_for(&from).unwrap(), Some(first));
    }
}

/// A YouTube Music song the user may settle on for a song.
fn chosen() -> Track {
    Track {
        id: Uuid::from_u128(1_000),
        title: "Candidate".to_owned(),
        sources: vec![SourceRef {
            kind: SourceKind::YouTube,
            id: "chosen00001".to_owned(),
        }],
        ..song(1_000)
    }
}

/// A match the user settled by hand is never replaced, whatever kind an
/// automatic save arrived with.
#[test]
fn an_automatic_save_never_replaces_a_manual_match() {
    for to in [
        SourceRef {
            kind: SourceKind::YouTube,
            id: "video000009".to_owned(),
        },
        SourceRef {
            kind: SourceKind::SoundCloud,
            id: "42".to_owned(),
        },
    ] {
        let library = with_imported(1);
        library
            .correct_match(Uuid::from_u128(1), &chosen())
            .unwrap();
        let found = Match {
            from: imported(1).sources.remove(0),
            to,
            ..found()
        };
        library.keep_match(&found).unwrap();

        assert_eq!(refs(&library, 1), ["spotify000000000000001", "chosen00001"]);
    }
}

/// Song `n` as the import stores it: a Track only Spotify knows.
fn imported(n: u128) -> Track {
    Track {
        sources: vec![SourceRef {
            kind: SourceKind::Spotify,
            id: format!("spotify{n:015}"),
        }],
        ..song(n)
    }
}

/// A library that imported songs 1 to `count`.
fn with_imported(count: u128) -> Library {
    let (library, _) = memory();
    let import = library.begin_spotify_import().unwrap();
    let songs: Vec<_> = (1..=count).map(|n| (n as usize, imported(n))).collect();
    library.store_spotify_page(&songs, import).unwrap();
    library
}

fn matched(library: &Library, n: u128, video: &str) {
    let found = Match {
        from: imported(n).sources.remove(0),
        to: SourceRef {
            kind: SourceKind::YouTube,
            id: video.to_owned(),
        },
        ..found()
    };
    library.keep_match(&found).unwrap();
}

/// The matcher reads the counts after every song, minimized or not, so
/// their cost must grow with the number of songs, not with its square.
#[test]
fn counting_progress_costs_the_same_per_song_however_long_the_playlist() {
    let steps = |count: u128| {
        let (library, _) = memory();
        let songs: Vec<Track> = (1..=count).map(imported).collect();
        library
            .create_playlist_with("long", "Long", &songs)
            .unwrap();
        let conn = library.conn();
        let mut counting = conn.prepare(&progress_sql()).unwrap();
        let total: i64 = counting.query_row([], |row| row.get(1)).unwrap();
        assert_eq!(u128::try_from(total).unwrap(), count);
        counting.get_status(StatementStatus::VmStep)
    };

    let (short, long) = (steps(500), steps(1_000));

    assert!(
        long < short * 3,
        "{short} steps for 500 songs, {long} for 1,000"
    );
}

fn refs(library: &Library, n: u128) -> Vec<String> {
    let track = library.track(Uuid::from_u128(n)).unwrap().unwrap();
    track.sources.into_iter().map(|source| source.id).collect()
}

#[test]
fn a_matched_song_carries_its_youtube_ref_and_is_no_longer_greyed_out() {
    let library = with_imported(2);

    matched(&library, 1, "video000001");

    assert_eq!(refs(&library, 1), ["spotify000000000000001", "video000001"]);
    let rows = library.spotify_slice(0, 10).unwrap().tracks;
    assert_eq!((rows[0].unmatched, rows[1].unmatched), (false, true));
}

#[test]
fn keeping_a_matched_song_again_leaves_the_match_to_say_what_plays_it() {
    let library = with_imported(1);
    matched(&library, 1, "video000001");
    let played = library.track(Uuid::from_u128(1)).unwrap().unwrap();

    assert_eq!(library.keep(&played).unwrap(), played.id);
    // A later automatic save for the song is dropped: the first saved
    // match stays.
    matched(&library, 1, "video000002");

    assert_eq!(refs(&library, 1), ["spotify000000000000001", "video000001"]);
}

#[test]
fn a_spotify_song_from_search_in_a_playlist_waits_for_matching_without_a_lookup() {
    let (library, _) = memory();
    let list = library.create_playlist("Mix").unwrap();
    let hit = imported(1);

    // Played first, as a search hit may be.
    library.keep(&hit).unwrap();
    library.add_to_playlist(&list.id, &hit).unwrap();
    library.add_to_playlist(&list.id, &hit).unwrap();

    // The import's sign-in is neither asked about it nor kept for it.
    assert!(!library.spotify_lookups_pending().unwrap());
    assert_eq!(
        library.spotify_meta(&hit.sources[0].id).unwrap(),
        Some(SpotifyMeta::default())
    );
    assert!(library.next_to_match().unwrap().is_some());
}

#[test]
fn an_imported_song_put_in_a_playlist_is_still_looked_up() {
    let library = with_imported(1);
    let list = library.create_playlist("Mix").unwrap();

    library.add_to_playlist(&list.id, &imported(1)).unwrap();

    assert!(library.spotify_lookups_pending().unwrap());
    let id = &imported(1).sources[0].id;
    assert_eq!(library.spotify_meta(id).unwrap(), None);
}

#[test]
fn songs_wait_in_spotifys_order_until_matched_or_given_up() {
    let library = with_imported(3);
    let next = |library: &Library| {
        let waiting = library.next_to_match().unwrap();
        waiting.map(|waiting| waiting.track.title)
    };
    assert_eq!(next(&library).as_deref(), Some("Song 1"));
    assert_eq!(library.match_progress().unwrap(), (0, 3));

    matched(&library, 1, "video000001");
    assert_eq!(next(&library).as_deref(), Some("Song 2"));
    library
        .give_up_matching(&imported(2).sources[0].id)
        .unwrap();

    assert_eq!(next(&library).as_deref(), Some("Song 3"));
    assert_eq!(library.match_progress().unwrap(), (1, 3));
    // The queue holds what can play, and what will be skipped with a word
    // about it, but nothing still waiting.
    let queued = library.spotify_queue(false).unwrap();
    assert_eq!(queued, [Uuid::from_u128(1), Uuid::from_u128(2)]);
    let every = library.spotify_queue(true).unwrap();
    assert_eq!(every, [1, 2, 3].map(Uuid::from_u128));
    matched(&library, 3, "video000003");
    assert_eq!(next(&library), None);
}

#[test]
fn what_spotify_said_of_a_song_is_kept_for_good_also_when_it_had_no_isrc() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lumen.db");
    let library = reopen(&path);
    let import = library.begin_spotify_import().unwrap();
    library
        .store_spotify_page(&[(0, imported(1)), (1, imported(2))], import)
        .unwrap();
    let (one, two) = (
        imported(1).sources[0].id.clone(),
        imported(2).sources[0].id.clone(),
    );
    assert!(library.spotify_lookups_pending().unwrap());
    let with = SpotifyMeta {
        isrc: Some("USUM71703861".to_owned()),
        explicit: true,
    };

    library.keep_spotify_meta(&one, &with).unwrap();
    library
        .keep_spotify_meta(&two, &SpotifyMeta::default())
        .unwrap();
    drop(library);
    let library = reopen(&path);

    assert_eq!(library.spotify_meta(&one).unwrap(), Some(with));
    assert_eq!(
        library.spotify_meta(&two).unwrap(),
        Some(SpotifyMeta::default())
    );
    assert!(!library.spotify_lookups_pending().unwrap());
    let waiting = library.next_to_match().unwrap().unwrap();
    assert_eq!(waiting.track.isrc.as_deref(), Some("USUM71703861"));
}

#[test]
fn a_matched_song_needs_no_lookup() {
    let library = with_imported(1);

    matched(&library, 1, "video000001");

    assert!(!library.spotify_lookups_pending().unwrap());
}

/// Imports a playlist holding these songs, in this order.
fn with_playlist(library: &Library, songs: &[u128]) {
    let import = library.spotify_import().unwrap().unwrap();
    let queued = QueuedPlaylist {
        playlist: SpotifyPlaylist {
            marker: None,
            spotify_id: "list".to_owned(),
            name: "Night shift".to_owned(),
            cover_url: None,
        },
        next_offset: songs.len(),
    };
    let entries: Vec<_> = songs.iter().map(|&n| imported(n)).enumerate().collect();
    library
        .store_spotify_list(&[(0, queued.playlist.clone())], import)
        .unwrap();
    library
        .store_spotify_entries(&queued, &entries, true, import)
        .unwrap();
}

#[test]
fn songs_of_imported_playlists_wait_after_the_liked_ones_and_count_once() {
    let library = with_imported(1);
    // Song 1 is liked too, and song 3 is there twice.
    with_playlist(&library, &[3, 1, 2, 3]);
    let next = |library: &Library| {
        let waiting = library.next_to_match().unwrap();
        waiting.map(|waiting| waiting.track.title)
    };
    assert_eq!(library.match_progress().unwrap(), (0, 3));
    library
        .keep_spotify_meta(&imported(1).sources[0].id, &SpotifyMeta::default())
        .unwrap();
    assert!(library.spotify_lookups_pending().unwrap());

    for (n, title) in [(1, "Song 1"), (3, "Song 3"), (2, "Song 2")] {
        assert_eq!(next(&library).as_deref(), Some(title));
        matched(&library, n, &format!("video{n:06}"));
    }

    assert_eq!(next(&library), None);
    assert_eq!(library.match_progress().unwrap(), (3, 3));
    assert!(!library.spotify_lookups_pending().unwrap());
    // The liked songs' queue holds the liked songs only.
    assert_eq!(library.spotify_queue(false).unwrap(), [Uuid::from_u128(1)]);
}

#[test]
fn a_passed_over_song_waits_again_after_a_new_import() {
    let library = with_imported(2);
    let one = imported(1).sources[0].id.clone();
    assert_eq!(library.count_failed_match(&one).unwrap(), 1);
    assert_eq!(library.count_failed_match(&one).unwrap(), 2);

    library.pass_over_matching(&one).unwrap();
    library
        .give_up_matching(&imported(2).sources[0].id)
        .unwrap();

    assert_eq!(library.next_to_match().unwrap(), None);
    assert!(!library.spotify_lookups_pending().unwrap());
    library.end_spotify_import().unwrap();
    library.begin_spotify_import().unwrap();
    // Only the one that failed: a song nothing matches stays given up.
    let waiting = library.next_to_match().unwrap().unwrap();
    assert_eq!(waiting.spotify_id, one);
    assert_eq!(library.count_failed_match(&one).unwrap(), 1);
    matched(&library, 1, "video000001");
    assert_eq!(library.next_to_match().unwrap(), None);
}

#[test]
fn an_isrc_search_that_missed_is_remembered_after_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lumen.db");
    let library = reopen(&path);
    let import = library.begin_spotify_import().unwrap();
    library
        .store_spotify_page(&[(0, imported(1))], import)
        .unwrap();
    assert!(!library.next_to_match().unwrap().unwrap().isrc_missed);

    library.keep_isrc_miss(&imported(1).sources[0].id).unwrap();
    drop(library);

    let waiting = reopen(&path).next_to_match().unwrap().unwrap();
    assert!(waiting.isrc_missed);
}

fn looked_up(library: &Library, n: u128) {
    library
        .keep_spotify_meta(&imported(n).sources[0].id, &SpotifyMeta::default())
        .unwrap();
}

/// The id of the one playlist in the library.
fn only_playlist(library: &Library) -> String {
    library.playlists_including_hidden().unwrap().remove(0).id
}

/// A library that imported a playlist of these songs and has no liked ones.
fn with_only_a_playlist(songs: &[u128]) -> Library {
    let library = with_imported(0);
    with_playlist(&library, songs);
    library
}

#[test]
fn an_empty_library_has_no_lookup_left() {
    let (library, _) = memory();

    assert!(!library.spotify_lookups_pending().unwrap());
}

#[test]
fn a_liked_song_has_a_lookup_left() {
    let library = with_imported(1);

    assert!(library.spotify_lookups_pending().unwrap());
}

#[test]
fn a_song_only_in_a_playlist_has_a_lookup_left_also_when_the_playlist_is_hidden() {
    let library = with_only_a_playlist(&[1]);
    assert!(library.spotify_lookups_pending().unwrap());

    library
        .set_playlist_hidden(&only_playlist(&library), true)
        .unwrap();

    assert!(library.spotify_lookups_pending().unwrap());
}

#[test]
fn a_looked_up_song_needs_no_other_lookup() {
    let library = with_imported(2);
    looked_up(&library, 1);
    assert!(library.spotify_lookups_pending().unwrap());

    looked_up(&library, 2);

    assert!(!library.spotify_lookups_pending().unwrap());
}

/// Deleting an imported playlist also has updates ignore it.
#[test]
fn a_song_of_an_ignored_playlist_needs_no_lookup() {
    let library = with_only_a_playlist(&[1]);

    library.delete_playlist(&only_playlist(&library)).unwrap();

    assert_eq!(library.ignored_playlists().unwrap().len(), 1);
    assert!(!library.spotify_lookups_pending().unwrap());
}

#[test]
fn a_song_removed_from_its_only_playlist_needs_no_lookup() {
    let library = with_only_a_playlist(&[1]);

    library
        .remove_from_playlist(&only_playlist(&library), 0, Uuid::from_u128(1))
        .unwrap();

    assert!(!library.spotify_lookups_pending().unwrap());
}

/// What the question was before it was asked from the song's side: every waiting
/// place listed, and then the ones looked up taken away.
fn lookups_pending_by_places(conn: &Connection) -> bool {
    let sql = format!(
        "SELECT EXISTS (SELECT 1 {}
            AND s.source_id NOT IN (SELECT source_id FROM spotify_isrc))",
        waiting()
    );
    conn.query_row(&sql, [], |row| row.get(0)).unwrap()
}

/// Every mix of where a song is and what matching has learned of it, one of them
/// at a time left as the only song not yet looked up.
#[test]
fn the_answer_is_the_same_as_from_the_list_of_waiting_places() {
    let library = with_imported(0);
    let import = library.spotify_import().unwrap().unwrap();
    // One song per mix of: liked, in a kept list, in a hidden list, and one of
    // the states below.
    let songs: Vec<u128> = (1..=8 * 6).collect();
    let having = |bit: u128| -> Vec<u128> {
        songs
            .iter()
            .copied()
            .filter(|n| ((n - 1) % 8) & bit != 0)
            .collect()
    };
    let liked: Vec<_> = having(1)
        .iter()
        .map(|&n| (n as usize, imported(n)))
        .collect();
    library.store_spotify_page(&liked, import).unwrap();
    // Songs in no place at all are still in the library.
    for &n in &songs {
        library.keep(&imported(n)).unwrap();
    }
    for (name, bit, hidden) in [("Kept", 2, false), ("Hidden", 4, true)] {
        let list = library.create_playlist(name).unwrap();
        for n in having(bit) {
            library.add_to_playlist(&list.id, &imported(n)).unwrap();
        }
        library.set_playlist_hidden(&list.id, hidden).unwrap();
    }
    // A song of another service, which has no lookup.
    let elsewhere = library.create_playlist("Elsewhere").unwrap();
    library.add_to_playlist(&elsewhere.id, &chosen()).unwrap();
    // Adding a song no import brought kept an empty lookup for it.
    library
        .conn()
        .execute("DELETE FROM spotify_isrc", [])
        .unwrap();
    for &n in &songs {
        let id = &imported(n).sources[0].id;
        match (n - 1) / 8 {
            0 => {}
            1 => matched(&library, n, &format!("video{n:06}")),
            2 => library.give_up_matching(id).unwrap(),
            3 => library.pass_over_matching(id).unwrap(),
            4 => library.keep_isrc_miss(id).unwrap(),
            _ => looked_up(&library, n),
        }
    }

    let both = || {
        let before = lookups_pending_by_places(&library.conn());
        let now = library.spotify_lookups_pending().unwrap();
        assert_eq!(now, before);
        now
    };
    assert!(both());
    let looked_up_before: Vec<u128> = songs.iter().copied().filter(|n| (n - 1) / 8 == 5).collect();
    let mut left = Vec::new();
    for &n in &songs {
        library
            .conn()
            .execute_batch(
                "SAVEPOINT one;
                 INSERT OR IGNORE INTO spotify_isrc (source_id, explicit)
                 SELECT source_id, 0 FROM track_sources WHERE kind = 'spotify';",
            )
            .unwrap();
        assert!(!both());
        if !looked_up_before.contains(&n) {
            library
                .conn()
                .execute(
                    "DELETE FROM spotify_isrc WHERE source_id = ?1",
                    [&imported(n).sources[0].id],
                )
                .unwrap();
        }
        if both() {
            left.push(n);
        }
        library
            .conn()
            .execute_batch("ROLLBACK TO one; RELEASE one;")
            .unwrap();
    }
    // The untouched and the missed ISRC ones, in any place at all.
    let waiting: Vec<u128> = songs
        .iter()
        .copied()
        .filter(|n| matches!((n - 1) / 8, 0 | 4) && (n - 1) % 8 != 0)
        .collect();
    assert_eq!(left, waiting);
}

/// Asked after every looked-up song, so it must stop at the first one left and
/// not list the library first.
#[test]
fn asking_for_a_lookup_costs_the_same_however_large_the_library() {
    let steps = |count: u128, expected: bool| {
        let library = with_imported(count);
        let songs: Vec<u128> = (1..=count).collect();
        with_playlist(&library, &songs);
        if !expected {
            for &n in &songs {
                looked_up(&library, n);
            }
        }
        let conn = library.conn();
        let mut asking = conn.prepare(LOOKUPS_PENDING).unwrap();
        let pending: bool = asking.query_row([], |row| row.get(0)).unwrap();
        assert_eq!(pending, expected);
        asking.get_status(StatementStatus::VmStep)
    };

    let (short, long) = (steps(500, true), steps(1_000, true));
    assert_eq!(short, long, "with songs left");

    let (short, long) = (steps(500, false), steps(1_000, false));
    assert!(
        long < short * 3,
        "none left: {short} steps for 500 songs, {long} for 1,000"
    );
}

/// A library that came from a Spotify import holds Spotify songs only, and its
/// statistics, taken at every open, then say that asking for that kind narrows
/// nothing. Matching leaves the looked-up songs first in import order, which
/// must not be the order they are walked in.
#[test]
fn asking_for_a_lookup_does_not_walk_past_the_songs_already_looked_up() {
    for count in [500_u128, 1_000] {
        let library = with_imported(0);
        let import = library.spotify_import().unwrap().unwrap();
        // Spotify's ids do not rise in the order songs are imported.
        let songs: Vec<_> = (1..=count)
            .map(|n| {
                let mut song = imported(n);
                song.sources[0].id = format!("{:022}", n * 7_919 % 10_007);
                (n as usize, song)
            })
            .collect();
        library.store_spotify_page(&songs, import).unwrap();
        library.conn().execute_batch("ANALYZE").unwrap();

        for done in [songs.len() / 2, songs.len() * 9 / 10] {
            for (_, song) in &songs[..done] {
                library
                    .keep_spotify_meta(&song.sources[0].id, &SpotifyMeta::default())
                    .unwrap();
            }
            let conn = library.conn();
            let mut asking = conn.prepare(LOOKUPS_PENDING).unwrap();
            assert!(asking.query_row([], |row| row.get::<_, bool>(0)).unwrap());
            let steps = asking.get_status(StatementStatus::VmStep);
            assert!(steps < 500, "{steps} steps, {done} of {count} looked up");
        }
    }
}

#[test]
fn an_unknown_song_has_no_match() {
    let (library, _) = memory();

    assert_eq!(library.match_for(&found().from).unwrap(), None);
}
