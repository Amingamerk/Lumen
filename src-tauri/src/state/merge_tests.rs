use std::collections::HashMap;

use uuid::Uuid;

use crate::catalog::{
    Hit, HitKind, Results, SearchView, SourceFilter, SourceKind, SourceRef, Top, Track, TrackRow,
    Unplayable,
};
use crate::library::Owner;
use crate::sources::youtube::{Parsed, ServiceError};
use crate::state::test_support::with_spotify;
use crate::state::{AppState, StateError, Ticket};

const YT: SourceKind = SourceKind::YouTube;
const SC: SourceKind = SourceKind::SoundCloud;
const SP: SourceKind = SourceKind::Spotify;

fn reference(kind: SourceKind, n: u128) -> SourceRef {
    SourceRef {
        kind,
        id: format!("ref{n}"),
    }
}

fn hit(kind: SourceKind, n: u128, title: &str, seconds: u32) -> Track {
    Track {
        id: Uuid::from_u128(n),
        title: title.to_owned(),
        artists: vec!["Brainkick".to_owned()],
        album: None,
        duration_ms: seconds * 1_000,
        artwork_url: Some(format!("https://art.invalid/{n}.jpg")),
        isrc: None,
        sources: vec![reference(kind, n)],
    }
}

fn found(results: Results) -> Result<Parsed, ServiceError> {
    Ok(Parsed::Found(Box::new(results)))
}

fn listing(songs: Vec<Track>) -> Result<Parsed, ServiceError> {
    found(Results::of_songs(songs))
}

/// `songs`, of which those with the ids `barred` cannot be played.
fn barring(songs: Vec<Track>, barred: &[u128]) -> Result<Parsed, ServiceError> {
    found(Results {
        unplayable: barred.iter().map(|&n| Uuid::from_u128(n)).collect(),
        ..Results::of_songs(songs)
    })
}

/// A search of all three services that waits for their answers.
fn searching() -> (AppState, [Ticket; 3]) {
    let mut state = with_spotify();
    let tickets = state.submit_search("code", SourceFilter::All).tickets;
    (state, tickets.try_into().expect("three tickets"))
}

fn answered(
    youtube: Vec<Track>,
    soundcloud: Result<Parsed, ServiceError>,
    spotify: Vec<Track>,
) -> AppState {
    let (mut state, [first, second, third]) = searching();
    state.finish_search(&first, listing(youtube)).unwrap();
    state.finish_search(&second, soundcloud).unwrap();
    state.finish_search(&third, listing(spotify)).unwrap();
    state
}

fn ids(rows: &[TrackRow]) -> Vec<u128> {
    rows.iter().map(|row| row.id.as_u128()).collect()
}

/// Each badge of a row, with whether it is of a service that will not play.
fn badges(row: &TrackRow) -> Vec<(&'static str, bool)> {
    row.sources
        .iter()
        .map(|tag| (tag.badge, tag.unplayable))
        .collect()
}

fn refs(state: &AppState, n: u128) -> Vec<SourceRef> {
    let track = state
        .result_track(Uuid::from_u128(n))
        .expect("a known song");
    track.sources
}

fn tracks(state: &AppState) -> Vec<TrackRow> {
    state.search_view().tracks
}

#[test]
fn one_song_of_three_services_is_one_row_with_every_badge() {
    let state = answered(
        vec![hit(YT, 1, "Code Zwart", 200)],
        listing(vec![hit(SC, 101, "Brainkick - Code Zwart", 201)]),
        vec![hit(SP, 201, "Code Zwart", 199)],
    );

    let rows = tracks(&state);

    assert_eq!(ids(&rows), [1]);
    assert_eq!(rows[0].title, "Code Zwart");
    assert_eq!(
        badges(&rows[0]),
        [("YT", false), ("SC", false), ("SP", false)]
    );
    let every = [reference(YT, 1), reference(SC, 101), reference(SP, 201)];
    assert_eq!(refs(&state, 1), every);
    let id = Uuid::from_u128(1);
    let picked = |source| state.search_pick(id, source).map(|(from, _)| from);
    assert_eq!(picked(None), Ok(reference(YT, 1)));
    assert_eq!(picked(Some(SC)), Ok(reference(SC, 101)));
    // Spotify's song is never streamed: the web player plays it.
    assert_eq!(picked(Some(SP)), Err(StateError::NothingToPlay));
    assert_eq!(
        state.spotify_pick(id).map(|t| t.sources),
        Some(every.into())
    );
    assert_eq!(state.web_pick(id), None);
}

#[test]
fn every_id_a_row_has_shown_still_names_it() {
    let (mut state, [youtube, soundcloud, _]) = searching();
    let first = listing(vec![hit(SC, 101, "Code Zwart", 200)]);
    let early = state.finish_search(&soundcloud, first).unwrap();
    assert_eq!(ids(&early.tracks), [101]);

    let later = listing(vec![hit(YT, 1, "Code Zwart", 200)]);
    let view = state.finish_search(&youtube, later).unwrap();

    assert_eq!(ids(&view.tracks), [1]);
    let old = Uuid::from_u128(101);
    let track = state.result_track(old).unwrap();
    assert_eq!((track.id, track.sources.len()), (Uuid::from_u128(1), 2));
    let (source, row) = state.search_pick(old, None).unwrap();
    assert_eq!((source, row.id), (reference(YT, 1), Uuid::from_u128(1)));
    assert!(state.result_artwork(old).is_some());
}

#[test]
fn rows_keep_their_places_as_the_services_answer() {
    let (mut state, [youtube, soundcloud, spotify]) = searching();
    let cloud = listing(vec![hit(SC, 101, "Alpha", 200), hit(SC, 102, "Beta", 200)]);
    let first = state.finish_search(&soundcloud, cloud).unwrap();
    let tube = listing(vec![hit(YT, 1, "Gamma", 200), hit(YT, 2, "Beta", 200)]);
    let second = state.finish_search(&youtube, tube).unwrap();
    let spot = listing(vec![hit(SP, 201, "Alpha", 200)]);
    let third = state.finish_search(&spotify, spot).unwrap();

    assert_eq!(ids(&first.tracks), [101, 102]);
    assert_eq!(ids(&second.tracks), [1, 101, 2]);
    assert_eq!(ids(&third.tracks), [1, 101, 2]);
}

#[test]
fn hits_that_only_look_alike_stay_rows_of_their_own() {
    let mut covered = hit(SC, 103, "Code Zwart", 200);
    covered.artists = vec!["Nils Harbor".to_owned()];
    let state = answered(
        vec![hit(YT, 1, "Code Zwart", 200)],
        listing(vec![
            hit(SC, 101, "Code Zwart (Remix)", 200),
            hit(SC, 102, "Code Zwart", 204),
            covered,
        ]),
        vec![hit(SP, 201, "Code Zwart", 0)],
    );

    assert_eq!(ids(&tracks(&state)), [1, 101, 201, 102, 103]);
}

/// A song as the unfiltered reply of YouTube Music lists it: no length.
fn unmeasured(n: u128, title: &str) -> Track {
    hit(YT, n, title, 0)
}

#[test]
fn the_default_view_joins_a_song_youtube_music_gives_no_length_for() {
    let state = answered(
        vec![unmeasured(1, "Code Zwart")],
        listing(vec![hit(SC, 101, "Brainkick - Code Zwart", 201)]),
        vec![hit(SP, 201, "Code Zwart", 200)],
    );

    let rows = tracks(&state);

    assert_eq!(ids(&rows), [1]);
    assert_eq!(
        badges(&rows[0]),
        [("YT", false), ("SC", false), ("SP", false)]
    );
    // Spotify's length is the row's.
    assert_eq!(rows[0].duration_ms, 200_000);
}

#[test]
fn a_row_offers_a_match_only_between_two_hits_with_a_length() {
    let offered = |youtube: Track| {
        let state = answered(
            vec![youtube],
            listing(vec![hit(SC, 101, "Code Zwart", 201)]),
            vec![hit(SP, 201, "Code Zwart", 200)],
        );
        state.row_matches().1
    };
    // The stream the row plays was never measured against the song.
    assert_eq!(offered(unmeasured(1, "Code Zwart")), []);

    let offers = offered(hit(YT, 1, "Code Zwart", 202));

    let [(found, item)] = offers.as_slice() else {
        panic!("expected one offer, got {offers:?}");
    };
    assert_eq!(found.from, reference(SP, 201));
    assert_eq!(found.to, reference(YT, 1));
    let scores = found.scores;
    assert_eq!((scores.artist, scores.title), (100.0, 100.0));
    assert!(scores.duration > 80.0 && scores.duration < 100.0);
    assert_eq!(item, &hit(YT, 1, "Code Zwart", 202));
}

#[test]
fn a_row_with_a_spotify_hit_reads_as_spotify_names_it() {
    // The web player has to be shown the title Spotify's own page shows.
    let mut spotify = hit(SP, 201, "Code Zwart", 200);
    spotify.artists = vec!["Brainkick".to_owned(), "Nils Harbor".to_owned()];
    let state = answered(
        vec![hit(YT, 1, "Code Zwart (feat. Nils Harbor)", 200)],
        listing(vec![hit(SC, 101, "Brainkick - Code Zwart [HD]", 200)]),
        vec![spotify.clone()],
    );

    let rows = tracks(&state);

    assert_eq!(ids(&rows), [1]);
    assert_eq!(rows[0].title, "Code Zwart");
    assert_eq!(rows[0].artists, spotify.artists);
    let picked = state.spotify_pick(Uuid::from_u128(1)).unwrap();
    assert_eq!(picked.title, "Code Zwart");
}

#[test]
fn two_edits_never_share_a_row_that_started_without_a_length() {
    // SoundCloud's is the longer cut: Spotify's length is the row's.
    let state = answered(
        vec![unmeasured(1, "Code Zwart")],
        listing(vec![hit(SC, 101, "Code Zwart", 260)]),
        vec![hit(SP, 201, "Code Zwart", 200)],
    );
    let rows = tracks(&state);
    assert_eq!(ids(&rows), [1, 101]);
    assert_eq!(badges(&rows[0]), [("YT", false), ("SP", false)]);

    // With no Spotify hit, SoundCloud's sets it.
    let state = answered(
        vec![unmeasured(1, "Code Zwart")],
        listing(vec![hit(SC, 101, "Code Zwart", 260)]),
        Vec::new(),
    );
    assert_eq!(ids(&tracks(&state)), [1]);
    assert_eq!(tracks(&state)[0].duration_ms, 260_000);
}

#[test]
fn the_order_the_services_answer_in_changes_nothing() {
    let answer = |service| match service {
        0 => listing(vec![unmeasured(1, "Code Zwart"), unmeasured(2, "Harbor")]),
        1 => listing(vec![
            hit(SC, 101, "Code Zwart", 260),
            hit(SC, 102, "Harbor", 180),
        ]),
        _ => listing(vec![hit(SP, 201, "Code Zwart", 200)]),
    };
    let mut seen = Vec::new();
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let (mut state, tickets) = searching();
        for service in order {
            state
                .finish_search(&tickets[service], answer(service))
                .unwrap();
        }
        seen.push(tracks(&state));
    }

    assert_eq!(ids(&seen[0]), [1, 101, 2]);
    assert!(seen.iter().all(|rows| rows == &seen[0]), "{seen:?}");
}

#[test]
fn one_isrc_joins_a_hit_to_a_row_through_any_of_its_hits() {
    let coded = |kind, n, title: &str, seconds| Track {
        isrc: Some("NLF712100001".to_owned()),
        ..hit(kind, n, title, seconds)
    };
    let state = answered(
        vec![unmeasured(1, "Code Zwart")],
        listing(vec![coded(SC, 101, "Zwarte code", 300)]),
        vec![coded(SP, 201, "Code Zwart", 200)],
    );

    assert_eq!(ids(&tracks(&state)), [1]);
}

#[test]
fn two_playable_hits_of_one_service_are_never_one_row() {
    let state = answered(
        vec![hit(YT, 1, "Code Zwart", 200), hit(YT, 2, "Code Zwart", 200)],
        listing(vec![hit(SC, 101, "Code Zwart", 200)]),
        Vec::new(),
    );

    let rows = tracks(&state);

    assert_eq!(ids(&rows), [1, 2]);
    assert_eq!(badges(&rows[0]), [("YT", false), ("SC", false)]);
    assert_eq!(badges(&rows[1]), [("YT", false)]);
}

#[test]
fn likeness_does_not_chain_past_the_lead_hit() {
    let state = answered(
        vec![hit(YT, 1, "Code Zwart", 200)],
        listing(vec![hit(SC, 101, "Code Zwart", 203)]),
        // Like the SoundCloud hit, but not like the one that leads.
        vec![hit(SP, 201, "Code Zwart", 206)],
    );

    assert_eq!(ids(&tracks(&state)), [1, 201]);
}

#[test]
fn a_hit_that_cannot_be_played_is_only_a_badge_on_its_song() {
    let barred = vec![
        hit(SC, 101, "Code Zwart", 200),
        hit(SC, 102, "Code Zwart", 200),
    ];
    let state = answered(
        vec![hit(YT, 1, "Code Zwart", 200)],
        barring(barred, &[101, 102]),
        Vec::new(),
    );

    let rows = tracks(&state);

    assert_eq!(ids(&rows), [1]);
    assert_eq!(rows[0].unplayable, None);
    assert_eq!(badges(&rows[0]), [("YT", false), ("SC", true)]);
    assert_eq!(refs(&state, 1), [reference(YT, 1)]);
    assert_eq!(refs(&state, 101), [reference(YT, 1)]);
    assert_eq!(
        state.search_pick(Uuid::from_u128(1), Some(SC)),
        Err(StateError::NothingToPlay)
    );
}

#[test]
fn a_barred_copy_of_a_song_that_has_a_playable_one_there_is_dropped() {
    let both = vec![
        hit(SC, 101, "Code Zwart", 200),
        hit(SC, 102, "Code Zwart", 200),
    ];
    let state = answered(Vec::new(), barring(both, &[101]), Vec::new());

    let rows = tracks(&state);

    assert_eq!(ids(&rows), [102]);
    assert_eq!(badges(&rows[0]), [("SC", false)]);
}

#[test]
fn a_spotify_song_beside_a_barred_copy_plays_in_the_web_player() {
    let barred = barring(vec![hit(SC, 101, "Code Zwart", 200)], &[101]);
    let state = answered(Vec::new(), barred, vec![hit(SP, 201, "Code Zwart", 200)]);

    let rows = tracks(&state);

    assert_eq!(ids(&rows), [201]);
    assert_eq!(badges(&rows[0]), [("SC", true), ("SP", false)]);
    let picked = state.web_pick(Uuid::from_u128(201)).unwrap();
    assert_eq!(picked.sources, [reference(SP, 201)]);
}

#[test]
fn a_song_nothing_streams_goes_after_the_playable_ones() {
    let cloud = vec![hit(SC, 101, "Alpha", 200), hit(SC, 102, "Beta", 200)];
    let state = answered(
        vec![hit(YT, 1, "Gamma", 200)],
        barring(cloud, &[101]),
        vec![hit(SP, 201, "Delta", 200), hit(SP, 202, "Epsilon", 200)],
    );

    let rows = tracks(&state);

    assert_eq!(ids(&rows), [1, 102, 201, 202, 101]);
    assert_eq!(rows[4].unplayable, Some(Unplayable::Refused));
    assert_eq!(badges(&rows[4]), [("SC", false)]);
}

#[test]
fn a_source_chip_lists_its_hits_as_they_came() {
    let mut state = AppState::default();
    let tickets = state
        .submit_search("code", SourceFilter::SoundCloud)
        .tickets;
    let both = vec![
        hit(SC, 101, "Code Zwart", 200),
        hit(SC, 102, "Code Zwart", 200),
    ];

    let view = state
        .finish_search(&tickets[0], barring(both, &[101]))
        .unwrap();

    assert_eq!(ids(&view.tracks), [101, 102]);
}

/// A YouTube Music answer whose best match is the song `best`, held by its
/// card only.
fn topped(best: Track, songs: Vec<Track>) -> Result<Parsed, ServiceError> {
    found(Results {
        top: Some(Top {
            best: Hit {
                id: best.id,
                kind: HitKind::Song,
                title: best.title.clone(),
                by: best.artists.clone(),
                detail: None,
                artwork_url: None,
                page: None,
            },
            songs: vec![best],
        }),
        ..Results::of_songs(songs)
    })
}

/// The id of the top result and of the songs on its card.
fn card(view: &SearchView) -> (u128, Vec<u128>) {
    let top = view.top.as_ref().expect("a top result");
    (top.best.id.as_u128(), ids(&top.songs))
}

#[test]
fn the_top_card_and_the_list_show_one_song_under_one_id() {
    let (mut state, [youtube, soundcloud, _]) = searching();
    let best = topped(hit(YT, 1, "Code Zwart", 200), Vec::new());
    let alone = state.finish_search(&youtube, best).unwrap();
    assert_eq!(card(&alone), (1, vec![1]));
    assert!(alone.tracks.is_empty());

    let cloud = listing(vec![hit(SC, 101, "Code Zwart", 200)]);
    let view = state.finish_search(&soundcloud, cloud).unwrap();

    assert_eq!(card(&view), (1, vec![1]));
    assert_eq!(ids(&view.tracks), [1]);
    let both = [("YT", false), ("SC", false)];
    assert_eq!(badges(&view.top.unwrap().songs[0]), both);
}

#[test]
fn the_cards_length_stands_in_for_one_the_list_lacks() {
    let (mut state, [youtube, soundcloud, _]) = searching();
    let listed = hit(YT, 1, "Code Zwart", 0);
    let best = topped(hit(YT, 1, "Code Zwart", 200), vec![listed]);
    state.finish_search(&youtube, best).unwrap();

    let cloud = listing(vec![hit(SC, 101, "Code Zwart", 200)]);
    let view = state.finish_search(&soundcloud, cloud).unwrap();

    assert_eq!(ids(&view.tracks), [1]);
    assert_eq!(view.tracks[0].duration_ms, 200_000);
}

/// What the library holds: the ref of the hit `n` in the Track `track`.
fn owned(kind: SourceKind, n: u128, track: u128, liked: bool) -> (SourceRef, Owner) {
    let track = Uuid::from_u128(track);
    (reference(kind, n), Owner { track, liked })
}

fn learn(state: &mut AppState, owners: &[(SourceRef, Owner)]) -> Option<SearchView> {
    let asked = state.found_refs();
    state.note_owners(&asked, owners.iter().cloned().collect::<HashMap<_, _>>())
}

#[test]
fn a_row_takes_the_id_the_library_keeps_its_song_under() {
    let mut state = answered(
        vec![hit(YT, 1, "Code Zwart", 200)],
        listing(vec![hit(SC, 101, "CODE ZWART", 200)]),
        Vec::new(),
    );
    let one = owned(YT, 1, 900, false);

    let view = learn(&mut state, &[one.clone(), owned(SC, 101, 901, true)]).unwrap();

    // The liked one, read as the hit the library holds.
    assert_eq!(ids(&view.tracks), [901]);
    assert_eq!(view.tracks[0].title, "CODE ZWART");
    assert_eq!(refs(&state, 901), [reference(YT, 1), reference(SC, 101)]);
    // The hits' own ids still name it.
    assert_eq!(refs(&state, 101).len(), 2);

    let view = learn(&mut state, &[one, owned(SC, 101, 901, false)]).unwrap();
    assert_eq!(ids(&view.tracks), [900]);
    // The id it went by a moment ago still names it.
    assert_eq!(refs(&state, 901).len(), 2);
    // Nothing new, nothing to tell.
    let same = [owned(YT, 1, 900, false), owned(SC, 101, 901, false)];
    assert_eq!(learn(&mut state, &same), None);
}

#[test]
fn songs_the_library_holds_as_one_track_are_one_row() {
    let mut state = answered(
        // Words that differ, so only the library can join them.
        vec![unmeasured(1, "Zwarte Code")],
        listing(vec![hit(SC, 101, "Code Zwart", 200)]),
        Vec::new(),
    );
    assert_eq!(ids(&tracks(&state)), [1, 101]);
    let one = [owned(YT, 1, 900, false), owned(SC, 101, 900, false)];

    let view = learn(&mut state, &one).unwrap();

    assert_eq!(ids(&view.tracks), [900]);
    assert_eq!(view.tracks[0].duration_ms, 200_000);
}

#[test]
fn a_barred_ref_gives_its_id_only_to_a_row_it_would_not_be_played_from() {
    let liked = owned(SC, 101, 900, true);
    let barred = || barring(vec![hit(SC, 101, "Code Zwart", 200)], &[101]);
    // Beside Spotify alone, that Track would still stream the barred ref.
    let mut state = answered(Vec::new(), barred(), vec![hit(SP, 201, "Code Zwart", 200)]);
    assert_eq!(learn(&mut state, std::slice::from_ref(&liked)), None);
    assert_eq!(ids(&tracks(&state)), [201]);

    // A YouTube Music ref is played ahead of it.
    let youtube = vec![hit(YT, 1, "Code Zwart", 200)];
    let mut state = answered(youtube, barred(), Vec::new());
    let view = learn(&mut state, &[liked]).unwrap();
    assert_eq!(ids(&view.tracks), [900]);
}

#[test]
fn two_rows_never_share_an_id() {
    let mut state = answered(
        vec![hit(YT, 1, "Code Zwart", 200), hit(YT, 2, "Code Zwart", 200)],
        listing(Vec::new()),
        Vec::new(),
    );
    let one = [owned(YT, 1, 2, false), owned(YT, 2, 2, false)];

    let view = learn(&mut state, &one).unwrap();

    let shown = ids(&view.tracks);
    assert_eq!(shown[0], 2);
    assert_ne!(shown[1], 2);
    assert_eq!(refs(&state, shown[1]), [reference(YT, 2)]);
}
