use super::*;
use crate::catalog::{SourceKind, SourceRef};
use crate::library::testing::song;

/// The Spotify song being matched.
fn wanted(title: &str, artist: &str, seconds: u32) -> Track {
    Track {
        title: title.to_owned(),
        artists: vec![artist.to_owned()],
        duration_ms: seconds * 1_000,
        ..song(1)
    }
}

fn candidate(video: &str, title: &str, artist: &str, seconds: u32) -> SongHit {
    SongHit {
        track: Track {
            sources: vec![SourceRef {
                kind: SourceKind::YouTube,
                id: video.to_owned(),
            }],
            ..wanted(title, artist, seconds)
        },
        explicit: false,
        plays: None,
        verified: true,
    }
}

fn scored(of: &Track, found: &SongHit) -> Option<MatchScores> {
    score(&WEIGHTS, of, None, found)
}

fn picked(of: &Track, found: &[SongHit]) -> Option<String> {
    best(&WEIGHTS, of, None, found).map(|(hit, _)| hit.track.sources[0].id.clone())
}

#[test]
fn the_official_song_wins_over_a_live_version_and_a_cover() {
    let of = wanted("Paper Lanterns", "Ada Brook", 194);
    let mut live = candidate("live", "Paper Lanterns (Live)", "Ada Brook", 196);
    live.plays = Some(9_000_000);
    let cover = candidate("cover", "Paper Lanterns", "Nils Harbor", 194);
    let official = candidate("official", "Paper Lanterns", "Ada Brook", 194);

    let found = [live, cover, official];

    assert_eq!(picked(&of, &found).as_deref(), Some("official"));
}

#[test]
fn the_same_words_in_another_order_or_script_case_match_fully() {
    let of = wanted("Lanterns of Søren", "Ada Brook", 194);
    let found = candidate("a", "SOREN, of lanterns!", "ada brook", 194);

    let scores = scored(&of, &found).unwrap();

    assert_eq!(
        (scores.artist, scores.title, scores.overall),
        (100.0, 100.0, 100.0)
    );
}

#[test]
fn a_featured_artist_in_a_title_is_not_held_against_it() {
    let of = wanted("Salt Road (feat. Nils Harbor)", "Ada Brook", 194);
    let found = candidate("a", "Salt Road", "Ada Brook", 194);

    assert_eq!(scored(&of, &found).unwrap().title, 100.0);
}

#[test]
fn a_song_that_lists_only_the_main_artist_still_matches() {
    let of = Track {
        artists: vec!["Ada Brook".to_owned(), "The Tin Owls".to_owned()],
        ..wanted("Salt Road", "", 194)
    };
    let found = candidate("a", "Salt Road", "Ada Brook", 194);

    assert!(scored(&of, &found).unwrap().artist >= 70.0);
}

#[test]
fn the_duration_score_falls_off_exponentially() {
    let of = wanted("Paper Lanterns", "Ada Brook", 200);
    for (seconds, expected) in [(200, 100.0), (193, 49.66), (207, 49.66), (213, 27.25)] {
        let found = candidate("a", "Paper Lanterns", "Ada Brook", seconds);

        let scores = scored(&of, &found).unwrap();

        assert!(
            (scores.duration - expected).abs() < 0.01,
            "{seconds}: {}",
            scores.duration
        );
        // The overall score is the average of artist and title alone.
        assert_eq!(scores.overall, 100.0);
    }
}

#[test]
fn a_candidate_far_off_in_length_is_dropped() {
    let of = wanted("abcdefgh", "Ada Brook", 200);
    // 14 s off scores 24.7, below 25.
    assert_eq!(
        scored(&of, &candidate("a", "abcdefgh", "Ada Brook", 214)),
        None
    );
    // A title of 62.5 and an artist of 100 average 81, so 7 s off (49.7) may
    // stay. With an artist of 78 they average 70, and it may not.
    let weak = |seconds| {
        let mut found = candidate("a", "abcdexyz", "Ada Brook", seconds);
        found.track.artists = vec!["Ada Brxxk".to_owned()];
        scored(&wanted("abcdefgh", "Ada Brook", 200), &found)
    };
    assert!(weak(206).is_some(), "6 s off scores 54.9");
    assert_eq!(weak(207), None);
    assert!(scored(&of, &candidate("a", "abcdexyz", "Ada Brook", 207)).is_some());
}

#[test]
fn a_weak_artist_or_title_is_a_hard_cut() {
    let of = wanted("abcde", "abcdefghij", 200);
    let found = |title, artist| scored(&of, &candidate("a", title, artist, 200));

    assert!(found("abcde", "abcdefgxyz").is_some(), "artist 70 stays");
    assert_eq!(found("abcde", "abcdefwxyz"), None, "artist 60 goes");
    assert!(found("abcdx", "abcdefghij").is_some(), "title 80 stays");
    assert_eq!(found("abcxy", "abcdefghij"), None, "title 60 goes");
}

#[test]
fn another_version_is_penalised_only_when_the_spotify_title_does_not_name_it() {
    let long = "The Long Evening by the Harbor";
    for word in ["live", "remix", "cover", "sped up"] {
        let other = format!("{long} ({word})");
        let unasked = scored(
            &wanted(long, "Ada", 200),
            &candidate("a", &other, "Ada", 200),
        );
        let asked = scored(
            &wanted(&other, "Ada", 200),
            &candidate("a", &other, "Ada", 200),
        );
        let plain = ratio_of(long, &other);

        assert!(
            (unasked.unwrap().title - (plain - 15.0)).abs() < 0.01,
            "{word}"
        );
        assert_eq!(asked.unwrap().title, 100.0, "{word}");
    }
    // Part of a word is not the word.
    let alive = scored(
        &wanted(long, "Ada", 200),
        &candidate("a", "The Long Evening by the Harbor Alive", "Ada", 200),
    );
    assert!(alive.unwrap().title > 80.0);
}

#[test]
fn a_penalised_title_score_stops_at_zero() {
    let score = title_score(&WEIGHTS, "abc", "xyz live remix cover sped up");

    assert_eq!(score, 0.0);
}

#[test]
fn an_explicit_mismatch_costs_five() {
    let of = wanted("Paper Lanterns", "Ada Brook", 200);
    let mut found = candidate("a", "Paper Lanterns", "Ada Brook", 200);
    found.explicit = true;
    let overall = |explicit| score(&WEIGHTS, &of, explicit, &found).unwrap().overall;

    assert_eq!(overall(Some(false)), 95.0);
    assert_eq!(overall(Some(true)), 100.0);
    // Not known: nothing is held against it.
    assert_eq!(overall(None), 100.0);
}

#[test]
fn an_unknown_length_is_scored_on_title_and_artist_only() {
    for (spotify, found) in [(200, 0), (0, 200)] {
        let of = wanted("Paper Lanterns", "Ada Brook", spotify);
        let hit = candidate("a", "Paper Lanterns", "Ada Brook", found);

        let scores = scored(&of, &hit).unwrap();

        assert_eq!((scores.overall, scores.duration), (100.0, 0.0));
    }
}

#[test]
fn views_add_up_to_fifteen_and_the_score_stops_at_a_hundred() {
    let of = wanted("abcdefghij", "Ada", 200);
    // A title of 90 against one of 80.
    let mut close = candidate("close", "abcdefghix", "Ada", 200);
    close.plays = Some(10);
    let mut popular = candidate("popular", "abcdefghxy", "Ada", 200);
    popular.plays = Some(1_000);

    let both = [close.clone(), popular.clone()];
    let (hit, scores) = best(&WEIGHTS, &of, None, &both).unwrap();

    assert_eq!(hit.track.sources[0].id, "popular");
    assert_eq!(scores.overall, 100.0);
    // Equal views say nothing.
    popular.plays = Some(10);
    assert_eq!(picked(&of, &[popular, close]).as_deref(), Some("close"));
}

#[test]
fn only_the_best_eight_can_win_on_views() {
    let of = wanted("abcdefghij", "Ada", 200);
    let mut found: Vec<SongHit> = (0..8)
        .map(|n| {
            let mut hit = candidate(&format!("good{n}"), "abcdefghix", "Ada", 200);
            hit.plays = Some(10);
            hit
        })
        .collect();
    let mut ninth = candidate("ninth", "abcdefghxy", "Ada", 200);
    ninth.plays = Some(1_000_000);
    found.push(ninth);

    assert_eq!(picked(&of, &found).as_deref(), Some("good0"));
}

#[test]
fn official_audio_is_preferred_between_equals() {
    let of = wanted("Paper Lanterns", "Ada Brook", 200);
    let mut upload = candidate("upload", "Paper Lanterns", "Ada Brook", 200);
    upload.verified = false;
    let official = candidate("official", "Paper Lanterns", "Ada Brook", 200);

    assert_eq!(
        picked(&of, &[upload, official]).as_deref(),
        Some("official")
    );
}

#[test]
fn official_audio_outweighs_a_slightly_closer_upload() {
    let of = wanted("abcdefghijklmnopqrst", "Ada", 200);
    let mut upload = candidate("upload", "abcdefghijklmnopqrst", "Ada", 200);
    upload.verified = false;
    // A title of 95, so 2.5 less overall.
    let official = candidate("official", "abcdefghijklmnopqrsx", "Ada", 200);
    let both = [upload.clone(), official];

    let (hit, scores) = best(&WEIGHTS, &of, None, &both).unwrap();

    assert_eq!(hit.track.sources[0].id, "official");
    // The preference ranks; the kept score says how well it fits.
    assert_eq!(scores.overall, 97.5);
    // One that fits much worse does not win by being official.
    let far = candidate("official", "abcdefghijklmnopxxxx", "Ada", 200);
    assert_eq!(picked(&of, &[upload, far]).as_deref(), Some("upload"));
}

#[test]
fn nothing_that_survives_the_cuts_means_no_match() {
    let of = wanted("Paper Lanterns", "Ada Brook", 200);
    let other = candidate("a", "Harbor Night", "Nils", 200);

    assert_eq!(picked(&of, &[other]), None);
    assert_eq!(picked(&of, &[]), None);
}
