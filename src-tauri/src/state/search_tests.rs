use serde_json::json;
use uuid::Uuid;

use crate::catalog::{
    Results, SearchKind, SearchStatus, SourceFilter, SourceKind, SourceRef, Track, TrackRow,
    Unplayable,
};
use crate::sources::youtube::{GateError, Parsed, ServiceError};
use crate::state::test_support::{
    cached_youtube, cloud, clouds, found_hits, nothing_cached, only, shown, song, songs,
    spotify_song, spots, submit, submit_both, with_spotify,
};
use crate::state::{AppState, Cached, Route, Service, StateError, Submitted};

#[test]
fn starts_with_a_blank_search_of_every_source() {
    let view = AppState::default().search_view();

    assert_eq!(view.query, "");
    assert_eq!(view.filter, SourceFilter::All);
    assert_eq!(view.status, SearchStatus::Idle);
    assert!(view.tracks.is_empty());
}

#[test]
fn remembers_the_last_search() {
    let mut state = AppState::default();

    let submitted = state.submit_search("night", SourceFilter::SoundCloud);

    assert_eq!(Some(state.search_view()), submitted.view);
    assert_eq!(state.search_view().query, "night");
}

#[test]
fn a_track_outside_the_search_is_rejected() {
    let mut state = AppState::default();
    state.submit_search("night", SourceFilter::All);
    let id = Uuid::from_u128(999_999);

    assert_eq!(
        state.search_pick(id, None),
        Err(StateError::NotInSearch { id })
    );
}

#[test]
fn a_connected_spotify_is_asked_under_all_songs_and_its_own_chip() {
    use Service::{SoundCloud, Spotify, YouTube};

    for (filter, asked) in [
        (SourceFilter::All, vec![YouTube, SoundCloud, Spotify]),
        (SourceFilter::YouTube, vec![YouTube]),
        (SourceFilter::SoundCloud, vec![SoundCloud]),
        (SourceFilter::Spotify, vec![Spotify]),
    ] {
        let tickets = with_spotify().submit_search("paper", filter).tickets;

        let services: Vec<Service> = tickets.iter().map(|t| t.service).collect();
        assert_eq!(services, asked, "{filter:?}");
    }
    for (kind, asked) in [
        (SearchKind::Songs, true),
        (SearchKind::Albums, false),
        (SearchKind::Artists, false),
        (SearchKind::Playlists, false),
    ] {
        let mut state = with_spotify();
        state.set_search_kind(kind, "", nothing_cached());

        let tickets = state.submit_search("paper", SourceFilter::All).tickets;

        let spotify = tickets.iter().any(|t| t.service == Spotify);
        assert_eq!(spotify, asked, "{kind:?}");
        // Its own chip hides the type chips, so songs it is.
        let own = state.submit_search("other", SourceFilter::Spotify);
        assert_eq!(only(own.tickets).kind, SearchKind::Songs);
    }
}

#[test]
fn a_paused_spotify_search_says_so_when_asked_and_from_its_cache() {
    let mut state = with_spotify();
    let ticket = only(state.submit_search("paper", SourceFilter::Spotify).tickets);

    let view = state
        .finish_search(&ticket, Err(ServiceError::SearchPaused))
        .unwrap();

    assert_eq!(view.spotify, SearchStatus::Paused);
    assert_eq!(view.status, SearchStatus::Paused);

    let cached = Cached {
        spotify: Err(ServiceError::SearchPaused),
        ..nothing_cached()
    };
    let view = state.set_search_filter(SourceFilter::Spotify, "paper", state.search_kind(), cached);

    assert_eq!(view.spotify, SearchStatus::Paused);
}

#[test]
fn a_changed_web_player_says_so_when_asked_and_from_its_cache() {
    let mut state = with_spotify();
    let ticket = only(state.submit_search("paper", SourceFilter::Spotify).tickets);

    let view = state
        .finish_search(&ticket, Err(ServiceError::Changed))
        .unwrap();

    assert_eq!(view.spotify, SearchStatus::Changed);
    assert_eq!(view.status, SearchStatus::Changed);

    let cached = Cached {
        spotify: Err(ServiceError::Changed),
        ..nothing_cached()
    };
    let view = state.set_search_filter(SourceFilter::Spotify, "paper", state.search_kind(), cached);

    assert_eq!(view.spotify, SearchStatus::Changed);
}

#[test]
fn an_unconnected_spotify_is_never_asked_and_shows_nothing() {
    let mut state = AppState::default();

    let all = state.submit_search("paper", SourceFilter::All);
    assert_eq!(all.tickets.len(), 2);
    let own = state.submit_search("paper", SourceFilter::Spotify);

    assert_eq!(own.tickets, []);
    let view = own.view.unwrap();
    assert_eq!(shown(&view), (SearchStatus::Idle, vec![]));
    assert_eq!(view.spotify, SearchStatus::Idle);
}

#[test]
fn a_type_chip_asks_nothing_under_the_spotify_chip() {
    let mut state = with_spotify();
    let ticket = only(state.submit_search("paper", SourceFilter::Spotify).tickets);
    state.finish_search(&ticket, spots(&["Tide"])).unwrap();

    let chosen = state.set_search_kind(SearchKind::Albums, "paper", nothing_cached());

    assert_eq!(chosen.tickets, []);
    let view = chosen.view.unwrap();
    assert_eq!(shown(&view), (SearchStatus::Results, vec!["Tide"]));
}

#[test]
fn songs_of_all_three_services_take_turns() {
    let mut state = with_spotify();
    let tickets = state.submit_search("paper", SourceFilter::All).tickets;
    let answers = [
        songs("Tube"),
        clouds(&["Rain", "Snow"]),
        spots(&["Tide", "Reef"]),
    ];

    let mut view = None;
    for (ticket, answer) in tickets.iter().zip(answers) {
        view = state.finish_search(ticket, answer);
    }

    let view = view.unwrap();
    assert_eq!(shown(&view).1, ["Tube", "Rain", "Tide", "Snow", "Reef"]);
    assert_eq!(view.spotify, SearchStatus::Results);
}

#[test]
fn a_spotify_hit_is_known_pictured_and_picked_for_the_web_player() {
    let mut state = with_spotify();
    let tickets = state.submit_search("paper", SourceFilter::All).tickets;
    state.finish_search(&tickets[0], songs("Live")).unwrap();
    state.finish_search(&tickets[2], spots(&["Tide"])).unwrap();
    let hit = spotify_song(200, "Tide");

    assert_eq!(state.result_track(hit.id), Some(hit.clone()));
    assert_eq!(state.result_artwork(hit.id), hit.artwork_url);
    assert_eq!(state.web_pick(hit.id), Some(hit));
    // A song with a stream of its own is not the web player's.
    assert_eq!(state.web_pick(song("Live").id), None);
    assert_eq!(state.web_pick(Uuid::from_u128(999)), None);
}

#[test]
fn a_cached_spotify_answer_shows_under_its_chip_and_a_lost_account_drops_it() {
    let mut state = with_spotify();
    let cached = Cached {
        spotify: spots(&["Tide"]).map(Some),
        ..nothing_cached()
    };
    state.submit_search("", SourceFilter::All);

    let view = state.set_search_filter(SourceFilter::Spotify, "", state.search_kind(), cached);
    assert_eq!(shown(&view), (SearchStatus::Results, vec!["Tide"]));

    state.set_spotify_connected(false);
    let gone = state.forget_live_search(Service::Spotify);
    assert_eq!(shown(&gone), (SearchStatus::Idle, vec![]));
    assert_eq!(state.web_pick(Uuid::from_u128(200)), None);
}

#[test]
fn away_from_the_search_a_command_is_not_about_a_result_it_holds() {
    let mut state = AppState::default();
    let ticket = submit(&mut state, "paper");
    let live = Track {
        id: Uuid::from_u128(9000),
        ..song("Live")
    };
    let found = Parsed::Found(Box::new(Results::of_songs(vec![live.clone()])));
    state.finish_search(&ticket, Ok(found)).unwrap();
    let id = live.id;

    state.navigate(Route::Search).unwrap();
    assert_eq!(state.acted_on(id), Some(live));

    // The library's own Track is meant there.
    state.navigate(Route::Library).unwrap();
    assert_eq!(state.acted_on(id), None);
}

#[test]
fn a_live_result_is_known_by_its_id() {
    let mut state = AppState::default();
    let (youtube, soundcloud) = submit_both(&mut state, "paper");
    state.finish_search(&youtube, songs("Live")).unwrap();
    state.finish_search(&soundcloud, clouds(&["Rain"])).unwrap();

    assert_eq!(state.result_track(song("Live").id), Some(song("Live")));
    assert_eq!(
        state.result_track(cloud(100, "Rain").id),
        Some(cloud(100, "Rain"))
    );
    assert_eq!(state.result_track(Uuid::from_u128(999_999)), None);
}

#[test]
fn the_all_chip_asks_both_services_and_each_chip_its_own() {
    use Service::{SoundCloud, YouTube};

    for (filter, asked) in [
        (SourceFilter::All, vec![YouTube, SoundCloud]),
        (SourceFilter::YouTube, vec![YouTube]),
        (SourceFilter::SoundCloud, vec![SoundCloud]),
    ] {
        let mut state = AppState::default();

        let tickets = state.submit_search("paper", filter).tickets;

        let services: Vec<Service> = tickets.iter().map(|t| t.service).collect();
        assert_eq!(services, asked, "{filter:?}");
    }
}

#[test]
fn soundcloud_is_asked_for_songs_only() {
    let mut state = AppState::default();
    state.set_search_kind(SearchKind::Albums, "", nothing_cached());

    let all = state.submit_search("paper", SourceFilter::All).tickets;
    assert_eq!(only(all).service, Service::YouTube);

    // Its own chip hides the type chips, so songs it is.
    let own = state.submit_search("other", SourceFilter::SoundCloud);
    let own = only(own.tickets);
    assert_eq!(
        (own.service, own.kind),
        (Service::SoundCloud, SearchKind::Songs)
    );
}

#[test]
fn songs_of_both_services_take_turns_in_either_order_of_arrival() {
    for youtube_first in [true, false] {
        let mut state = AppState::default();
        let (youtube, soundcloud) = submit_both(&mut state, "paper");
        let mut answers = [
            (youtube, songs("Tube")),
            (soundcloud, clouds(&["Rain", "Snow"])),
        ];
        if !youtube_first {
            answers.reverse();
        }

        let [first, second] = answers;
        let half = state.finish_search(&first.0, first.1).unwrap();
        let done = state.finish_search(&second.0, second.1).unwrap();

        // What has arrived shows at once.
        assert_eq!(half.status, SearchStatus::Results);
        assert_eq!(
            shown(&done),
            (SearchStatus::Results, vec!["Tube", "Rain", "Snow"])
        );
    }
}

#[test]
fn one_service_failing_still_shows_the_others_results() {
    let mut state = AppState::default();
    let (youtube, soundcloud) = submit_both(&mut state, "paper");
    state.finish_search(&youtube, songs("Tube")).unwrap();

    let view = state
        .finish_search(&soundcloud, Err(ServiceError::Offline))
        .unwrap();

    assert_eq!(shown(&view), (SearchStatus::Results, vec!["Tube"]));
    assert_eq!(view.youtube, SearchStatus::Results);
    assert_eq!(view.soundcloud, SearchStatus::Offline);

    let (youtube, soundcloud) = submit_both(&mut state, "rain");
    state.finish_search(&soundcloud, clouds(&["Rain"])).unwrap();
    let view = state
        .finish_search(&youtube, Err(ServiceError::Disconnected))
        .unwrap();
    assert_eq!(shown(&view), (SearchStatus::Results, vec!["Rain"]));
    assert_eq!(view.youtube, SearchStatus::Blocked);
}

#[test]
fn two_shares_make_one_status() {
    use SearchStatus::{Blocked, Loading, NoResults, Offline, Unexpected};
    use ServiceError as E;
    let none = || Ok(Parsed::NoResults);
    let superseded = || Err(E::Gate(GateError::Superseded));

    for (youtube, soundcloud, status) in [
        (Some(none()), None, Loading),
        (Some(Err(E::Offline)), None, Loading),
        (Some(none()), Some(Err(E::Offline)), NoResults),
        (Some(Err(E::Disconnected)), Some(none()), NoResults),
        (Some(Err(E::Offline)), Some(Err(E::Unexpected)), Offline),
        (Some(Err(E::Disconnected)), Some(Err(E::Offline)), Blocked),
        (Some(superseded()), Some(Err(E::Unexpected)), Unexpected),
    ] {
        let mut state = AppState::default();
        let (first, second) = submit_both(&mut state, "paper");
        if let Some(outcome) = youtube {
            state.finish_search(&first, outcome).unwrap();
        }
        if let Some(outcome) = soundcloud {
            state.finish_search(&second, outcome).unwrap();
        }

        assert_eq!(state.search_view().status, status);
    }
}

#[test]
fn songs_that_cannot_be_played_are_marked() {
    let mut state = AppState::default();
    let submitted = state.submit_search("rain", SourceFilter::SoundCloud);
    let ticket = only(submitted.tickets);
    let found = Results {
        songs: vec![cloud(100, "Rain"), cloud(101, "Preview")],
        unplayable: vec![cloud(101, "Preview").id],
        ..Results::default()
    };

    let view = state
        .finish_search(&ticket, Ok(Parsed::Found(Box::new(found))))
        .unwrap();

    let marks: Vec<_> = view.tracks.iter().map(|t| t.unplayable).collect();
    assert_eq!(marks, [None, Some(Unplayable::Refused)]);
    let wire = serde_json::to_value(&view.tracks).unwrap();
    assert_eq!(wire[0].get("unplayable"), None);
    assert_eq!(wire[1]["unplayable"], json!("refused"));
}

#[test]
fn a_live_search_loads_and_then_shows_its_songs_with_a_rising_revision() {
    let mut state = AppState::default();
    assert_eq!(shown(&state.search_view()), (SearchStatus::Idle, vec![]));

    let submitted = state.submit_search(" Paper ", SourceFilter::YouTube);

    let loading = submitted.view.expect("a view");
    assert_eq!(shown(&loading), (SearchStatus::Loading, vec![]));
    assert_eq!(loading.query, " Paper ");
    let ticket = only(submitted.tickets);
    assert_eq!(ticket.query, " Paper ");
    assert!(state.is_newest_search(&ticket));

    let done = state.finish_search(&ticket, songs("Lanterns")).unwrap();

    assert_eq!(shown(&done), (SearchStatus::Results, vec!["Lanterns"]));
    assert!(done.revision > loading.revision);
    assert_eq!(state.search_view(), done);
}

#[test]
fn a_blank_submit_is_idle_asks_nothing_and_supersedes() {
    let mut state = AppState::default();
    let (youtube, soundcloud) = submit_both(&mut state, "paper");

    let blank = state.submit_search("  ", SourceFilter::All);

    assert_eq!(blank.tickets, []);
    assert_eq!(blank.view.unwrap().status, SearchStatus::Idle);
    for ticket in [youtube, soundcloud] {
        assert!(!state.is_newest_search(&ticket));
        assert_eq!(state.finish_search(&ticket, songs("Late")), None);
    }
    assert_eq!(shown(&state.search_view()), (SearchStatus::Idle, vec![]));
}

#[test]
fn the_query_already_pending_is_not_asked_again() {
    let mut state = AppState::default();
    let (youtube, soundcloud) = submit_both(&mut state, "paper");
    state.finish_search(&youtube, songs("Live")).unwrap();

    // One answer is still on its way.
    let again = state.submit_search(" PAPER ", SourceFilter::All);

    assert_eq!(again, Submitted::default());
    assert!(state.is_newest_search(&soundcloud));
    // Once both are answered, Enter asks again.
    state.finish_search(&soundcloud, Err(ServiceError::Offline));
    submit_both(&mut state, "paper");
}

#[test]
fn another_source_chip_with_the_same_query_keeps_what_is_on_its_way() {
    let mut state = AppState::default();
    let youtube = submit(&mut state, "paper");

    let all = state.submit_search("paper", SourceFilter::All);

    assert_eq!(only(all.tickets).service, Service::SoundCloud);
    assert!(state.is_newest_search(&youtube));
}

#[test]
fn a_late_answer_or_error_does_not_replace_a_newer_one() {
    for late in [songs("Old"), Err(ServiceError::Offline)] {
        let mut state = AppState::default();
        let old = submit(&mut state, "old");
        let new = submit(&mut state, "new");
        state.finish_search(&new, songs("New")).unwrap();

        assert_eq!(state.finish_search(&old, late), None);

        assert_eq!(
            shown(&state.search_view()),
            (SearchStatus::Results, vec!["New"])
        );
    }
}

#[test]
fn each_outcome_has_its_status() {
    use SearchStatus::{Blocked, Idle, NoResults, Offline, Unexpected};
    use ServiceError as E;

    for (outcome, status) in [
        (Ok(Parsed::NoResults), NoResults),
        (Err(E::Offline), Offline),
        (Err(E::Unexpected), Unexpected),
        (Err(E::Disconnected), Blocked),
        (Err(E::Expired), Blocked),
        (Err(E::Rejected), Blocked),
        (Err(E::RateLimited), Blocked),
        (Err(E::Blocked), Blocked),
        (Err(E::Gate(GateError::Paused)), Blocked),
        (Err(E::Gate(GateError::CoolingDown)), Blocked),
        (Err(E::Gate(GateError::Superseded)), Idle),
    ] {
        let mut state = AppState::default();
        let ticket = submit(&mut state, "paper");

        let view = state.finish_search(&ticket, outcome).unwrap();

        assert_eq!((view.status, view.youtube), (status, status));
        assert_eq!(view.soundcloud, Idle);
    }
}

#[test]
fn a_source_chip_change_shows_only_what_is_cached() {
    let mut state = AppState::default();
    let ticket = submit(&mut state, "night");
    state.finish_search(&ticket, songs("Live")).unwrap();

    let cached = Cached {
        youtube: songs("Kept").map(Some),
        soundcloud: clouds(&["Rain"]).map(Some),
        spotify: Ok(None),
    };
    let sound = state.set_search_filter(
        SourceFilter::SoundCloud,
        "night",
        state.search_kind(),
        cached,
    );
    assert_eq!(shown(&sound), (SearchStatus::Results, vec!["Rain"]));

    let kept = cached_youtube(songs("Kept").map(Some));
    let tube = state.set_search_filter(SourceFilter::YouTube, "night", state.search_kind(), kept);
    assert_eq!(shown(&tube), (SearchStatus::Results, vec!["Kept"]));
    assert!(tube.revision > sound.revision);

    for (found, status) in [
        (Ok(None), SearchStatus::Idle),
        (Err(ServiceError::Expired), SearchStatus::Blocked),
    ] {
        let found = cached_youtube(found);
        let view =
            state.set_search_filter(SourceFilter::YouTube, "night", state.search_kind(), found);
        assert_eq!(shown(&view), (status, vec![]));
    }
    // An answer for a query that is no longer the submitted one is ignored.
    let old = cached_youtube(songs("Old").map(Some));
    let stale = state.set_search_filter(SourceFilter::YouTube, "old", state.search_kind(), old);
    assert_eq!(shown(&stale), (SearchStatus::Idle, vec![]));
}

#[test]
fn a_type_chip_changed_while_the_caches_were_read_takes_none_of_their_rows() {
    let mut state = AppState::default();
    state.submit_search("night", SourceFilter::YouTube);
    let (query, kind) = state.submitted();
    let read = cached_youtube(Ok(Some(songs("Of the old chip").unwrap())));
    let other = if kind == SearchKind::Albums {
        SearchKind::Songs
    } else {
        SearchKind::Albums
    };
    state.set_search_kind(other, &query, nothing_cached());

    let view = state.set_search_filter(SourceFilter::YouTube, &query, kind, read);

    assert_eq!(view.kind, other);
    assert!(view.tracks.is_empty());
}

#[test]
fn a_type_chip_asks_for_its_own_search_once() {
    let mut state = AppState::default();
    let (all, soundcloud) = submit_both(&mut state, "ada");
    state.finish_search(&all, songs("Live")).unwrap();

    let submitted = state.set_search_kind(SearchKind::Albums, "ada", nothing_cached());

    let ticket = only(submitted.tickets);
    assert_eq!(ticket.kind, SearchKind::Albums);
    assert_eq!(ticket.query, "ada");
    let loading = submitted.view.unwrap();
    assert_eq!(shown(&loading), (SearchStatus::Loading, vec![]));
    assert_eq!(loading.kind, SearchKind::Albums);
    // The earlier searches are no longer wanted.
    assert!(!state.is_newest_search(&all));
    assert!(!state.is_newest_search(&soundcloud));

    let done = state.finish_search(&ticket, Ok(found_hits())).unwrap();

    assert_eq!(done.status, SearchStatus::Results);
    assert_eq!(done.albums.len(), 1);
    assert!(done.albums[0].has_art);
    assert!(done.tracks.is_empty());
    let wire = serde_json::to_string(&done).unwrap();
    assert!(!wire.contains("http"), "{wire}");
    assert!(wire.contains(r#""kind":"albums""#), "{wire}");
    // Enter on the same query asks for the chip that is chosen.
    let again = state.submit_search("ada", SourceFilter::All);
    assert_eq!(only(again.tickets).kind, SearchKind::Albums);
}

#[test]
fn the_songs_chip_keeps_soundclouds_search_on_its_way() {
    let mut state = AppState::default();
    let (_, soundcloud) = submit_both(&mut state, "ada");

    let submitted = state.set_search_kind(SearchKind::Songs, "ada", nothing_cached());

    assert_eq!(only(submitted.tickets).service, Service::YouTube);
    assert!(state.is_newest_search(&soundcloud));
    assert_eq!(submitted.view.unwrap().soundcloud, SearchStatus::Loading);
}

#[test]
fn a_type_chip_that_was_answered_shows_it_and_asks_nothing() {
    let mut state = AppState::default();
    submit(&mut state, "ada");

    let found = cached_youtube(Ok(Some(found_hits())));
    let submitted = state.set_search_kind(SearchKind::Albums, "ada", found);

    assert_eq!(submitted.tickets, []);
    assert_eq!(submitted.view.unwrap().albums.len(), 1);
}

#[test]
fn a_type_chip_without_a_query_or_a_way_to_ask_asks_nothing() {
    let mut state = AppState::default();
    state.submit_search("", SourceFilter::YouTube);
    let blank = state.set_search_kind(SearchKind::Artists, "", nothing_cached());
    assert_eq!(blank.tickets, []);
    assert_eq!(blank.view.unwrap().status, SearchStatus::Idle);

    submit(&mut state, "ada");
    let expired = cached_youtube(Err(ServiceError::Expired));
    let blocked = state.set_search_kind(SearchKind::Songs, "ada", expired);
    assert_eq!(blocked.tickets, []);
    assert_eq!(blocked.view.unwrap().status, SearchStatus::Blocked);

    state.submit_search("ada", SourceFilter::SoundCloud);
    let own = state.set_search_kind(SearchKind::Albums, "ada", nothing_cached());
    assert_eq!(own.tickets, []);
}

#[test]
fn a_search_keeps_loading_across_chip_changes() {
    let mut state = AppState::default();
    let ticket = submit(&mut state, "night");

    let away = state.set_search_filter(
        SourceFilter::SoundCloud,
        "night",
        state.search_kind(),
        nothing_cached(),
    );
    assert_eq!(away.status, SearchStatus::Idle);
    let back = state.set_search_filter(
        SourceFilter::YouTube,
        "night",
        state.search_kind(),
        nothing_cached(),
    );

    assert_eq!(back.status, SearchStatus::Loading);
    assert!(state.is_newest_search(&ticket));
}

#[test]
fn a_live_result_is_picked_with_its_video() {
    for filter in [SourceFilter::All, SourceFilter::YouTube] {
        let mut state = AppState::default();
        let tickets = state.submit_search("paper", filter).tickets;
        state.finish_search(&tickets[0], songs("Live")).unwrap();

        assert_eq!(
            state.search_pick(song("Live").id, None),
            Ok((
                SourceRef::youtube("fakeVideo01"),
                TrackRow::from(&song("Live"))
            ))
        );
        let id = Uuid::from_u128(999);
        assert_eq!(
            state.search_pick(id, None),
            Err(StateError::NotInSearch { id })
        );
    }
}

#[test]
fn a_soundcloud_result_is_picked_with_its_track() {
    let mut state = AppState::default();
    let submitted = state.submit_search("rain", SourceFilter::SoundCloud);
    let ticket = only(submitted.tickets);
    state.finish_search(&ticket, clouds(&["Rain"])).unwrap();

    let (source, _) = state.search_pick(Uuid::from_u128(100), None).unwrap();
    assert_eq!(source.kind, SourceKind::SoundCloud);
}

#[test]
fn an_account_change_clears_that_services_results_and_supersedes() {
    let mut state = AppState::default();
    let (youtube, soundcloud) = submit_both(&mut state, "paper");
    state.finish_search(&youtube, songs("Live")).unwrap();
    state.finish_search(&soundcloud, clouds(&["Rain"])).unwrap();

    let cleared = state.forget_live_search(Service::YouTube);

    assert_eq!(shown(&cleared), (SearchStatus::Results, vec!["Rain"]));
    assert_eq!(cleared.query, "paper");
    let cleared = state.forget_live_search(Service::SoundCloud);
    assert_eq!(shown(&cleared), (SearchStatus::Idle, vec![]));

    let (youtube, soundcloud) = submit_both(&mut state, "paper");
    state.forget_live_search(Service::YouTube);
    assert_eq!(state.finish_search(&youtube, songs("Late")), None);
    assert!(state.is_newest_search(&soundcloud));
    // The same query may be asked of the new account.
    state.finish_search(&soundcloud, Ok(Parsed::NoResults));
    submit_both(&mut state, "paper");
}

#[test]
fn live_songs_reach_the_ui_without_an_address() {
    let mut state = AppState::default();
    let ticket = submit(&mut state, "paper");
    let view = state.finish_search(&ticket, songs("Live")).unwrap();

    let wire = serde_json::to_string(&view).unwrap();

    assert!(wire.contains(r#""status":"results""#), "{wire}");
    assert!(!wire.contains("http"), "{wire}");
    assert!(!wire.contains("fakeVideo01"), "{wire}");
}
