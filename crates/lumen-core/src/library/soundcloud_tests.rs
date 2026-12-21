use super::*;
use crate::catalog::SourceRef;
use crate::library::testing::{library_at, mark_soundcloud, memory, reopen, song};
use crate::library::{Match, MatchScores};

fn liked(n: u128) -> SoundcloudSong {
    let track = Track {
        sources: vec![SourceRef {
            kind: SourceKind::SoundCloud,
            id: n.to_string(),
        }],
        ..song(n)
    };
    SoundcloudSong {
        track,
        playability: Playability::Whole,
    }
}

fn mix(id: &str) -> SoundcloudPlaylist {
    SoundcloudPlaylist {
        marker: None,
        soundcloud_id: id.to_owned(),
        name: format!("Mix {id}"),
        cover_url: None,
    }
}

fn titles(library: &Library, playlist: &str) -> Vec<String> {
    let slice = library.playlist_slice(playlist, 0, 100).unwrap();
    slice.tracks.into_iter().map(|row| row.title).collect()
}

fn likes(library: &Library) -> Vec<String> {
    let slice = library.soundcloud_slice(0, 100).unwrap();
    slice.tracks.into_iter().map(|row| row.title).collect()
}

fn page(library: &Library, ids: &[u128], import: &SoundcloudImport, last: bool) {
    let songs: Vec<_> = ids
        .iter()
        .enumerate()
        .map(|(place, id)| (import.read + place, liked(*id)))
        .collect();
    let after = SoundcloudImport {
        next_page: (!last).then(|| "next".to_owned()),
        pages: import.pages + 1,
        read: import.read + ids.len(),
        liked_done: last,
        ..import.clone()
    };
    library.store_soundcloud_likes(&songs, &after).unwrap();
}

fn import(library: &Library) -> SoundcloudImport {
    library.soundcloud_import().unwrap().expect("an import")
}

#[test]
fn two_pages_of_likes_keep_their_order_and_survive_reopening() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lumen.db");
    let (library, _) = library_at(&path);
    let first = library.begin_soundcloud_import(7).unwrap();
    page(&library, &[3, 1], &first, false);
    drop(library);

    let library = reopen(&path);
    let resumed = library.begin_soundcloud_import(7).unwrap();
    assert_eq!(resumed.next_page.as_deref(), Some("next"));
    assert_eq!((resumed.read, resumed.run), (2, first.run));
    page(&library, &[4, 2], &resumed, true);

    assert_eq!(likes(&library), ["Song 3", "Song 1", "Song 4", "Song 2"]);
    assert_eq!(
        library.soundcloud_list().unwrap(),
        [3, 1, 4, 2].map(|n| song(n).id)
    );
    let slice = library.soundcloud_slice(1, 2).unwrap();
    assert_eq!((slice.total, slice.offset, slice.tracks.len()), (4, 1, 2));
    // Liked songs are the user's own: an import leaves them alone.
    assert_eq!(library.liked_count().unwrap(), 0);
}

#[test]
fn a_new_import_adds_nothing_twice_and_leads_with_its_own_order() {
    let (library, _) = memory();
    let first = library.begin_soundcloud_import(7).unwrap();
    page(&library, &[1, 2], &first, true);
    library.end_soundcloud_import().unwrap();

    let second = library.begin_soundcloud_import(7).unwrap();
    assert!(second.run > first.run);
    assert_eq!((second.read, second.next_page.clone()), (0, None));
    page(&library, &[5, 1], &second, true);

    assert_eq!(likes(&library), ["Song 5", "Song 1", "Song 2"]);
    assert_eq!(library.soundcloud_count().unwrap(), 3);
}

#[test]
fn another_account_starts_from_the_beginning() {
    let (library, _) = memory();
    let first = library.begin_soundcloud_import(7).unwrap();
    page(&library, &[1], &first, false);
    library
        .store_soundcloud_list(&[(0, mix("9"))], &import(&library))
        .unwrap();

    let other = library.begin_soundcloud_import(8).unwrap();

    assert!(other.run > first.run);
    assert_eq!((other.read, other.next_page, other.user_id), (0, None, 8));
    assert_eq!(library.soundcloud_queued().unwrap(), 0);
}

#[test]
fn a_playlist_is_written_once_all_its_songs_are_read_and_is_read_only() {
    let (library, _) = memory();
    let started = library.begin_soundcloud_import(7).unwrap();
    let listed = SoundcloudImport {
        liked_done: true,
        list_done: true,
        ..started
    };
    let stored = library
        .store_soundcloud_list(&[(0, mix("9"))], &listed)
        .unwrap();
    assert_eq!((stored.found, stored.finished), (1, false));
    let queued = library.next_soundcloud_playlist().unwrap().unwrap();
    assert!(!queued.opened);

    let ids = ["1", "2", "3", "1"].map(str::to_owned);
    let (_, wrote) = library
        .open_soundcloud_playlist("9", &ids, &[liked(1)], &stored)
        .unwrap();
    assert_eq!(wrote, None);
    assert!(library.next_soundcloud_playlist().unwrap().unwrap().opened);
    let missing = library.missing_soundcloud_songs("9", 50).unwrap();
    assert_eq!(missing, ["2", "3"]);
    assert!(library.playlists().unwrap().is_empty());

    // Song 2 is gone from SoundCloud: it is left out.
    let (stored, wrote) = library
        .fill_soundcloud_playlist("9", &missing, &[liked(3)], &missing[..1], &stored)
        .unwrap();

    let wrote = wrote.expect("written");
    assert!(stored.finished);
    assert_eq!(titles(&library, &wrote), ["Song 1", "Song 3", "Song 1"]);
    let summary = library.playlist(&wrote).unwrap();
    assert_eq!(summary.imported_from, Some(SourceKind::SoundCloud));
    // It is the user's to change here, like any playlist.
    library.rename_playlist(&wrote, "Mine").unwrap();
    library.add_to_playlist(&wrote, &song(2)).unwrap();
    assert_eq!(library.playlist(&wrote).unwrap().name, "Mine");
    assert_eq!(library.playlist(&wrote).unwrap().track_count, 4);
}

#[test]
fn a_new_import_writes_a_playlist_again_in_place_without_asking_for_known_songs() {
    let (library, _) = memory();
    let read = |ids: &[&str], songs: &[SoundcloudSong]| {
        let started = library.begin_soundcloud_import(7).unwrap();
        let listed = SoundcloudImport {
            liked_done: true,
            list_done: true,
            ..started
        };
        let stored = library
            .store_soundcloud_list(&[(0, mix("9"))], &listed)
            .unwrap();
        let ids: Vec<_> = ids.iter().map(|id| (*id).to_owned()).collect();
        let (_, wrote) = library
            .open_soundcloud_playlist("9", &ids, songs, &stored)
            .unwrap();
        wrote.expect("written")
    };
    let first = read(&["1", "2"], &[liked(1), liked(2)]);

    let again = read(&["2", "1"], &[]);

    assert_eq!(first, again);
    // The songs it holds stay as they are; only new ones would be added.
    assert_eq!(titles(&library, &again), ["Song 1", "Song 2"]);
    assert_eq!(library.playlists().unwrap().len(), 1);
}

/// A Spotify song that plays from the SoundCloud song `n`, and that match.
fn matched(library: &Library, n: u128) -> (Track, Match) {
    let from = SourceRef {
        kind: SourceKind::Spotify,
        id: "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
    };
    let track = Track {
        sources: vec![from.clone()],
        ..song(100)
    };
    library.keep(&track).unwrap();
    let found = Match {
        from,
        to: liked(n).track.sources[0].clone(),
        scores: MatchScores {
            artist: 100.0,
            title: 100.0,
            duration: 100.0,
            overall: 100.0,
        },
    };
    (track, found)
}

#[test]
fn a_cleared_mark_frees_the_song_and_what_is_matched_to_it() {
    let (library, _) = memory();
    let barred = mark_soundcloud(&library, 1);
    let other = mark_soundcloud(&library, 2);
    let (spotify, found) = matched(&library, 1);
    library.keep_match(&found).unwrap();
    let why = |track: &Track| {
        let kept = library.track(track.id).unwrap().unwrap();
        library.unplayable(&kept).unwrap()
    };
    assert_eq!(why(&spotify), Some(Unplayable::Preview));

    library.clear_soundcloud_marks(&["1".to_owned()]).unwrap();

    assert_eq!(why(&barred), None);
    assert_eq!(why(&spotify), None);
    assert_eq!(why(&other), Some(Unplayable::Preview));
}

#[test]
fn a_search_hit_kept_as_a_match_is_no_longer_marked() {
    let (library, _) = memory();
    let hit = mark_soundcloud(&library, 1);
    let (_, found) = matched(&library, 1);

    library.keep_soundcloud_match(&found, &hit).unwrap();

    assert_eq!(library.unplayable(&hit).unwrap(), None);
}

#[test]
fn a_song_asked_for_is_not_asked_for_again_in_the_same_run() {
    let (library, _) = memory();
    let listed = |library: &Library| {
        let started = library.begin_soundcloud_import(7).unwrap();
        let listed = SoundcloudImport {
            liked_done: true,
            list_done: true,
            ..started
        };
        library
            .store_soundcloud_list(&[(0, mix("9")), (1, mix("10"))], &listed)
            .unwrap()
    };
    let ids = |ids: &[&str]| -> Vec<String> { ids.iter().map(|id| (*id).to_owned()).collect() };
    let stored = listed(&library);
    let first = ids(&["1", "2"]);
    library
        .open_soundcloud_playlist("9", &first, &[], &stored)
        .unwrap();
    // Song 1 cannot be played, and song 2 is gone and was never known.
    let barred = SoundcloudSong {
        playability: Playability::No(Unplayable::Blocked),
        ..liked(1)
    };
    library
        .fill_soundcloud_playlist("9", &first, &[barred], &first[1..], &stored)
        .unwrap();

    let (stored, wrote) = library
        .open_soundcloud_playlist("10", &ids(&["2", "1", "3"]), &[], &stored)
        .unwrap();

    assert_eq!(wrote, None);
    let missing = library.missing_soundcloud_songs("10", 50).unwrap();
    assert_eq!(missing, ["3"]);
    let (_, wrote) = library
        .fill_soundcloud_playlist("10", &missing, &[liked(3)], &[], &stored)
        .unwrap();
    let wrote = wrote.expect("written");
    assert_eq!(titles(&library, &wrote), ["Song 1", "Song 3"]);

    // The next import asks about them afresh.
    library.end_soundcloud_import().unwrap();
    let stored = listed(&library);
    library
        .open_soundcloud_playlist("9", &first, &[], &stored)
        .unwrap();
    let missing = library.missing_soundcloud_songs("9", 50).unwrap();
    assert_eq!(missing, first);
}

#[test]
fn a_dropped_or_cancelled_playlist_leaves_the_local_copy() {
    let (library, _) = memory();
    let started = library.begin_soundcloud_import(7).unwrap();
    let listed = SoundcloudImport {
        liked_done: true,
        list_done: true,
        ..started
    };
    let stored = library
        .store_soundcloud_list(&[(0, mix("9")), (1, mix("10"))], &listed)
        .unwrap();
    assert_eq!(library.fail_soundcloud_playlist("9").unwrap(), 1);
    assert_eq!(library.fail_soundcloud_playlist("9").unwrap(), 2);

    let stored = library.drop_soundcloud_playlist("9", &stored).unwrap();
    assert_eq!(library.soundcloud_queued().unwrap(), 1);
    assert!(!stored.finished);
    library.end_soundcloud_import().unwrap();

    assert!(import(&library).finished);
    assert_eq!(library.soundcloud_queued().unwrap(), 0);
}
