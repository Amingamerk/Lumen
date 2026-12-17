use serde_json::{Value, json};
use uuid::Uuid;

use super::*;
use crate::catalog::{SourceKind, SourceRef};
use crate::sources::spotify::page::fake;
use crate::sources::spotify::testing::{
    QUERY_NOT_FOUND, TOTP_REJECTED, TOTP_VERSION_EXPIRED, session, token_flow,
};
use crate::sources::spotify::web_player::{MemoryGate, Paused};
use crate::sources::youtube::testing::{FakeClock, FakeTransport};

const NOW_MS: u64 = 1_700_000_000_000;

struct Rig {
    transport: FakeTransport,
    clock: FakeClock,
    gate: Arc<Gate>,
    stops: Arc<Mutex<usize>>,
    search: SpotifySearch<FakeTransport, FakeClock>,
}

fn rig() -> Rig {
    let transport = FakeTransport::default();
    let clock = FakeClock::at(NOW_MS);
    let gate = Arc::new(Gate::open(MemoryGate::default(), clock.clone(), || {}));
    let stops = Arc::new(Mutex::new(0));
    let heard = Arc::clone(&stops);
    let search = SpotifySearch::new(
        transport.clone(),
        clock.clone(),
        Arc::clone(&gate),
        move || *heard.lock().unwrap() += 1,
    );
    Rig {
        transport,
        clock,
        gate,
        stops,
        search,
    }
}

fn login() -> Login {
    Login {
        generation: 1,
        session: session("fake-playback-sp-dc"),
    }
}

fn reply(status: u16, body: &str) -> Response {
    Response {
        status,
        retry_after: None,
        location: None,
        body: body.to_owned(),
    }
}

/// Song `n` as a search reply holds it.
fn hit(n: u32) -> Value {
    json!({"item": {"__typename": "TrackResponseWrapper", "data": {
        "__typename": "Track",
        "uri": format!("spotify:track:{}", fake::id(n)),
        "name": format!("Song {n}"),
        "artists": {"items": [{"profile": {"name": "Mira Sol"}}]},
        "duration": {"totalMilliseconds": 200_000},
        "playability": {"playable": true},
        "albumOfTrack": {
            "name": "Low Tide",
            "coverArt": {"sources": [{"url": "https://i.scdn.co/image/x", "width": 300}]}
        }
    }}})
}

fn found(items: Vec<Value>) -> String {
    json!({"data": {"searchV2": {"tracksV2": {"totalCount": items.len(), "items": items}}}})
        .to_string()
}

impl Rig {
    fn answer(&self, status: u16, body: &str) {
        self.transport.answer(Ok(reply(status, body)));
    }

    fn answer_token_flow(&self) {
        for body in token_flow(NOW_MS) {
            self.answer(200, &body);
        }
    }

    /// The first `n` replies of the token flow.
    fn answer_some_of_the_flow(&self, n: usize) {
        for body in token_flow(NOW_MS).iter().take(n) {
            self.answer(200, body);
        }
    }

    async fn ask(&self, query: &str) -> Result<Parsed, ServiceError> {
        self.search.search_results(&login(), query, || true).await
    }

    fn stops(&self) -> usize {
        *self.stops.lock().unwrap()
    }
}

fn titles(found: &Parsed) -> Vec<String> {
    match found {
        Parsed::Found(found) => found.songs.iter().map(|t| t.title.clone()).collect(),
        Parsed::NoResults => Vec::new(),
    }
}

#[tokio::test]
async fn a_search_signs_in_as_the_web_player_does_and_asks_once() {
    let rig = rig();
    rig.answer_token_flow();
    rig.answer(200, &found(vec![hit(1), hit(2)]));

    let songs = rig.ask("  Low Tide ").await.unwrap();

    assert_eq!(titles(&songs), ["Song 1", "Song 2"]);
    assert_eq!(rig.transport.sent(), 5);
    let urls = rig.transport.urls();
    assert_eq!(
        urls[4],
        "https://api-partner.spotify.com/pathfinder/v2/query"
    );
    // Never the REST search.
    assert!(
        !urls.iter().any(|url| url.contains("/v1/search")),
        "{urls:?}"
    );
    let body: Value = serde_json::from_str(&rig.transport.bodies()[4]).unwrap();
    assert_eq!(body["operationName"], "searchTracks");
    assert_eq!(body["variables"]["searchTerm"], "Low Tide");
    assert_eq!(body["variables"]["offset"], 0);
    assert_eq!(body["variables"]["limit"], 20);
    assert_eq!(
        body["extensions"]["persistedQuery"]["sha256Hash"],
        "b02683192a98dde7966b5e6655a79eeb62713eab703eda9902c932818dd52751"
    );
    // The cookie goes with the token request alone.
    let with_cookie: Vec<usize> = rig
        .transport
        .headers()
        .iter()
        .enumerate()
        .filter(|(_, headers)| headers.iter().any(|(name, _)| *name == "cookie"))
        .map(|(place, _)| place)
        .collect();
    assert_eq!(with_cookie, [2]);
}

#[tokio::test]
async fn a_hit_is_the_same_track_the_import_would_make_of_it() {
    let rig = rig();
    rig.answer_token_flow();
    rig.answer(200, &found(vec![hit(7)]));

    let Parsed::Found(results) = rig.ask("seven").await.unwrap() else {
        panic!("a song")
    };

    let uri = format!("spotify:track:{}", fake::id(7));
    let track = &results.songs[0];
    assert_eq!(track.id, Uuid::new_v5(&Uuid::NAMESPACE_URL, uri.as_bytes()));
    assert_eq!(
        track.sources,
        [SourceRef {
            kind: SourceKind::Spotify,
            id: fake::id(7),
        }]
    );
    assert_eq!(track.album.as_deref(), Some("Low Tide"));
    assert_eq!(track.duration_ms, 200_000);
    assert!(track.artwork_url.is_some());
}

#[tokio::test]
async fn what_is_no_playable_song_is_left_out_and_each_song_shows_once() {
    let rig = rig();
    rig.answer_token_flow();
    let mut barred = hit(2);
    barred["item"]["data"]["playability"]["playable"] = json!(false);
    let mut other = hit(3);
    other["item"]["data"]["__typename"] = json!("NotFound");
    rig.answer(200, &found(vec![hit(1), barred, other, hit(1), json!({})]));

    let songs = rig.ask("one").await.unwrap();

    assert_eq!(titles(&songs), ["Song 1"]);
}

#[tokio::test]
async fn a_query_asked_before_sends_nothing_and_a_new_one_only_the_search() {
    let rig = rig();
    rig.answer_token_flow();
    rig.answer(200, &found(vec![hit(1)]));
    rig.ask("Paper").await.unwrap();

    let again = rig.ask("  paper ").await.unwrap();

    assert_eq!(titles(&again), ["Song 1"]);
    assert_eq!(rig.transport.sent(), 5);
    assert_eq!(rig.search.cached_results(1, "PAPER"), Ok(Some(again)));

    rig.answer(200, &found(Vec::new()));
    assert_eq!(rig.ask("tide").await, Ok(Parsed::NoResults));
    assert_eq!(rig.transport.sent(), 6);
    // An answer of nothing is an answer.
    assert_eq!(rig.ask("tide").await, Ok(Parsed::NoResults));
    assert_eq!(rig.transport.sent(), 6);
}

#[tokio::test]
async fn searches_that_follow_each_other_are_spaced_apart() {
    let rig = rig();
    rig.answer_token_flow();
    rig.answer(200, &found(Vec::new()));
    rig.answer(200, &found(Vec::new()));
    rig.ask("one").await.unwrap();
    assert!(rig.clock.slept().is_empty());

    rig.ask("two").await.unwrap();

    assert_eq!(rig.clock.slept(), [Duration::from_secs(1)]);
}

#[tokio::test]
async fn a_blank_or_replaced_search_sends_nothing() {
    let rig = rig();

    assert_eq!(rig.ask("  ").await, Ok(Parsed::NoResults));
    let replaced = rig.search.search_results(&login(), "old", || false).await;

    assert_eq!(replaced, Err(GateError::Superseded.into()));
    assert_eq!(rig.transport.sent(), 0);
}

#[tokio::test]
async fn a_429_stops_search_and_playback_alike() {
    let rig = rig();
    rig.answer_token_flow();
    rig.answer(200, &found(vec![hit(1)]));
    rig.ask("kept").await.unwrap();
    rig.transport.answer(Ok(Response {
        retry_after: Some("7200".to_owned()),
        ..reply(429, "")
    }));

    let refused = rig.ask("paper").await;

    assert_eq!(refused, Err(ServiceError::RateLimited));
    assert_eq!(
        rig.gate.paused(),
        Some(Paused::Until {
            until_ms: NOW_MS + 1_000 + 7_200_000
        })
    );
    assert!(!rig.gate.allows_start());
    assert_eq!(rig.stops(), 1);
    // Nothing more is sent, and nothing is shown.
    assert_eq!(rig.ask("tide").await, Err(ServiceError::Blocked));
    assert_eq!(
        rig.search.cached_results(1, "kept"),
        Err(ServiceError::Blocked)
    );
    assert_eq!(rig.transport.sent(), 6);
    assert_eq!(rig.stops(), 1);
}

#[tokio::test]
async fn a_refused_sign_in_stops_spotify_until_a_new_one() {
    for (before, status) in [(2, 401), (2, 403), (4, 403)] {
        let rig = rig();
        rig.answer_some_of_the_flow(before);
        rig.answer(status, "");

        let refused = rig.ask("paper").await;

        assert_eq!(refused, Err(ServiceError::Rejected), "{before} {status}");
        assert_eq!(rig.gate.paused(), Some(Paused::Login));
        assert_eq!(rig.transport.sent(), before + 1);
        assert_eq!(rig.stops(), 1);
    }
}

#[tokio::test]
async fn a_search_whose_token_was_ended_early_is_asked_again_with_new_ones() {
    let rig = rig();
    rig.answer_token_flow();
    rig.answer(401, "");
    // Everything but the player page: the version is still known.
    for body in &token_flow(NOW_MS)[1..] {
        rig.answer(200, body);
    }
    rig.answer(200, &found(vec![hit(1)]));

    let songs = rig.ask("paper").await.unwrap();

    assert_eq!(titles(&songs), ["Song 1"]);
    assert_eq!(rig.transport.sent(), 9);
    assert_eq!(rig.gate.paused(), None);
    assert_eq!(rig.stops(), 0);
}

#[tokio::test]
async fn a_search_refused_with_new_tokens_too_stops_spotify() {
    let rig = rig();
    rig.answer_token_flow();
    rig.answer(401, "");
    for body in &token_flow(NOW_MS)[1..] {
        rig.answer(200, body);
    }
    rig.answer(401, "");

    assert_eq!(rig.ask("paper").await, Err(ServiceError::Rejected));

    assert_eq!(rig.transport.sent(), 9);
    assert_eq!(rig.gate.paused(), Some(Paused::Login));
    assert_eq!(rig.stops(), 1);
}

#[tokio::test]
async fn an_anonymous_token_is_a_refused_sign_in() {
    let rig = rig();
    rig.answer_some_of_the_flow(2);
    rig.answer(
        200,
        r#"{"accessToken":"x","accessTokenExpirationTimestampMs":1,"isAnonymous":true}"#,
    );

    assert_eq!(rig.ask("paper").await, Err(ServiceError::Rejected));
    assert_eq!(rig.gate.paused(), Some(Paused::Login));
}

#[tokio::test]
async fn a_challenge_of_any_kind_stops_spotify() {
    // The client token, a refusal of a request without credentials, and a
    // redirect to a challenge page.
    let challenged = [
        (
            3,
            reply(200, r#"{"response_type":"RESPONSE_CHALLENGES_RESPONSE"}"#),
        ),
        (0, reply(403, "")),
        (1, reply(401, "")),
        (3, reply(403, "")),
        (
            4,
            Response {
                location: Some("https://challenge.spotify.com/c/x".to_owned()),
                ..reply(302, "")
            },
        ),
    ];
    for (before, answer) in challenged {
        let rig = rig();
        rig.answer_some_of_the_flow(before);
        rig.transport.answer(Ok(answer));

        let refused = rig.ask("paper").await;

        assert_eq!(refused, Err(ServiceError::Blocked), "{before}");
        assert_eq!(rig.gate.paused(), Some(Paused::Login));
        assert_eq!(rig.transport.sent(), before + 1);
        assert_eq!(rig.stops(), 1);
    }
}

#[tokio::test]
async fn a_stopped_gate_lets_no_search_out() {
    let rig = rig();
    rig.gate.stop(StopReason::Challenge);

    assert_eq!(rig.ask("paper").await, Err(ServiceError::Blocked));

    assert_eq!(rig.transport.sent(), 0);
    // The stop was not the search's.
    assert_eq!(rig.stops(), 0);
}

#[tokio::test]
async fn a_stop_during_the_sign_in_sends_nothing_more() {
    let rig = rig();
    rig.answer_some_of_the_flow(1);
    let held = rig.transport.hold();
    let login = login();
    let search = rig.search.search_results(&login, "paper", || true);
    let stop = async {
        while rig.transport.sent() < 2 {
            tokio::task::yield_now().await;
        }
        rig.gate.stop(StopReason::Challenge);
        let [_, server_time, ..] = token_flow(NOW_MS);
        held.send(Ok(reply(200, &server_time))).unwrap();
    };

    let (outcome, ()) = tokio::join!(search, stop);

    assert_eq!(outcome, Err(ServiceError::Blocked));
    assert_eq!(rig.transport.sent(), 2);
}

#[tokio::test]
async fn a_failed_search_is_not_retried_and_the_next_one_waits_longer_each_time() {
    let rig = rig();
    rig.answer_token_flow();
    rig.answer(500, "");

    assert_eq!(rig.ask("paper").await, Err(ServiceError::Unexpected));
    assert_eq!(rig.transport.sent(), 5);
    // Nothing of it is kept, and it stops nothing.
    assert_eq!(rig.search.cached_results(1, "paper"), Ok(None));
    assert_eq!(rig.gate.paused(), None);

    // The tokens are asked for anew after a failure.
    rig.answer_token_flow();
    rig.answer(500, "");
    assert_eq!(rig.ask("paper").await, Err(ServiceError::Unexpected));
    rig.answer_token_flow();
    rig.answer(200, &found(Vec::new()));
    rig.ask("paper").await.unwrap();

    assert_eq!(
        rig.clock.slept(),
        [Duration::from_secs(2), Duration::from_secs(4)]
    );
}

#[tokio::test]
async fn no_connection_says_so() {
    let rig = rig();
    rig.transport.answer(Err(TransportError::Connect));

    assert_eq!(rig.ask("paper").await, Err(ServiceError::Offline));
}

#[tokio::test]
async fn an_unknown_persisted_query_ends_search_at_once_and_not_playback() {
    for status in [200, 400, 412] {
        let rig = rig();
        rig.answer_token_flow();
        rig.answer(200, &found(vec![hit(1)]));
        let kept = rig.ask("kept").await.unwrap();
        rig.answer(status, QUERY_NOT_FOUND);

        let outcome = rig.ask("paper").await;

        assert_eq!(outcome, Err(ServiceError::Changed), "{status}");
        // No retry, and nothing more is sent.
        assert_eq!(rig.ask("paper").await, Err(ServiceError::Changed));
        assert_eq!(rig.ask("tide").await, Err(ServiceError::Changed));
        assert_eq!(rig.transport.sent(), 6);
        assert_eq!(rig.ask("kept").await, Ok(kept));
        assert_eq!(rig.gate.paused(), None);
        assert_eq!(rig.stops(), 0);
    }
}

#[tokio::test]
async fn a_rejected_totp_version_ends_search_at_once() {
    for (status, body) in [(400, TOTP_REJECTED), (200, TOTP_VERSION_EXPIRED)] {
        let rig = rig();
        rig.answer_some_of_the_flow(2);
        rig.answer(status, body);

        let outcome = rig.ask("paper").await;

        assert_eq!(outcome, Err(ServiceError::Changed), "{status}");
        assert_eq!(rig.ask("tide").await, Err(ServiceError::Changed));
        assert_eq!(rig.transport.sent(), 3);
        assert_eq!(rig.gate.paused(), None);
        assert_eq!(rig.stops(), 0);
    }
}

#[tokio::test]
async fn a_400_from_any_other_request_stays_unexpected() {
    for before in [0, 1, 3, 4] {
        let rig = rig();
        rig.answer_some_of_the_flow(before);
        rig.answer(400, "");

        let outcome = rig.ask("paper").await;

        assert_eq!(outcome, Err(ServiceError::Unexpected), "{before}");
    }
}

/// One search that gets the token flow and then an answer nobody can read.
async fn unreadable(rig: &Rig, query: &str) -> Result<Parsed, ServiceError> {
    rig.answer_token_flow();
    rig.answer(500, "");
    rig.ask(query).await
}

#[tokio::test]
async fn three_unexpected_answers_in_a_row_pause_search_and_not_playback() {
    let rig = rig();
    rig.answer_token_flow();
    rig.answer(200, &found(vec![hit(1)]));
    rig.ask("kept").await.unwrap();

    // The tokens of the good search still stand, so only this one is asked.
    rig.answer(500, "");
    assert_eq!(rig.ask("one").await, Err(ServiceError::Unexpected));
    assert_eq!(unreadable(&rig, "two").await, Err(ServiceError::Unexpected));
    assert_eq!(
        unreadable(&rig, "three").await,
        Err(ServiceError::SearchPaused)
    );
    let sent = rig.transport.sent();

    assert_eq!(rig.ask("four").await, Err(ServiceError::SearchPaused));
    assert_eq!(
        rig.search.cached_results(1, "four"),
        Err(ServiceError::SearchPaused)
    );
    // A new sign-in does not end it.
    let other = Login {
        generation: 2,
        session: session("fake-other-sp-dc"),
    };
    assert_eq!(
        rig.search.search_results(&other, "five", || true).await,
        Err(ServiceError::SearchPaused)
    );
    assert_eq!(rig.transport.sent(), sent);
    // Playback goes on.
    assert_eq!(rig.gate.paused(), None);
    assert!(rig.gate.allows_start());
    assert_eq!(rig.stops(), 0);
}

#[tokio::test]
async fn an_answer_found_before_the_pause_is_still_shown() {
    let rig = rig();
    rig.answer_token_flow();
    rig.answer(200, &found(vec![hit(1)]));
    let kept = rig.ask("kept").await.unwrap();
    rig.answer(500, "");
    let _ = rig.ask("one").await;
    let _ = unreadable(&rig, "two").await;
    let _ = unreadable(&rig, "three").await;
    let sent = rig.transport.sent();

    assert_eq!(rig.ask("kept").await, Ok(kept));
    assert_eq!(rig.transport.sent(), sent);
}

#[tokio::test]
async fn a_search_that_works_starts_the_count_of_unexpected_answers_over() {
    let rig = rig();
    for query in ["one", "two"] {
        assert_eq!(unreadable(&rig, query).await, Err(ServiceError::Unexpected));
    }
    rig.answer_token_flow();
    rig.answer(200, &found(Vec::new()));
    rig.ask("good").await.unwrap();

    rig.answer(500, "");
    assert_eq!(rig.ask("three").await, Err(ServiceError::Unexpected));
    assert_eq!(
        unreadable(&rig, "four").await,
        Err(ServiceError::Unexpected)
    );
}

#[tokio::test]
async fn a_lost_connection_neither_counts_towards_the_pause_nor_clears_the_count() {
    let rig = rig();
    for query in ["one", "two"] {
        assert_eq!(unreadable(&rig, query).await, Err(ServiceError::Unexpected));
    }
    for failure in [TransportError::Connect, TransportError::Timeout] {
        rig.transport.answer(Err(failure));
        assert_eq!(rig.ask("lost").await, Err(ServiceError::Offline));
    }

    assert_eq!(
        unreadable(&rig, "three").await,
        Err(ServiceError::SearchPaused)
    );
}

#[tokio::test]
async fn a_search_that_got_no_answer_keeps_the_tokens() {
    for failure in [
        TransportError::Connect,
        TransportError::Timeout,
        TransportError::Other,
    ] {
        let rig = rig();
        rig.answer_token_flow();
        rig.transport.answer(Err(failure));
        assert_eq!(rig.ask("paper").await, Err(ServiceError::Offline));
        rig.answer(200, &found(Vec::new()));

        rig.ask("paper").await.unwrap();

        // The search alone: the cookie is not sent for a token again.
        assert_eq!(rig.transport.sent(), 6, "{failure}");
    }
}

#[tokio::test]
async fn a_relative_redirect_to_a_challenge_stops_spotify() {
    let rig = rig();
    rig.answer_token_flow();
    rig.transport.answer(Ok(Response {
        location: Some("/challenge/recaptcha".to_owned()),
        ..reply(302, "")
    }));

    assert_eq!(rig.ask("paper").await, Err(ServiceError::Blocked));

    assert_eq!(rig.gate.paused(), Some(Paused::Login));
    assert_eq!(rig.stops(), 1);
}

#[tokio::test]
async fn another_account_gets_neither_the_tokens_nor_the_answers() {
    let rig = rig();
    rig.answer_token_flow();
    rig.answer(200, &found(vec![hit(1)]));
    rig.ask("paper").await.unwrap();
    let other = Login {
        generation: 2,
        session: session("fake-other-sp-dc"),
    };

    assert_eq!(rig.search.cached_results(2, "paper"), Ok(None));
    rig.answer_token_flow();
    rig.answer(200, &found(vec![hit(2)]));
    let songs = rig.search.search_results(&other, "paper", || true).await;

    assert_eq!(titles(&songs.unwrap()), ["Song 2"]);
    assert_eq!(rig.transport.sent(), 10);
}
