use uuid::Uuid;

use super::super::testing::{memory, reopen, song};
use super::*;
use crate::catalog::{SourceKind, SourceRef};
use crate::matching::{WEIGHTS, measure, review_limits};
use crate::sources::youtube::SongHit;

/// Song `n` as the import stores it, 200 s long.
fn imported(n: u128) -> Track {
    Track {
        sources: vec![SourceRef {
            kind: SourceKind::Spotify,
            id: format!("spotify{n:015}"),
        }],
        ..song(n)
    }
}

fn import(library: &Library, count: u128) {
    let import = library.begin_spotify_import().unwrap();
    let songs: Vec<_> = (1..=count).map(|n| (n as usize, imported(n))).collect();
    library.store_spotify_page(&songs, import).unwrap();
}

fn with_imported(count: u128) -> Library {
    let (library, _) = memory();
    import(&library, count);
    library
}

/// A YouTube Music song under `video`, `off_ms` longer than the imported one.
fn item(n: u128, video: &str, off_ms: u32) -> Track {
    Track {
        id: Uuid::from_u128(1_000 + n),
        title: format!("Candidate {n}"),
        duration_ms: 200_000 + off_ms,
        sources: vec![SourceRef {
            kind: SourceKind::YouTube,
            id: video.to_owned(),
        }],
        ..song(n)
    }
}

/// Matching places song `n` on a song of the same name, `off_ms` longer.
fn matched(library: &Library, n: u128, video: &str, off_ms: u32) {
    let hit = SongHit {
        track: Track {
            title: format!("Song {n}"),
            ..item(n, video, off_ms)
        },
        explicit: false,
        plays: None,
        verified: true,
    };
    let found = Match {
        from: imported(n).sources.remove(0),
        to: hit.track.sources[0].clone(),
        scores: measure(&WEIGHTS, &imported(n), None, &hit),
    };
    library.keep_found(&found, &item(n, video, off_ms)).unwrap();
}

fn listed(library: &Library) -> Vec<(String, bool, Option<String>)> {
    let slice = library
        .review_slice(review_limits(&WEIGHTS), 0, 100)
        .unwrap();
    assert_eq!(slice.total, slice.tracks.len());
    slice
        .tracks
        .into_iter()
        .map(|row| {
            let video = row.candidate.map(|candidate| candidate.video);
            (row.track.title, row.track.unmatched, video)
        })
        .collect()
}

fn plays(library: &Library, n: u128) -> Vec<String> {
    let track = library.track(Uuid::from_u128(n)).unwrap().unwrap();
    let youtube = track.sources.into_iter();
    youtube
        .filter(|source| source.kind == SourceKind::YouTube)
        .map(|source| source.id)
        .collect()
}

#[test]
fn a_match_4_s_off_is_listed_and_one_2_s_off_is_not() {
    let library = with_imported(3);
    matched(&library, 1, "video000001", 2_000);
    matched(&library, 2, "video000002", 4_000);
    matched(&library, 3, "video000003", 3_000);

    assert_eq!(
        listed(&library),
        [("Song 2".to_owned(), false, Some("video000002".to_owned()))]
    );
    let slice = library
        .review_slice(review_limits(&WEIGHTS), 0, 10)
        .unwrap();
    let candidate = slice.tracks[0].candidate.clone().unwrap();
    assert_eq!(
        (candidate.title.as_str(), candidate.duration_ms),
        ("Candidate 2", 204_000)
    );
}

#[test]
fn a_match_below_the_confidence_threshold_is_listed() {
    let library = with_imported(1);
    let found = Match {
        from: imported(1).sources.remove(0),
        to: item(1, "video000001", 0).sources.remove(0),
        scores: MatchScores {
            artist: 75.0,
            title: 75.0,
            duration: 100.0,
            overall: 75.0,
        },
    };

    library
        .keep_found(&found, &item(1, "video000001", 0))
        .unwrap();

    assert_eq!(listed(&library).len(), 1);
}

#[test]
fn songs_without_a_match_are_listed_after_the_doubtful_ones() {
    let library = with_imported(3);
    library
        .give_up_matching(&imported(1).sources[0].id)
        .unwrap();
    matched(&library, 2, "video000002", 10_000);

    // Song 3 still waits for its turn.
    assert_eq!(
        listed(&library),
        [
            ("Song 2".to_owned(), false, Some("video000002".to_owned())),
            ("Song 1".to_owned(), true, None),
        ]
    );
    let page = library.review_slice(review_limits(&WEIGHTS), 1, 1).unwrap();
    assert_eq!((page.total, page.offset, page.tracks.len()), (2, 1, 1));
}

#[test]
fn an_accepted_match_leaves_the_list_for_good() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lumen.db");
    let library = reopen(&path);
    import(&library, 1);
    matched(&library, 1, "video000001", 10_000);

    library
        .accept_match(Uuid::from_u128(1), &youtube("video000001"))
        .unwrap();
    matched(&library, 1, "video000009", 10_000);
    drop(library);
    let library = reopen(&path);

    assert_eq!(listed(&library), []);
    assert_eq!(plays(&library, 1), ["video000001"]);
}

#[test]
fn a_replaced_match_wins_over_matching_and_survives_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lumen.db");
    let library = reopen(&path);
    import(&library, 2);
    matched(&library, 1, "video000001", 10_000);
    library
        .give_up_matching(&imported(2).sources[0].id)
        .unwrap();

    for (n, video) in [(1, "chosen00001"), (2, "chosen00002")] {
        library
            .correct_match(Uuid::from_u128(n), &item(n, video, 30_000))
            .unwrap();
    }
    matched(&library, 1, "video000009", 0);
    library
        .keep_match(&Match {
            from: imported(2).sources.remove(0),
            to: item(2, "video000008", 0).sources.remove(0),
            scores: MatchScores {
                artist: 100.0,
                title: 100.0,
                duration: 100.0,
                overall: 100.0,
            },
        })
        .unwrap();
    drop(library);
    let library = reopen(&path);

    assert_eq!(listed(&library), []);
    assert_eq!(plays(&library, 1), ["chosen00001"]);
    assert_eq!(plays(&library, 2), ["chosen00002"]);
    assert_eq!(library.match_progress().unwrap(), (2, 2));
}

#[test]
fn correcting_a_song_the_library_does_not_hold_is_refused() {
    let library = with_imported(1);

    let refused = library.correct_match(Uuid::from_u128(9), &item(9, "chosen00009", 0));

    assert!(matches!(refused, Err(LibraryError::NotImported)));
}

#[test]
fn a_replaced_match_is_not_undone_by_the_old_video_coming_back() {
    let library = with_imported(1);
    matched(&library, 1, "video000001", 10_000);
    // What the player holds while the old video is current.
    let playing = library.track(Uuid::from_u128(1)).unwrap().unwrap();
    let held = Track {
        sources: vec![playing.sources.last().unwrap().clone()],
        ..playing
    };
    library
        .correct_match(held.id, &item(1, "chosen00001", 0))
        .unwrap();

    assert_eq!(library.keep(&held).unwrap(), held.id);
    library.like(&held).unwrap();
    library.begin_play(1, &held, 1_000).unwrap();

    assert_eq!(plays(&library, 1), ["chosen00001"]);
}

#[test]
fn accepting_takes_the_shown_video_only() {
    let library = with_imported(1);
    let two = SourceRef {
        kind: SourceKind::Spotify,
        id: "second".to_owned(),
    };
    let both = Track {
        sources: vec![imported(1).sources.remove(0), two.clone()],
        ..imported(1)
    };
    library.keep(&both).unwrap();
    matched(&library, 1, "video000001", 10_000);
    let other = Match {
        from: two,
        to: item(1, "video000002", 0).sources.remove(0),
        scores: MatchScores {
            artist: 75.0,
            title: 75.0,
            duration: 100.0,
            overall: 75.0,
        },
    };
    library
        .keep_found(&other, &item(1, "video000002", 0))
        .unwrap();

    library
        .accept_match(Uuid::from_u128(1), &youtube("video000001"))
        .unwrap();

    assert_eq!(
        listed(&library),
        [("Song 1".to_owned(), false, Some("video000002".to_owned()))]
    );
    let gone = library.accept_match(Uuid::from_u128(1), &youtube("video000009"));
    assert!(matches!(gone, Err(LibraryError::NotImported)));
}

#[test]
fn only_a_song_without_a_match_or_a_verdict_is_waiting() {
    let library = with_imported(3);
    matched(&library, 1, "video000001", 0);
    library
        .give_up_matching(&imported(2).sources[0].id)
        .unwrap();

    let waits = |n| library.spotify_waiting(Uuid::from_u128(n)).unwrap();

    assert_eq!((waits(1), waits(2), waits(3)), (false, false, true));
}

#[test]
fn a_correction_wins_over_a_soundcloud_match_found_later() {
    let library = with_imported(1);
    let id = Uuid::from_u128(1);
    library.correct_match(id, &item(1, "chosen", 0)).unwrap();
    let from = imported(1).sources.remove(0);
    let found = Match {
        from,
        to: SourceRef {
            kind: SourceKind::SoundCloud,
            id: "42".to_owned(),
        },
        scores: MatchScores {
            artist: 100.0,
            title: 100.0,
            duration: 100.0,
            overall: 100.0,
        },
    };

    library
        .keep_soundcloud_match(&found, &item(1, "x", 0))
        .unwrap();

    assert_eq!(plays(&library, 1), ["chosen"]);
}

#[test]
fn a_listed_soundcloud_match_can_be_played_and_accepted() {
    let library = with_imported(1);
    let id = Uuid::from_u128(1);
    let to = SourceRef {
        kind: SourceKind::SoundCloud,
        id: "42".to_owned(),
    };
    let found = Match {
        from: imported(1).sources.remove(0),
        to: to.clone(),
        scores: MatchScores {
            artist: 100.0,
            title: 100.0,
            duration: 60.0,
            overall: 100.0,
        },
    };
    library.keep_match(&found).unwrap();

    let slice = library
        .review_slice(review_limits(&WEIGHTS), 0, 10)
        .unwrap();
    let candidate = slice.tracks[0].candidate.clone().unwrap();
    assert_eq!(candidate.source, SourceKind::SoundCloud);
    assert_eq!(library.match_ref(id, "42").unwrap(), Some(to.clone()));
    library.accept_match(id, &to).unwrap();
    assert!(listed(&library).is_empty());
}

#[test]
fn a_failed_soundcloud_search_for_a_song_corrected_meanwhile_is_finished() {
    let library = with_imported(1);
    let spotify_id = imported(1).sources.remove(0).id;
    library.give_up_matching(&spotify_id).unwrap();
    library
        .correct_match(Uuid::from_u128(1), &item(1, "chosen", 0))
        .unwrap();

    let tries = library.count_failed_soundcloud(&spotify_id).unwrap();

    assert!(tries >= 3, "{tries}");
}

#[test]
fn keeping_spotify_drops_a_doubtful_match_and_leaves_the_song_to_spotify_for_good() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lumen.db");
    let library = reopen(&path);
    import(&library, 1);
    matched(&library, 1, "video000001", 10_000);
    let id = Uuid::from_u128(1);

    library.keep_spotify(id).unwrap();
    drop(library);
    let library = reopen(&path);

    assert_eq!(listed(&library), []);
    assert_eq!(
        library.track(id).unwrap().unwrap().sources,
        imported(1).sources
    );
    assert!(!library.spotify_waiting(id).unwrap());
    assert_eq!(library.next_to_match().unwrap(), None);
    assert_eq!(library.song_to_match(id).unwrap(), None);
    // It has no match, and none is on the way.
    assert_eq!(library.match_progress().unwrap(), (0, 1));
}

#[test]
fn keeping_spotify_drops_a_doubtful_soundcloud_match() {
    let library = with_imported(1);
    let found = Match {
        from: imported(1).sources.remove(0),
        to: SourceRef {
            kind: SourceKind::SoundCloud,
            id: "42".to_owned(),
        },
        scores: MatchScores {
            artist: 100.0,
            title: 100.0,
            duration: 60.0,
            overall: 100.0,
        },
    };
    library.keep_match(&found).unwrap();
    let id = Uuid::from_u128(1);

    library.keep_spotify(id).unwrap();

    assert_eq!(listed(&library), []);
    assert_eq!(
        library.track(id).unwrap().unwrap().sources,
        imported(1).sources
    );
}

#[test]
fn keeping_spotify_takes_a_song_without_a_match_off_the_list_and_both_searches() {
    let library = with_imported(2);
    let one = imported(1).sources[0].id.clone();
    library.give_up_matching(&one).unwrap();

    library.keep_spotify(Uuid::from_u128(1)).unwrap();

    assert_eq!(listed(&library), []);
    assert!(!library.spotify_given_up(&one));
    assert!(!library.spotify_waiting(Uuid::from_u128(1)).unwrap());
    assert_eq!(library.next_soundcloud_search().unwrap(), None);
    // Only the other song still waits for its turn.
    let next = library.next_to_match().unwrap().unwrap();
    assert_eq!(next.track.id, Uuid::from_u128(2));
}

#[test]
fn matching_cannot_overwrite_a_song_kept_on_spotify() {
    let library = with_imported(1);
    let id = Uuid::from_u128(1);
    library.keep_spotify(id).unwrap();
    // A search that was already on its way answers late.
    matched(&library, 1, "video000009", 0);
    library
        .keep_soundcloud_match(
            &Match {
                from: imported(1).sources.remove(0),
                to: SourceRef {
                    kind: SourceKind::SoundCloud,
                    id: "42".to_owned(),
                },
                scores: MatchScores {
                    artist: 100.0,
                    title: 100.0,
                    duration: 100.0,
                    overall: 100.0,
                },
            },
            &item(1, "x", 0),
        )
        .unwrap();
    library
        .pass_over_matching(&imported(1).sources[0].id)
        .unwrap();

    assert_eq!(listed(&library), []);
    assert_eq!(
        library.track(id).unwrap().unwrap().sources,
        imported(1).sources
    );
}

#[test]
fn a_replacement_chosen_after_keeping_spotify_wins() {
    let library = with_imported(1);
    let id = Uuid::from_u128(1);
    library.keep_spotify(id).unwrap();

    library
        .correct_match(id, &item(1, "chosen00001", 0))
        .unwrap();

    assert_eq!(plays(&library, 1), ["chosen00001"]);
    assert_eq!(library.match_progress().unwrap(), (1, 1));
}

#[test]
fn a_song_kept_on_spotify_offers_no_match_to_play() {
    let library = with_imported(1);
    let id = Uuid::from_u128(1);

    library.keep_spotify(id).unwrap();

    let own = imported(1).sources.remove(0).id;
    assert_eq!(library.match_ref(id, &own).unwrap(), None);
}

#[test]
fn keeping_spotify_settles_every_spotify_id_of_the_song() {
    let library = with_imported(1);
    let two = SourceRef {
        kind: SourceKind::Spotify,
        id: "second".to_owned(),
    };
    let both = Track {
        sources: vec![imported(1).sources.remove(0), two.clone()],
        ..imported(1)
    };
    library.keep(&both).unwrap();
    matched(&library, 1, "video000001", 10_000);
    library.give_up_matching(&two.id).unwrap();

    library.keep_spotify(Uuid::from_u128(1)).unwrap();

    assert_eq!(listed(&library), []);
    assert_eq!(library.next_to_match().unwrap(), None);
    assert!(!library.spotify_given_up(&two.id));
    assert_eq!(plays(&library, 1), Vec::<String>::new());
}

#[test]
fn keeping_spotify_for_a_song_without_a_spotify_id_is_refused() {
    let library = with_imported(1);

    let refused = library.keep_spotify(Uuid::from_u128(9));

    assert!(matches!(refused, Err(LibraryError::NotImported)));
}

#[test]
fn keeping_spotify_is_not_undone_by_the_dropped_video_coming_back() {
    let library = with_imported(1);
    matched(&library, 1, "video000001", 10_000);
    // What the player holds while the dropped video is current.
    let playing = library.track(Uuid::from_u128(1)).unwrap().unwrap();
    let held = Track {
        sources: vec![playing.sources.last().unwrap().clone()],
        ..playing
    };
    library.keep_spotify(held.id).unwrap();

    assert_eq!(library.keep(&held).unwrap(), held.id);
    library.like(&held).unwrap();
    library.begin_play(1, &held, 1_000).unwrap();

    assert_eq!(plays(&library, 1), Vec::<String>::new());
}

fn youtube(video: &str) -> SourceRef {
    SourceRef {
        kind: SourceKind::YouTube,
        id: video.to_owned(),
    }
}

#[test]
fn accepting_takes_the_match_of_the_shown_service_only() {
    let library = with_imported(1);
    let two = SourceRef {
        kind: SourceKind::Spotify,
        id: "second".to_owned(),
    };
    let both = Track {
        sources: vec![imported(1).sources.remove(0), two.clone()],
        ..imported(1)
    };
    library.keep(&both).unwrap();
    let scores = MatchScores {
        artist: 75.0,
        title: 75.0,
        duration: 100.0,
        overall: 75.0,
    };
    // Two services can give the same id to different songs.
    let on = |kind, from: SourceRef| Match {
        from,
        to: SourceRef {
            kind,
            id: "42".to_owned(),
        },
        scores,
    };
    let youtube_match = on(SourceKind::YouTube, imported(1).sources.remove(0));
    let soundcloud_match = on(SourceKind::SoundCloud, two);
    library.keep_match(&youtube_match).unwrap();
    library.keep_match(&soundcloud_match).unwrap();

    library
        .accept_match(Uuid::from_u128(1), &soundcloud_match.to)
        .unwrap();

    let accepted: Vec<String> = library
        .conn()
        .prepare("SELECT to_kind FROM matches WHERE manual = 1")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(accepted, ["soundcloud"]);
}
