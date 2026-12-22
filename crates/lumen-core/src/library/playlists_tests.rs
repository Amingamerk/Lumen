use std::time::Duration;

use uuid::Uuid;

use crate::library::testing::{START_MS, library_at, memory, reopen, song};
use crate::library::update::ListedPlaylist;
use crate::library::{EndReason, LibraryError, Listed, SpotifyPlaylist};

#[test]
fn a_playlist_row_says_when_its_song_was_added() {
    let dir = tempfile::tempdir().unwrap();
    let (library, clock) = library_at(&dir.path().join("lumen.db"));
    let playlist = library.create_playlist("Dated").unwrap();
    library.add_to_playlist(&playlist.id, &song(1)).unwrap();
    clock.advance(Duration::from_secs(60));
    library.add_to_playlist(&playlist.id, &song(2)).unwrap();

    let slice = library.playlist_slice(&playlist.id, 0, 10).unwrap();

    let added: Vec<_> = slice.tracks.iter().map(|row| row.added_at).collect();
    assert_eq!(added, [Some(START_MS), Some(START_MS + 60_000)]);
}

#[test]
fn a_playlist_is_covered_by_its_first_song_with_a_picture() {
    let (library, _) = memory();
    let playlist = library.create_playlist("Covers").unwrap();
    assert_eq!(playlist.cover_track, None);
    library.add_to_playlist(&playlist.id, &song(1)).unwrap();
    let mut drawn = song(2);
    drawn.artwork_url = Some("https://i.ytimg.com/vi/b/hq720.jpg".to_owned());
    library.add_to_playlist(&playlist.id, &drawn).unwrap();
    let mut later = song(3);
    later.artwork_url = Some("https://i.ytimg.com/vi/c/hq720.jpg".to_owned());
    library.add_to_playlist(&playlist.id, &later).unwrap();

    let summary = library.playlists().unwrap();

    assert_eq!(summary[0].cover_track, Some(drawn.id));
}

use crate::catalog::{SourceKind, SourceRef, Track};
use crate::library::{Library, SpotifyImport, SpotifyMeta};

fn spotify(name: &str) -> SpotifyPlaylist {
    SpotifyPlaylist {
        marker: None,
        spotify_id: "abc".to_owned(),
        name: name.to_owned(),
        cover_url: None,
    }
}

const FINISHED: SpotifyImport = SpotifyImport {
    run: 1,
    next_offset: 0,
    total: None,
    liked_done: true,
    list_offset: 0,
    list_done: true,
    found: 0,
    finished: true,
};

/// Reads the Spotify playlist "abc" as it is listed now, holding the songs
/// `songs`, the way an update does. Its local id, unless the playlist is
/// ignored and so is not read at all.
fn read_spotify(library: &Library, name: &str, songs: &[u128]) -> Option<String> {
    library
        .queue_spotify_update(&[spotify(name)], FINISHED)
        .unwrap();
    let queued = library.next_spotify_playlist().unwrap()?;
    let songs: Vec<(usize, Track)> = songs.iter().map(|n| song(*n)).enumerate().collect();
    let (_, id) = library
        .store_spotify_entries(&queued, &songs, true, FINISHED)
        .unwrap();
    id
}

fn songs_of(library: &Library, id: &str) -> Vec<String> {
    let slice = library.playlist_slice(id, 0, 50).unwrap();
    slice.tracks.into_iter().map(|row| row.title).collect()
}

#[test]
fn putting_back_a_song_under_another_id_clears_its_removal() {
    let (library, _) = memory();
    let id = read_spotify(&library, "Theirs", &[1, 2]).expect("written");
    assert!(
        library
            .remove_from_playlist(&id, 0, song(1).id)
            .unwrap()
            .is_some()
    );
    let again = Track {
        id: Uuid::from_u128(99),
        ..song(1)
    };

    library.add_to_playlist(&id, &again).unwrap();

    let left: i64 = library
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM removed_playlist_entries WHERE playlist_id = ?1",
            [&id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
}

#[test]
fn renaming_to_the_same_name_does_not_pin_it() {
    let (library, _) = memory();
    let playlist = library.create_playlist("Same").unwrap();

    library.rename_playlist(&playlist.id, " Same ").unwrap();

    let pinned: i64 = library
        .conn()
        .query_row(
            "SELECT locally_renamed FROM playlists WHERE id = ?1",
            [&playlist.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(pinned, 0);
}

#[test]
fn an_imported_playlist_can_be_changed_here() {
    let (library, _) = memory();
    let id = read_spotify(&library, "Theirs", &[1, 2, 3]).expect("written");

    library.rename_playlist(&id, "Mine").unwrap();
    library.add_to_playlist(&id, &song(9)).unwrap();
    assert!(
        library
            .remove_from_playlist(&id, 0, song(1).id)
            .unwrap()
            .is_some()
    );
    assert!(library.move_playlist_entry(&id, 1, 0, song(3).id).unwrap());

    let kept = library.playlist(&id).unwrap();
    assert_eq!((kept.name.as_str(), kept.track_count), ("Mine", 3));
    assert_eq!(songs_of(&library, &id), ["Song 3", "Song 2", "Song 9"]);
}

#[test]
fn an_entry_moves_to_a_new_place_and_the_others_make_room() {
    let (library, _) = memory();
    let playlist = library.create_playlist("Order").unwrap();
    for n in 1..=4 {
        library.add_to_playlist(&playlist.id, &song(n)).unwrap();
    }
    let id = &playlist.id;

    assert!(library.move_playlist_entry(id, 0, 2, song(1).id).unwrap());
    assert_eq!(
        songs_of(&library, id),
        ["Song 2", "Song 3", "Song 1", "Song 4"]
    );
    assert!(library.move_playlist_entry(id, 3, 1, song(4).id).unwrap());
    assert_eq!(
        songs_of(&library, id),
        ["Song 2", "Song 4", "Song 3", "Song 1"]
    );

    // Nothing moves for a stale song, a place that is not there, or no move.
    assert!(!library.move_playlist_entry(id, 0, 1, song(9).id).unwrap());
    assert!(!library.move_playlist_entry(id, 0, 4, song(2).id).unwrap());
    assert!(!library.move_playlist_entry(id, 9, 0, song(2).id).unwrap());
    assert!(!library.move_playlist_entry(id, 1, 1, song(4).id).unwrap());
    assert_eq!(
        songs_of(&library, id),
        ["Song 2", "Song 4", "Song 3", "Song 1"]
    );
}

#[test]
fn an_update_never_removes_songs_and_only_appends_new_ones() {
    let (library, _) = memory();
    let id = read_spotify(&library, "Theirs", &[1, 2, 3]).expect("written");
    library.add_to_playlist(&id, &song(9)).unwrap();
    library.move_playlist_entry(&id, 2, 0, song(3).id).unwrap();

    // Spotify dropped song 1, reordered the rest and has a new song 4.
    read_spotify(&library, "Theirs", &[4, 3, 2]).unwrap();

    assert_eq!(
        songs_of(&library, &id),
        ["Song 3", "Song 1", "Song 2", "Song 9", "Song 4"]
    );
    assert_eq!(library.playlist(&id).unwrap().track_count, 5);
}

#[test]
fn a_song_taken_out_stays_out_until_it_is_added_again() {
    let (library, _) = memory();
    let id = read_spotify(&library, "Theirs", &[1, 2]).expect("written");
    assert!(
        library
            .remove_from_playlist(&id, 0, song(1).id)
            .unwrap()
            .is_some()
    );

    read_spotify(&library, "Theirs", &[1, 2, 3]).unwrap();
    assert_eq!(songs_of(&library, &id), ["Song 2", "Song 3"]);

    library.add_to_playlist(&id, &song(1)).unwrap();
    library.remove_from_playlist(&id, 2, song(1).id).unwrap();
    library.add_to_playlist(&id, &song(1)).unwrap();
    read_spotify(&library, "Theirs", &[1, 2, 3, 4]).unwrap();
    assert_eq!(
        songs_of(&library, &id),
        ["Song 2", "Song 3", "Song 1", "Song 4"]
    );
}

#[test]
fn a_name_the_user_chose_is_kept_by_updates() {
    let (library, _) = memory();
    let id = read_spotify(&library, "Theirs", &[1]).expect("written");
    read_spotify(&library, "Theirs, renamed there", &[1]).unwrap();
    assert_eq!(library.playlist(&id).unwrap().name, "Theirs, renamed there");

    library.rename_playlist(&id, "Mine").unwrap();
    read_spotify(&library, "Renamed again there", &[1, 2]).unwrap();

    assert_eq!(library.playlist(&id).unwrap().name, "Mine");
    // An update that finds the songs unchanged leaves it too.
    let listed = ListedPlaylist {
        service_id: "abc",
        name: "Third name",
        cover_url: Some("https://i.example/c.jpg"),
        marker: Some("m"),
    };
    library.execute_for_test("UPDATE playlists SET marker = 'm' WHERE id = 'spotify-abc'");
    let seen = library
        .see_listed_playlist(SourceKind::Spotify, listed)
        .unwrap();
    assert!(
        matches!(seen, Listed::Refreshed { renamed: false, .. }),
        "{seen:?}"
    );
    assert_eq!(library.playlist(&id).unwrap().name, "Mine");
}

#[test]
fn a_hidden_playlist_leaves_every_list_and_stays_hidden_through_updates() {
    let (library, _) = memory();
    let id = read_spotify(&library, "Theirs", &[1]).expect("written");
    library.create_playlist("Own").unwrap();
    library.mark_playlist_played(&id).unwrap();

    library.set_playlist_hidden(&id, true).unwrap();

    let names = |lists: Vec<super::PlaylistSummary>| -> Vec<String> {
        lists.into_iter().map(|list| list.name).collect()
    };
    assert_eq!(names(library.playlists().unwrap()), ["Own"]);
    assert_eq!(names(library.playlists_for(None, 10).unwrap()), ["Own"]);
    let spotify_only = library
        .playlists_for(Some(SourceKind::Spotify), 10)
        .unwrap();
    assert!(spotify_only.is_empty());
    assert!(library.played_playlists_for(None, 10).unwrap().is_empty());
    assert_eq!(names(library.hidden_playlists().unwrap()), ["Theirs"]);
    assert_eq!(library.playlists_including_hidden().unwrap().len(), 2);

    read_spotify(&library, "Theirs", &[1, 2]).unwrap();
    assert_eq!(names(library.hidden_playlists().unwrap()), ["Theirs"]);
    assert_eq!(library.playlist(&id).unwrap().track_count, 2);

    library.set_playlist_hidden(&id, false).unwrap();
    assert_eq!(library.playlists().unwrap().len(), 2);
    assert!(library.hidden_playlists().unwrap().is_empty());
    assert!(matches!(
        library.set_playlist_hidden("nope", true),
        Err(LibraryError::NoPlaylist { .. })
    ));
}

#[test]
fn deleting_an_imported_playlist_ignores_it_until_it_is_restored() {
    let (library, clock) = memory();
    let id = read_spotify(&library, "Theirs", &[1, 2]).expect("written");
    library.rename_playlist(&id, "Mine").unwrap();
    clock.advance(Duration::from_secs(5));

    library.delete_playlist(&id).unwrap();

    assert!(!library.has_playlist(&id).unwrap());
    let ignored = library.ignored_playlists().unwrap();
    assert_eq!(ignored.len(), 1);
    assert_eq!(
        (ignored[0].kind, ignored[0].remote_id.as_str()),
        (SourceKind::Spotify, "abc")
    );
    assert_eq!(ignored[0].name, "Mine");
    assert_eq!(ignored[0].ignored_at, START_MS + 5_000);

    // No update reads it, queues it or writes it.
    assert_eq!(read_spotify(&library, "Theirs", &[1, 2]), None);
    assert!(!library.has_playlist(&id).unwrap());
    let listed = ListedPlaylist {
        service_id: "abc",
        name: "Theirs",
        cover_url: None,
        marker: None,
    };
    assert!(matches!(
        library
            .see_listed_playlist(SourceKind::Spotify, listed)
            .unwrap(),
        Listed::Unchanged
    ));
    let import = library.begin_spotify_import().unwrap();
    library
        .store_spotify_list(&[(0, spotify("Theirs"))], import)
        .unwrap();
    assert!(library.next_spotify_playlist().unwrap().is_none());

    // Restored, the next update brings it back.
    assert!(
        library
            .unignore_playlist(SourceKind::Spotify, "abc")
            .unwrap()
    );
    assert!(
        !library
            .unignore_playlist(SourceKind::Spotify, "abc")
            .unwrap()
    );
    assert!(library.ignored_playlists().unwrap().is_empty());
    let back = read_spotify(&library, "Theirs", &[1, 2]).expect("written again");
    assert_eq!(back, id);
    assert_eq!(library.playlist(&id).unwrap().name, "Theirs");
}

#[test]
fn deleting_a_playlist_of_your_own_ignores_nothing() {
    let (library, _) = memory();
    let own = library.create_playlist("Own").unwrap();

    library.delete_playlist(&own.id).unwrap();

    assert!(library.ignored_playlists().unwrap().is_empty());
}

#[test]
fn positions_stay_in_order_after_a_removal() {
    let (library, _) = memory();
    let playlist = library.create_playlist("Night shift").unwrap();
    for n in 1..=4 {
        library.add_to_playlist(&playlist.id, &song(n)).unwrap();
    }

    let removed = library
        .remove_from_playlist(&playlist.id, 1, song(2).id)
        .unwrap();

    assert!(removed.is_some());
    let slice = library.playlist_slice(&playlist.id, 0, 10).unwrap();
    let titles: Vec<&str> = slice.tracks.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, ["Song 1", "Song 3", "Song 4"]);
    assert_eq!(slice.total, 3);
    library.add_to_playlist(&playlist.id, &song(5)).unwrap();
    let again = library.playlist_slice(&playlist.id, 2, 10).unwrap();
    let titles: Vec<&str> = again.tracks.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, ["Song 4", "Song 5"]);
}

#[test]
fn a_playlist_counts_its_songs_without_a_length() {
    let (library, _) = memory();
    let playlist = library.create_playlist("Mixed").unwrap();
    let timed = crate::catalog::Track {
        duration_ms: 200_000,
        ..song(1)
    };
    let untimed = crate::catalog::Track {
        duration_ms: 0,
        ..song(2)
    };
    library.add_to_playlist(&playlist.id, &timed).unwrap();
    library.add_to_playlist(&playlist.id, &untimed).unwrap();

    let summary = library.playlist(&playlist.id).unwrap();

    assert_eq!(summary.duration_ms, 200_000);
    assert_eq!(summary.without_length, 1);
    assert_eq!(library.playlists().unwrap()[0].without_length, 1);
}

#[test]
fn the_same_track_added_twice_is_two_entries() {
    let (library, _) = memory();
    let playlist = library.create_playlist("Loop").unwrap();

    assert_eq!(library.add_to_playlist(&playlist.id, &song(1)).unwrap(), 0);
    assert_eq!(library.add_to_playlist(&playlist.id, &song(1)).unwrap(), 1);

    let summary = library.playlist(&playlist.id).unwrap();
    assert_eq!(summary.track_count, 2);
    assert_eq!(summary.duration_ms, 400_000);
    // Taking one out leaves the other.
    assert!(
        library
            .remove_from_playlist(&playlist.id, 0, song(1).id)
            .unwrap()
            .is_some()
    );
    let slice = library.playlist_slice(&playlist.id, 0, 10).unwrap();
    assert_eq!(slice.total, 1);
    assert_eq!(slice.tracks[0].id, song(1).id);
}

#[test]
fn a_stale_removal_changes_nothing() {
    let (library, _) = memory();
    let playlist = library.create_playlist("Mix").unwrap();
    library.add_to_playlist(&playlist.id, &song(1)).unwrap();
    library.add_to_playlist(&playlist.id, &song(2)).unwrap();

    // Position 0 holds song 1, not song 2; and position 5 holds nothing.
    assert!(
        library
            .remove_from_playlist(&playlist.id, 0, song(2).id)
            .unwrap()
            .is_none()
    );
    assert!(
        library
            .remove_from_playlist(&playlist.id, 5, song(2).id)
            .unwrap()
            .is_none()
    );

    assert_eq!(library.playlist(&playlist.id).unwrap().track_count, 2);
}

#[test]
fn playlists_and_their_order_survive_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lumen.db");
    let (library, _) = library_at(&path);
    let first = library.create_playlist("First").unwrap();
    let second = library.create_playlist("Second").unwrap();
    library.add_to_playlist(&second.id, &song(1)).unwrap();
    library.add_to_playlist(&second.id, &song(2)).unwrap();
    library.rename_playlist(&first.id, "  Renamed ").unwrap();
    drop(library);

    let library = reopen(&path);

    let kept = library.playlists().unwrap();
    let names: Vec<(&str, usize)> = kept
        .iter()
        .map(|p| (p.name.as_str(), p.track_count))
        .collect();
    assert_eq!(names, [("Renamed", 0), ("Second", 2)]);
    let slice = library.playlist_slice(&second.id, 0, 10).unwrap();
    assert_eq!(slice.tracks[1].title, "Song 2");
}

#[test]
fn deleting_a_playlist_keeps_tracks_likes_and_history() {
    let (library, _) = memory();
    let playlist = library.create_playlist("Gone soon").unwrap();
    library.add_to_playlist(&playlist.id, &song(1)).unwrap();
    library.like(&song(1)).unwrap();
    let play = library.next_play_id().unwrap();
    library.begin_play(play, &song(1), 1_000).unwrap();
    library
        .end_play(play, std::time::Duration::from_secs(5), EndReason::Finished)
        .unwrap();

    library.delete_playlist(&playlist.id).unwrap();

    assert!(library.playlists().unwrap().is_empty());
    assert!(!library.has_playlist(&playlist.id).unwrap());
    assert_eq!(library.track(song(1).id).unwrap(), Some(song(1)));
    assert_eq!(library.liked_count().unwrap(), 1);
    assert_eq!(library.played_count().unwrap(), 1);
    assert!(matches!(
        library.playlist_slice(&playlist.id, 0, 10),
        Err(LibraryError::NoPlaylist { .. })
    ));
}

#[test]
fn a_playlist_needs_a_name_and_must_exist() {
    let (library, _) = memory();
    let playlist = library.create_playlist("Real").unwrap();

    assert!(matches!(
        library.create_playlist("   "),
        Err(LibraryError::BlankName)
    ));
    assert!(matches!(
        library.rename_playlist(&playlist.id, ""),
        Err(LibraryError::BlankName)
    ));
    assert!(matches!(
        library.add_to_playlist("nope", &song(1)),
        Err(LibraryError::NoPlaylist { .. })
    ));
    assert!(matches!(
        library.delete_playlist("nope"),
        Err(LibraryError::NoPlaylist { .. })
    ));
    assert_eq!(library.playlist(&playlist.id).unwrap().name, "Real");
}

#[test]
fn a_playlist_can_be_made_whole_under_an_id_of_its_own() {
    let (library, _) = memory();
    let tracks: Vec<_> = (1..=3).map(song).collect();

    let made = library
        .create_playlist_with("long-haul", "The long haul", &tracks)
        .unwrap();

    assert_eq!((made.id.as_str(), made.track_count), ("long-haul", 3));
    assert!(library.has_playlist("long-haul").unwrap());
}

#[test]
fn a_playlist_lists_every_track_in_order_repeats_included() {
    let (library, _) = memory();
    let playlist = library.create_playlist("Mix").unwrap();
    for n in [3, 1, 3, 2] {
        library.add_to_playlist(&playlist.id, &song(n)).unwrap();
    }

    let ids = library.playlist_track_ids(&playlist.id).unwrap();

    assert_eq!(ids, [song(3).id, song(1).id, song(3).id, song(2).id]);
    assert!(matches!(
        library.playlist_track_ids("nope"),
        Err(LibraryError::NoPlaylist { .. })
    ));
}

#[test]
fn a_playlist_made_of_songs_holds_them_in_order_as_often_as_given() {
    let (library, _) = memory();
    for n in 1..=3 {
        library.keep(&song(n)).unwrap();
    }
    // 9 is a song the library no longer has.
    let ids = [3, 1, 9, 3, 2].map(Uuid::from_u128);

    let made = library
        .create_playlist_of("  Tonight ", None, &ids)
        .unwrap();

    assert_eq!((made.name.as_str(), made.track_count), ("Tonight", 4));
    assert_eq!(
        songs_of(&library, &made.id),
        ["Song 3", "Song 1", "Song 3", "Song 2"]
    );
    assert_eq!(library.playlists().unwrap(), [made]);
}

#[test]
fn a_song_new_to_the_library_is_kept_and_comes_first() {
    let (library, _) = memory();
    library.keep(&song(2)).unwrap();

    let made = library
        .create_playlist_of("Mix", Some(&song(1)), &[Uuid::from_u128(2)])
        .unwrap();

    assert_eq!(songs_of(&library, &made.id), ["Song 1", "Song 2"]);
}

#[test]
fn every_one_of_a_long_list_of_songs_goes_into_the_playlist() {
    let (library, _) = memory();
    let songs: Vec<_> = (1..=5_000).map(song).collect();
    let ids: Vec<Uuid> = songs.iter().map(|song| song.id).collect();
    library
        .create_playlist_with("source", "Source", &songs)
        .unwrap();

    let made = library.create_playlist_of("Long", None, &ids).unwrap();

    assert_eq!(made.track_count, 5_000);
    let last = library.playlist_slice(&made.id, 4_999, 1).unwrap();
    assert_eq!(last.tracks[0].id, ids[4_999]);
}

#[test]
fn a_playlist_of_songs_needs_a_name_and_a_song() {
    let (library, _) = memory();
    library.keep(&song(1)).unwrap();

    let blank = library.create_playlist_of(" ", None, &[Uuid::from_u128(1)]);
    let empty = library.create_playlist_of("Mix", None, &[Uuid::from_u128(9)]);

    assert!(matches!(blank, Err(LibraryError::BlankName)), "{blank:?}");
    assert!(
        matches!(empty, Err(LibraryError::NothingToSave)),
        "{empty:?}"
    );
    assert_eq!(library.playlists().unwrap(), []);
}

#[test]
fn a_playlist_of_songs_that_fails_leaves_nothing_behind() {
    let (library, _) = memory();
    library.keep(&song(2)).unwrap();
    library
        .conn()
        .execute_batch(
            "CREATE TEMP TRIGGER full BEFORE INSERT ON playlist_entries
             WHEN NEW.position = 1 BEGIN SELECT RAISE(ABORT, 'full'); END",
        )
        .unwrap();

    let failed = library.create_playlist_of("Mix", Some(&song(1)), &[Uuid::from_u128(2)]);

    assert!(failed.is_err());
    assert_eq!(library.playlists().unwrap(), []);
    assert_eq!(library.track(Uuid::from_u128(1)).unwrap(), None);
}

#[test]
fn a_spotify_song_saved_without_an_import_is_not_asked_about() {
    let (library, _) = memory();
    let mut track = song(1);
    track.sources = vec![SourceRef {
        kind: SourceKind::Spotify,
        id: "sp1".to_owned(),
    }];
    library.keep(&track).unwrap();
    assert_eq!(library.spotify_meta("sp1").unwrap(), None);

    library
        .create_playlist_of("Mix", None, &[track.id])
        .unwrap();

    assert_eq!(
        library.spotify_meta("sp1").unwrap(),
        Some(SpotifyMeta::default())
    );
    assert!(!library.spotify_lookups_pending().unwrap());
}

/// How many songs of the playlist are marked as taken out.
fn marks(library: &Library, id: &str) -> i64 {
    library
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM removed_playlist_entries WHERE playlist_id = ?1",
            [id],
            |row| row.get(0),
        )
        .unwrap()
}

/// A playlist of the user's own holding the songs `songs`. Its id.
fn own(library: &Library, songs: &[u128]) -> String {
    let id = library.create_playlist("Mine").unwrap().id;
    for n in songs {
        library.add_to_playlist(&id, &song(*n)).unwrap();
    }
    id
}

fn removed(library: &Library, id: &str, position: usize, n: u128) -> u64 {
    library
        .remove_from_playlist(id, position, song(n).id)
        .unwrap()
        .expect("removed")
}

#[test]
fn undo_puts_an_entry_back_at_its_place_with_its_date() {
    let dir = tempfile::tempdir().unwrap();
    let (library, clock) = library_at(&dir.path().join("lumen.db"));
    let id = own(&library, &[1]);
    clock.advance(Duration::from_secs(60));
    library.add_to_playlist(&id, &song(2)).unwrap();
    clock.advance(Duration::from_secs(60));
    library.add_to_playlist(&id, &song(3)).unwrap();
    let removal = removed(&library, &id, 1, 2);
    clock.advance(Duration::from_secs(60));

    let changed = library.undo_removal(removal).unwrap();

    assert_eq!(changed.as_deref(), Some(id.as_str()));
    assert_eq!(songs_of(&library, &id), ["Song 1", "Song 2", "Song 3"]);
    let slice = library.playlist_slice(&id, 0, 10).unwrap();
    let added: Vec<_> = slice.tracks.iter().map(|row| row.added_at).collect();
    assert_eq!(
        added,
        [START_MS, START_MS + 60_000, START_MS + 120_000].map(Some)
    );
}

#[test]
fn undo_clears_the_mark_its_removal_set() {
    let (library, _) = memory();
    let id = read_spotify(&library, "Theirs", &[1, 2]).expect("written");
    let removal = removed(&library, &id, 0, 1);
    assert_eq!(marks(&library, &id), 1);

    library.undo_removal(removal).unwrap();

    assert_eq!(marks(&library, &id), 0);
    assert_eq!(songs_of(&library, &id), ["Song 1", "Song 2"]);
}

#[test]
fn undo_keeps_a_mark_its_removal_did_not_set() {
    let (library, _) = memory();
    let id = read_spotify(&library, "Theirs", &[1, 2]).expect("written");
    library
        .conn()
        .execute(
            "INSERT INTO removed_playlist_entries (playlist_id, track_id) VALUES (?1, ?2)",
            [&id, &song(1).id.to_string()],
        )
        .unwrap();
    let removal = removed(&library, &id, 0, 1);

    library.undo_removal(removal).unwrap();

    assert_eq!(marks(&library, &id), 1);
}

#[test]
fn undo_puts_the_song_at_the_nearest_place_that_exists() {
    let (library, _) = memory();
    let id = own(&library, &[1, 2, 3]);
    let removal = removed(&library, &id, 2, 3);
    // The playlist got shorter since.
    library
        .conn()
        .execute(
            "DELETE FROM playlist_entries WHERE playlist_id = ?1 AND position > 0",
            [&id],
        )
        .unwrap();

    library.undo_removal(removal).unwrap();

    assert_eq!(songs_of(&library, &id), ["Song 1", "Song 3"]);
    assert!(library.move_playlist_entry(&id, 1, 0, song(3).id).unwrap());
}

#[test]
fn undo_moves_no_other_song_past_another() {
    let (library, _) = memory();
    let id = own(&library, &[1, 2, 3]);
    let removal = removed(&library, &id, 0, 1);
    assert!(library.move_playlist_entry(&id, 1, 0, song(3).id).unwrap());
    library.add_to_playlist(&id, &song(4)).unwrap();

    library.undo_removal(removal).unwrap();

    assert_eq!(
        songs_of(&library, &id),
        ["Song 1", "Song 3", "Song 2", "Song 4"]
    );
}

#[test]
fn only_the_latest_removal_is_undone_and_only_once() {
    let (library, _) = memory();
    let id = own(&library, &[1, 2, 3]);
    let older = removed(&library, &id, 0, 1);
    let newer = removed(&library, &id, 0, 2);
    // The list has moved on: nothing is removed, and there is nothing new to undo.
    assert_eq!(
        library.remove_from_playlist(&id, 9, song(3).id).unwrap(),
        None
    );

    assert_eq!(library.undo_removal(older).unwrap(), None);
    assert!(library.undo_removal(newer).unwrap().is_some());
    assert_eq!(library.undo_removal(newer).unwrap(), None);
    assert_eq!(songs_of(&library, &id), ["Song 2", "Song 3"]);
}

#[test]
fn undo_says_the_playlist_is_gone() {
    let (library, _) = memory();
    let id = own(&library, &[1]);
    let removal = removed(&library, &id, 0, 1);
    library.delete_playlist(&id).unwrap();

    let refused = library.undo_removal(removal);

    assert!(matches!(refused, Err(LibraryError::UndoNoPlaylist)));
}

#[test]
fn undo_says_the_song_is_no_longer_known() {
    let (library, _) = memory();
    let id = own(&library, &[1, 2]);
    let removal = removed(&library, &id, 0, 1);
    let gone = song(1).id.to_string();
    library
        .conn()
        .execute_batch(&format!(
            "DELETE FROM track_sources WHERE track_id = '{gone}';
             DELETE FROM tracks WHERE id = '{gone}';"
        ))
        .unwrap();

    let refused = library.undo_removal(removal);

    assert!(matches!(refused, Err(LibraryError::UndoNoSong)));
    assert_eq!(songs_of(&library, &id), ["Song 2"]);
}

/// The song `n` under a title, artists and album of its own.
fn named(n: u128, title: &str, artists: &[&str], album: Option<&str>) -> Track {
    Track {
        title: title.to_owned(),
        artists: artists.iter().map(|name| (*name).to_owned()).collect(),
        album: album.map(str::to_owned),
        ..song(n)
    }
}

/// A playlist holding `songs`, and its id.
fn playlist_of(library: &Library, songs: &[Track]) -> String {
    let id = library.create_playlist("Find").unwrap().id;
    for song in songs {
        library.add_to_playlist(&id, song).unwrap();
    }
    id
}

/// The places and titles of what `text` finds in the playlist.
fn found(library: &Library, id: &str, text: &str) -> Vec<(usize, String)> {
    let slice = library.find_in_playlist(id, text, 0, 50).unwrap();
    assert_eq!(slice.total, slice.tracks.len());
    slice
        .tracks
        .into_iter()
        .map(|found| (found.position, found.row.title))
        .collect()
}

fn mixed_songs() -> Vec<Track> {
    vec![
        named(1, "Blåbærsyltetøj", &["Søren Åe"], Some("Café Noir")),
        named(2, "Night Drive", &["Mira Sol", "ÆRØ"], None),
        named(3, "Morning", &["Juno Park"], Some("Low Tide")),
    ]
}

#[test]
fn a_song_is_found_by_its_title_artist_or_album_in_any_case() {
    let (library, _) = memory();
    let id = playlist_of(&library, &mixed_songs());

    for text in [
        "BLÅBÆR",
        "syltetØj",
        "søren åe",
        "SØREN",
        "café",
        "CAFÉ NOIR",
    ] {
        assert_eq!(
            found(&library, &id, text),
            [(0, "Blåbærsyltetøj".to_owned())],
            "{text}"
        );
    }
    // The second artist counts too.
    assert_eq!(found(&library, &id, "ærø"), [(1, "Night Drive".to_owned())]);
    assert_eq!(found(&library, &id, "low t"), [(2, "Morning".to_owned())]);
}

#[test]
fn several_words_may_stand_in_any_order_and_in_any_of_the_fields() {
    let (library, _) = memory();
    let id = playlist_of(&library, &mixed_songs());

    assert_eq!(
        found(&library, &id, "tide  juno"),
        [(2, "Morning".to_owned())]
    );
    assert_eq!(
        found(&library, &id, " drive night "),
        [(1, "Night Drive".to_owned())]
    );
    // Every word has to be there.
    assert_eq!(found(&library, &id, "night juno"), []);
}

#[test]
fn signs_that_mean_something_to_sql_are_ordinary_characters() {
    let (library, _) = memory();
    let id = playlist_of(
        &library,
        &[
            named(1, "100% Pure", &["a_b"], None),
            named(2, "1000 Pure", &["axb"], None),
            named(3, "Say \"Yes\"", &["O'Neil"], Some("Back\\slash")),
        ],
    );

    assert_eq!(found(&library, &id, "0%"), [(0, "100% Pure".to_owned())]);
    assert_eq!(found(&library, &id, "a_b"), [(0, "100% Pure".to_owned())]);
    for text in ["\"yes\"", "o'neil", "back\\slash"] {
        assert_eq!(
            found(&library, &id, text),
            [(2, "Say \"Yes\"".to_owned())],
            "{text}"
        );
    }
}

#[test]
fn a_song_that_is_in_the_playlist_twice_is_found_at_both_places() {
    let (library, clock) = library_at(&tempfile::tempdir().unwrap().keep().join("lumen.db"));
    let id = library.create_playlist("Twice").unwrap().id;
    for n in [1, 2, 1] {
        library.add_to_playlist(&id, &song(n)).unwrap();
        clock.advance(Duration::from_secs(60));
    }

    let slice = library.find_in_playlist(&id, "song 1", 0, 50).unwrap();

    let places: Vec<_> = slice
        .tracks
        .iter()
        .map(|found| (found.position, found.row.added_at))
        .collect();
    assert_eq!(places, [(0, Some(START_MS)), (2, Some(START_MS + 120_000))]);
}

#[test]
fn songs_found_come_a_slice_at_a_time() {
    let (library, _) = memory();
    let songs: Vec<Track> = (1..=12).map(song).collect();
    let id = playlist_of(&library, &songs);

    // "Song 1", "Song 10", "Song 11" and "Song 12".
    let slice = library.find_in_playlist(&id, "g 1", 1, 2).unwrap();

    assert_eq!((slice.total, slice.offset), (4, 1));
    let places: Vec<_> = slice.tracks.iter().map(|found| found.position).collect();
    assert_eq!(places, [9, 10]);
}

#[test]
fn a_search_in_a_playlist_that_is_gone_is_refused() {
    let (library, _) = memory();

    let error = library.find_in_playlist("gone", "a", 0, 50).unwrap_err();

    assert!(matches!(error, LibraryError::NoPlaylist { .. }));
}
