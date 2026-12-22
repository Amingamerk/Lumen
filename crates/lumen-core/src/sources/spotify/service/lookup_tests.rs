//! The ISRC lookups matching asks for, and how long they keep the session.

use super::*;
use crate::library::SpotifyMeta;
use crate::sources::spotify::page::fake::id;
use crate::sources::spotify::testing::{CHANGED, TOTP_REJECTED};

const ISRC: &str = r#"{"gid":"00","external_id":[{"type":"isrc","id":"USUM71703861"}]}"#;

/// A finished import of songs 1 and 2, with the session still stored.
async fn imported() -> Fixture {
    let f = fixture();
    f.log_in();
    f.token_flow();
    f.page(2, &[1, 2]);
    f.no_playlists();
    f.spotify.run().await;
    assert_eq!(f.state(), ImportState::Done);
    f
}

fn found() -> Option<SpotifyMeta> {
    Some(SpotifyMeta {
        isrc: Some("USUM71703861".to_owned()),
        explicit: false,
    })
}

#[tokio::test]
async fn a_lookup_is_one_signed_request_and_its_answer_is_kept_for_good() {
    let f = imported().await;
    let imported = f.http.sent();
    f.ok(ISRC);

    assert_eq!(f.spotify.look_up(&id(1)).await, Ok(found()));

    // The import's tokens serve: one request more.
    assert_eq!(f.http.sent(), imported + 1);
    let url = f.http.urls().pop().unwrap();
    assert_eq!(
        url,
        "https://spclient.wg.spotify.com/metadata/4/track/\
         00000000000000000000000000000001?market=from_token"
    );
    assert_eq!(f.http.methods().pop(), Some("GET"));
    let headers = f.http.headers().pop().unwrap();
    let value = |name: &str| {
        let header = headers.iter().find(|(header, _)| *header == name);
        header.map(|(_, value)| value.clone())
    };
    assert_eq!(
        value("authorization").as_deref(),
        Some("Bearer FAKE-ACCESS")
    );
    assert_eq!(value("client-token").as_deref(), Some("FAKE-CLIENT"));
    assert_eq!(
        value("user-agent").as_deref(),
        Some("Mozilla/5.0 FakeAgent")
    );
    assert_eq!(value("cookie"), None);
    // Never asked twice, not even after a restart.
    assert_eq!(f.restarted().look_up(&id(1)).await, Ok(found()));
    assert_eq!(f.http.sent(), imported + 1);
}

#[tokio::test]
async fn the_session_stays_until_the_last_song_is_looked_up() {
    let f = imported().await;
    assert!(f.stored_secret().contains(COOKIE));
    let again = f.restarted();
    assert!(!again.restore());
    assert!(f.stored_secret().contains(COOKIE));

    // A new process asks for tokens of its own.
    f.token_flow();
    f.ok(ISRC);
    again.look_up(&id(1)).await.unwrap();
    assert!(f.stored_secret().contains(COOKIE));
    f.reply(404, "");
    assert_eq!(
        again.look_up(&id(2)).await,
        Ok(Some(SpotifyMeta::default()))
    );

    assert!(f.secrets.keys().is_empty());
    let sent = f.http.sent();
    assert_eq!(
        again.look_up(&id(2)).await,
        Ok(Some(SpotifyMeta::default()))
    );
    // Without a session there is nothing to ask with.
    assert_eq!(again.look_up("0000000000000000000009").await, Ok(None));
    assert_eq!(f.http.sent(), sent);
}

#[tokio::test]
async fn a_429_on_a_lookup_cools_the_gate_down_and_keeps_nothing() {
    let f = imported().await;
    f.http.answer(Ok(Response {
        status: 429,
        retry_after: Some("120".to_owned()),
        ..Response::default()
    }));

    let outcome = f.spotify.look_up(&id(1)).await;

    let Err(LookupError::CoolingDown { until_ms }) = outcome else {
        panic!("{outcome:?}");
    };
    assert!(until_ms >= NOW + 3_600_000);
    let sent = f.http.sent();
    assert!(matches!(
        f.spotify.look_up(&id(1)).await,
        Err(LookupError::CoolingDown { .. })
    ));
    assert_eq!(f.http.sent(), sent);
    f.clock.advance(Duration::from_secs(3_600));
    // The access token ran out during the hour.
    f.ok(SERVER_TIME);
    f.ok(token_until(false, NOW + 86_400_000));
    f.ok(ISRC);
    assert_eq!(f.spotify.look_up(&id(1)).await, Ok(found()));
    assert_eq!(f.http.sent(), sent + 3);
}

#[tokio::test]
async fn a_429_cools_the_library_gate_down_for_at_least_an_hour() {
    for (retry_after, secs) in [
        (None, 3_600),
        (Some("120"), 3_600),
        // A longer wait that Spotify asks for still wins.
        (Some("9000"), 9_000),
    ] {
        let f = imported().await;
        f.http.answer(Ok(Response {
            status: 429,
            retry_after: retry_after.map(str::to_owned),
            ..Response::default()
        }));

        let outcome = f.spotify.look_up(&id(1)).await;

        let until_ms = f.clock.wall_ms() + secs * 1_000;
        let cooling = Err(LookupError::CoolingDown { until_ms });
        assert_eq!(outcome, cooling, "{retry_after:?}");
        let sent = f.http.sent();
        assert_eq!(f.restarted().look_up(&id(1)).await, cooling);
        assert_eq!(f.http.sent(), sent);
    }
}

#[tokio::test]
async fn a_refused_lookup_expires_the_session() {
    let f = imported().await;
    f.refused_twice();

    assert_eq!(f.spotify.look_up(&id(1)).await, Err(LookupError::Expired));

    assert_eq!(f.state(), ImportState::Expired);
    assert!(!f.stored_secret().contains(COOKIE));
    let sent = f.http.sent();
    assert_eq!(f.spotify.look_up(&id(1)).await, Err(LookupError::Expired));
    let again = f.restarted();
    assert!(!again.restore());
    assert_eq!(again.status().state, ImportState::Expired);
    assert_eq!(f.http.sent(), sent);
}

#[tokio::test]
async fn lookups_that_keep_failing_pause_the_gate() {
    let f = imported().await;
    for _ in 0..3 {
        f.reply(500, "");
        let outcome = f.spotify.look_up(&id(1)).await;
        assert!(
            matches!(outcome, Err(LookupError::Unanswered(_))),
            "{outcome:?}"
        );
        // The token flow is asked for again after a failure.
        f.token_flow();
    }
    let sent = f.http.sent();

    assert_eq!(f.spotify.look_up(&id(1)).await, Err(LookupError::Paused));

    assert_eq!(f.http.sent(), sent);
}

#[tokio::test]
async fn a_lookup_that_meets_a_rejected_totp_version_says_that_spotify_changed() {
    let f = imported().await;
    // A new process asks for tokens of its own.
    let again = f.restarted();
    let before = f.http.sent();
    f.ok(web_page());
    f.ok(SERVER_TIME);
    f.reply(400, TOTP_REJECTED);

    let outcome = again.look_up(&id(1)).await;

    assert_eq!(outcome, Err(LookupError::Failed(CHANGED.to_owned())));
    assert_eq!(f.http.sent(), before + 3);
    assert!(f.stored_secret().contains(COOKIE));
}

#[tokio::test]
async fn a_new_sign_in_after_a_lookup_expired_is_only_saved() {
    let f = imported().await;
    f.refused_twice();
    assert_eq!(f.spotify.look_up(&id(1)).await, Err(LookupError::Expired));
    let again = f.restarted();
    assert!(!again.restore());
    assert!(again.needs_login());
    let sent = f.http.sent();

    let attempt = again.begin_login();
    assert!(again.complete_login(attempt, &session(COOKIE)).unwrap());
    again.run().await;

    // The import is finished: nothing of it is read again.
    assert_eq!(f.http.sent(), sent);
    assert_eq!(again.status().state, ImportState::Done);
    assert!(f.library.spotify_import().unwrap().unwrap().finished);
    assert!(f.stored_secret().contains(COOKIE));
    f.token_flow();
    f.ok(ISRC);
    assert_eq!(again.look_up(&id(1)).await, Ok(found()));
}

#[tokio::test]
async fn the_status_says_while_the_sign_in_is_kept_for_lookups() {
    let f = fixture();
    f.log_in();
    // An unfinished import is what the sign-in is for.
    assert!(!f.spotify.status().sign_in_kept);
    f.token_flow();
    f.page(2, &[1, 2]);
    f.no_playlists();
    f.spotify.run().await;
    assert!(f.heard.lock().unwrap().last().unwrap().sign_in_kept);

    f.ok(ISRC);
    f.spotify.look_up(&id(1)).await.unwrap();
    assert!(f.spotify.status().sign_in_kept);
    f.ok(ISRC);
    f.spotify.look_up(&id(2)).await.unwrap();

    // Told as soon as it is gone.
    let last = f.heard.lock().unwrap().last().cloned().unwrap();
    assert!(!last.sign_in_kept);
    assert_eq!(last.state, ImportState::Done);
    assert!(f.secrets.keys().is_empty());
}

#[tokio::test]
async fn cancelling_forgets_the_session_the_lookups_would_use() {
    let f = imported().await;
    f.spotify.cancel().unwrap();
    let sent = f.http.sent();

    assert_eq!(f.spotify.look_up(&id(1)).await, Ok(None));

    assert!(f.secrets.keys().is_empty());
    assert_eq!(f.http.sent(), sent);
}

#[tokio::test]
async fn a_lookup_refused_once_is_asked_again_with_new_tokens() {
    let f = imported().await;
    let sent = f.http.sent();
    f.reply(401, "");
    f.new_tokens();
    f.ok(ISRC);

    assert_eq!(f.spotify.look_up(&id(1)).await, Ok(found()));

    assert_eq!(f.http.sent(), sent + 5);
    assert!(f.stored_secret().contains(COOKIE));
    assert_eq!(f.state(), ImportState::Done);
}

#[tokio::test]
async fn a_lookup_that_cannot_read_the_session_fails_instead_of_passing_for_signed_out() {
    let f = imported().await;
    let sent = f.http.sent();
    f.credentials_readable(false);

    let outcome = f.spotify.look_up(&id(1)).await;

    let message = "Lumen could not read the Spotify sign-in".to_owned();
    assert_eq!(outcome, Err(LookupError::Failed(message)));
    assert_eq!(f.http.sent(), sent);
}
