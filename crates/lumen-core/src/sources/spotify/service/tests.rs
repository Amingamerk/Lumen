use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;
use crate::library::testing::library_at;
use crate::secrets::ChunkedSecret;
use crate::secrets::fake::MemoryStore;
use crate::sources::spotify::page::fake::{item, page};
use crate::sources::spotify::session::fake::session;
use crate::sources::spotify::testing::{
    CHANGED, QUERY_NOT_FOUND, TOTP_REJECTED, TOTP_VERSION_EXPIRED,
};
use crate::sources::youtube::testing::{FakeClock, FakeTransport, TempDir};
use crate::sources::youtube::{Response, TransportError};

const NOW: u64 = 1_700_000_000_000;
const COOKIE: &str = "fake-sp-dc-value";

type Service = Spotify<MemoryStore, FakeTransport, FakeClock>;
type Heard = Arc<Mutex<Vec<ImportStatus>>>;

struct Fixture {
    dir: TempDir,
    clock: FakeClock,
    http: FakeTransport,
    secrets: MemoryStore,
    library: Arc<Library>,
    heard: Heard,
    spotify: Service,
}

fn service(
    secrets: &MemoryStore,
    http: &FakeTransport,
    clock: &FakeClock,
    library: &Arc<Library>,
    dir: &TempDir,
    heard: &Heard,
) -> Service {
    let sink = Arc::clone(heard);
    Spotify::new(
        secrets.clone(),
        http.clone(),
        clock.clone(),
        Arc::clone(library),
        dir.path().join("spotify-gate.json"),
        move |status| sink.lock().unwrap().push(status),
    )
}

fn fixture() -> Fixture {
    let dir = TempDir::new();
    let clock = FakeClock::at(NOW);
    let http = FakeTransport::default();
    let secrets = MemoryStore::default();
    let library = Arc::new(library_at(&dir.path().join("lumen.db")).0);
    let heard = Heard::default();
    let spotify = service(&secrets, &http, &clock, &library, &dir, &heard);
    Fixture {
        dir,
        clock,
        http,
        secrets,
        library,
        heard,
        spotify,
    }
}

impl Fixture {
    fn reply(&self, status: u16, body: impl Into<String>) {
        self.http.answer(Ok(Response {
            status,
            body: body.into(),
            ..Response::default()
        }));
    }

    fn ok(&self, body: impl Into<String>) {
        self.reply(200, body);
    }

    /// The four replies of the token flow.
    fn token_flow(&self) {
        self.ok(web_page());
        self.ok(SERVER_TIME);
        self.ok(token(false));
        self.ok(CLIENT_TOKEN);
    }

    fn page(&self, total: usize, songs: &[u32]) {
        self.ok(page(total, songs.iter().map(|&n| item(n)).collect()));
    }

    /// The reply that ends an import: an account with no playlists.
    fn no_playlists(&self) {
        self.ok(NO_PLAYLISTS);
    }

    fn log_in(&self) {
        let attempt = self.spotify.begin_login();
        let stored = self.spotify.complete_login(attempt, &session(COOKIE));
        assert!(stored.unwrap());
    }

    fn titles(&self) -> Vec<String> {
        let slice = self.library.spotify_slice(0, 200).unwrap();
        slice.tracks.into_iter().map(|row| row.title).collect()
    }

    fn state(&self) -> ImportState {
        self.spotify.status().state
    }

    /// The same app started again.
    fn restarted(&self) -> Service {
        service(
            &self.secrets,
            &self.http,
            &self.clock,
            &self.library,
            &self.dir,
            &self.heard,
        )
    }

    fn stored_secret(&self) -> String {
        let secret = ChunkedSecret::new(self.secrets.clone()).load().unwrap();
        String::from_utf8(secret.unwrap_or_default()).unwrap()
    }

    /// The offsets of the library pages asked for.
    fn offsets(&self) -> Vec<u64> {
        self.http
            .bodies()
            .iter()
            .filter_map(|body| serde_json::from_str::<serde_json::Value>(body).ok())
            .filter_map(|body| body["variables"]["offset"].as_u64())
            .collect()
    }

    /// Takes away the table the import's progress is read from.
    fn break_library(&self) {
        rusqlite::Connection::open(self.dir.path().join("lumen.db"))
            .unwrap()
            .execute_batch("ALTER TABLE spotify_import RENAME TO hidden")
            .unwrap();
    }

    fn slept(&self) -> Duration {
        self.clock.slept().iter().sum()
    }
}

const NO_PLAYLISTS: &str = r#"{"data":{"me":{"libraryV3":{"totalCount":0,"items":[]}}}}"#;
const SERVER_TIME: &str = r#"{"serverTime":1700000000}"#;
const CLIENT_TOKEN: &str = r#"{"response_type":"RESPONSE_GRANTED_TOKEN_RESPONSE",
    "granted_token":{"token":"FAKE-CLIENT","refresh_after_seconds":1000000,
    "domains":[{"domain":"spotify.com"}]}}"#;

fn web_page() -> String {
    use base64::Engine as _;
    let config =
        base64::engine::general_purpose::STANDARD.encode(r#"{"clientVersion":"1.2.3.fake"}"#);
    format!(r#"<html><script id="appServerConfig" type="text/plain">{config}</script></html>"#)
}

fn token(anonymous: bool) -> String {
    token_until(anonymous, NOW + 3_600_000)
}

fn token_until(anonymous: bool, expires_at_ms: u64) -> String {
    format!(
        r#"{{"clientId":"abc","accessToken":"FAKE-ACCESS","accessTokenExpirationTimestampMs":{expires_at_ms},"isAnonymous":{anonymous}}}"#
    )
}

#[tokio::test]
async fn two_pages_become_library_rows_in_spotifys_order() {
    let f = fixture();
    f.log_in();
    f.token_flow();
    f.page(3, &[3, 1]);
    f.page(3, &[2]);
    f.no_playlists();

    f.spotify.run().await;

    assert_eq!(f.titles(), ["Song 3", "Song 1", "Song 2"]);
    assert_eq!(f.offsets(), [0, 2, 0]);
    let status = f.spotify.status();
    assert_eq!(status.state, ImportState::Done);
    assert_eq!(
        (status.imported, status.read, status.total),
        (3, 3, Some(3))
    );
    // Progress is heard after each page, and the end.
    let heard = f.heard.lock().unwrap();
    let counts: Vec<usize> = heard.iter().map(|status| status.imported).collect();
    assert!(counts.contains(&2), "{counts:?}");
    assert_eq!(heard.last(), Some(&status));
    assert!(
        heard
            .windows(2)
            .all(|two| two[0].revision < two[1].revision)
    );
}

#[tokio::test]
async fn requests_are_the_web_players_paced_and_carry_one_identity() {
    let f = fixture();
    f.log_in();
    f.token_flow();
    f.page(2, &[1]);
    f.page(2, &[2]);
    f.no_playlists();

    f.spotify.run().await;

    let urls = f.http.urls();
    let starts = [
        "https://open.spotify.com/",
        "https://open.spotify.com/api/server-time",
        "https://open.spotify.com/api/token?reason=init&productType=web-player&totp=",
        "https://clienttoken.spotify.com/v1/clienttoken",
        "https://api-partner.spotify.com/pathfinder/v2/query",
        "https://api-partner.spotify.com/pathfinder/v2/query",
        "https://api-partner.spotify.com/pathfinder/v2/query",
    ];
    assert_eq!(urls.len(), starts.len());
    for (url, start) in urls.iter().zip(starts) {
        assert!(url.starts_with(start), "{url}");
    }
    assert_eq!(
        f.http.methods(),
        ["GET", "GET", "GET", "POST", "POST", "POST", "POST"]
    );
    assert!(urls[2].ends_with("&totpVer=61"));
    let headers = f.http.headers();
    let value = |at: usize, name: &str| {
        headers[at]
            .iter()
            .find(|(header, _)| *header == name)
            .map(|(_, value)| value.as_str())
    };
    for at in 0..urls.len() {
        assert_eq!(value(at, "user-agent"), Some("Mozilla/5.0 FakeAgent"));
        assert_eq!(
            value(at, "accept-language"),
            Some("da-DK,da;q=0.9,en-US;q=0.8")
        );
        // The cookie goes to the token endpoint and nowhere else.
        let cookie = (at == 2).then(|| format!("sp_dc={COOKIE}"));
        assert_eq!(value(at, "cookie"), cookie.as_deref(), "request {at}");
    }
    for at in 4..urls.len() {
        assert_eq!(value(at, "authorization"), Some("Bearer FAKE-ACCESS"));
        assert_eq!(value(at, "client-token"), Some("FAKE-CLIENT"));
        assert_eq!(value(at, "app-platform"), Some("WebPlayer"));
        assert_eq!(value(at, "spotify-app-version"), Some("1.2.3.fake"));
    }
    // A second between any two requests, and longer between two pages.
    assert!(f.slept() >= Duration::from_secs(5), "{:?}", f.slept());
}

#[tokio::test]
async fn a_429_pauses_the_import_and_it_goes_on_after_the_cool_down() {
    let f = fixture();
    f.log_in();
    f.token_flow();
    f.page(2, &[1]);
    f.http.answer(Ok(Response {
        status: 429,
        retry_after: Some("120".to_owned()),
        ..Response::default()
    }));
    // The access token ran out during the hour.
    f.ok(SERVER_TIME);
    f.ok(token_until(false, NOW + 86_400_000));
    f.page(2, &[2]);
    f.no_playlists();

    f.spotify.run().await;

    assert_eq!(f.titles(), ["Song 1", "Song 2"]);
    assert_eq!(f.offsets(), [0, 1, 1, 0]);
    assert_eq!(f.state(), ImportState::Done);
    let until = f
        .heard
        .lock()
        .unwrap()
        .iter()
        .find_map(|status| match status.state {
            ImportState::CoolingDown { until_ms } => Some(until_ms),
            _ => None,
        })
        .expect("the cool-down was announced");
    assert!(until >= NOW + 3_600_000);
    assert!(f.slept() >= Duration::from_secs(3_600), "{:?}", f.slept());
}

const SLOWED_DOWN: &str = "Spotify asked Lumen to slow down 3 times; try again later";

/// An expiry that outlasts every cool-down of a test.
const LASTING: u64 = NOW + 30 * 86_400_000;

impl Fixture {
    /// As [`Self::token_flow`], with an access token that lasts.
    fn lasting_token_flow(&self) {
        self.ok(web_page());
        self.ok(SERVER_TIME);
        self.ok(token_until(false, LASTING));
        self.ok(CLIENT_TOKEN);
    }
}

#[tokio::test]
async fn the_third_cool_down_of_a_run_stops_the_import_with_what_it_has() {
    let f = fixture();
    f.log_in();
    f.lasting_token_flow();
    f.page(3, &[1]);
    for _ in 0..3 {
        f.reply(429, "");
    }

    f.spotify.run().await;

    let message = SLOWED_DOWN.to_owned();
    assert_eq!(f.state(), ImportState::Stopped { message });
    assert_eq!(f.http.sent(), 8);
    assert_eq!(f.titles(), ["Song 1"]);
    // Two were waited out. Nothing is held, and nothing starts it again.
    let waited = f.slept();
    assert!((7_200..10_800).contains(&waited.as_secs()), "{waited:?}");
    assert!(f.spotify.turn.try_lock().is_ok());
    assert!(!f.spotify.can_update_quietly());
    // The next start goes on with it, as the user can by hand.
    assert!(f.restarted().restore());

    // That run has a count of its own: it waits out the third, and one more.
    f.lasting_token_flow();
    f.reply(429, "");
    f.page(3, &[2]);
    f.page(3, &[3]);
    f.no_playlists();
    f.spotify.run().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.titles(), ["Song 1", "Song 2", "Song 3"]);
}

#[tokio::test]
async fn a_re_import_asks_for_a_new_login_and_adds_nothing_twice() {
    let f = fixture();
    for _ in 0..2 {
        assert!(f.spotify.needs_login());
        f.log_in();
        assert!(!f.spotify.needs_login());
        f.token_flow();
        f.page(2, &[1, 2]);
        f.no_playlists();
        f.spotify.run().await;
    }

    assert_eq!(f.titles(), ["Song 1", "Song 2"]);
    assert_eq!(f.spotify.status().imported, 2);
}

#[tokio::test]
async fn the_session_is_forgotten_when_no_work_is_pending() {
    let f = fixture();
    f.log_in();
    assert!(f.stored_secret().contains(COOKIE));
    f.token_flow();
    // Nothing on it can be looked up later.
    f.page(1, &[]);
    f.no_playlists();

    f.spotify.run().await;

    assert!(f.secrets.keys().is_empty());
    assert!(f.spotify.needs_login());
    // Running again has nothing to do and sends nothing.
    let sent = f.http.sent();
    f.spotify.run().await;
    assert_eq!(f.http.sent(), sent);
    assert_eq!(f.state(), ImportState::Done);
}

#[tokio::test]
async fn a_restart_keeps_the_session_only_while_an_import_is_unfinished() {
    let f = fixture();
    f.log_in();
    f.token_flow();
    f.page(2, &[1]);
    f.reply(500, "");
    f.spotify.run().await;
    assert!(matches!(f.state(), ImportState::Stopped { .. }));

    let again = f.restarted();
    assert!(again.restore());
    f.token_flow();
    f.page(2, &[2]);
    f.no_playlists();
    again.run().await;

    assert_eq!(f.offsets(), [0, 1, 1, 0]);
    assert_eq!(f.titles(), ["Song 1", "Song 2"]);
    for song in [1, 2] {
        f.library
            .give_up_matching(&crate::sources::spotify::page::fake::id(song))
            .unwrap();
    }

    // A session left behind with nothing to do is removed at the next start.
    ChunkedSecret::new(f.secrets.clone())
        .save(&serde_json::to_vec(&session(COOKIE)).unwrap())
        .unwrap();
    assert!(!f.restarted().restore());
    assert!(f.secrets.keys().is_empty());
}

#[tokio::test]
async fn a_failure_stops_without_a_retry_and_keeps_the_session_for_a_resume() {
    for failure in [
        Ok(Response {
            status: 500,
            ..Response::default()
        }),
        Ok(Response {
            status: 200,
            body: "<html>".to_owned(),
            ..Response::default()
        }),
        Err(TransportError::Timeout),
    ] {
        let f = fixture();
        f.log_in();
        f.token_flow();
        f.http.answer(failure);

        f.spotify.run().await;

        assert!(matches!(f.state(), ImportState::Stopped { .. }));
        assert_eq!(f.http.sent(), 5);
        assert!(!f.spotify.needs_login());
    }
}

#[tokio::test]
async fn a_refused_session_is_marked_expired_and_never_sent_again() {
    for (status, body) in [
        (401, String::new()),
        (403, String::new()),
        (200, token(true)),
    ] {
        let f = fixture();
        f.log_in();
        f.ok(web_page());
        f.ok(SERVER_TIME);
        f.reply(status, body);

        f.spotify.run().await;

        assert_eq!(f.state(), ImportState::Expired);
        assert_eq!(f.http.sent(), 3);
        assert!(!f.stored_secret().contains(COOKIE));
        assert!(f.stored_secret().contains(r#""expired":true"#));
        assert!(f.spotify.needs_login());
        f.spotify.run().await;
        let again = f.restarted();
        assert!(!again.restore());
        assert_eq!(again.status().state, ImportState::Expired);
        assert_eq!(f.http.sent(), 3);
    }
}

#[tokio::test]
async fn a_new_login_goes_on_where_an_expired_import_stood() {
    let f = fixture();
    f.log_in();
    f.token_flow();
    f.page(2, &[1]);
    f.refused_twice();
    f.spotify.run().await;

    f.log_in();
    f.token_flow();
    f.page(2, &[2]);
    f.no_playlists();
    f.spotify.run().await;

    assert_eq!(f.offsets(), [0, 1, 1, 1, 0]);
    assert_eq!(f.state(), ImportState::Done);
}

#[tokio::test]
async fn a_challenge_pauses_the_import_until_the_user_resumes_it() {
    let f = fixture();
    f.log_in();
    f.ok(web_page());
    f.ok(SERVER_TIME);
    f.ok(token(false));
    f.ok(r#"{"response_type":"RESPONSE_CHALLENGES_RESPONSE"}"#);

    f.spotify.run().await;

    assert_eq!(f.state(), ImportState::Paused);
    f.spotify.run().await;
    assert_eq!(f.http.sent(), 4);
    assert_eq!(f.state(), ImportState::Paused);

    // Resume keeps the cool-down, which the import waits out.
    f.spotify.resume();
    f.token_flow();
    f.page(1, &[1]);
    f.no_playlists();
    f.spotify.run().await;

    assert_eq!(f.state(), ImportState::Done);
    assert!(f.slept() >= Duration::from_secs(60), "{:?}", f.slept());
}

#[tokio::test]
async fn cancelling_forgets_the_session_and_stops_a_running_import() {
    let f = fixture();
    f.log_in();
    f.token_flow();
    let held = f.http.hold();

    let cancel = async {
        while f.http.sent() < 5 {
            tokio::task::yield_now().await;
        }
        f.spotify.cancel().unwrap();
        let reply = Response {
            status: 200,
            body: page(1, vec![item(1)]),
            ..Response::default()
        };
        held.send(Ok(reply)).unwrap();
    };
    tokio::join!(f.spotify.run(), cancel);

    assert!(f.titles().is_empty());
    assert!(f.secrets.keys().is_empty());
    assert_eq!(f.state(), ImportState::Idle);
    assert!(!f.restarted().restore());
}

#[test]
fn a_login_that_was_replaced_or_cancelled_stores_nothing() {
    let f = fixture();
    let first = f.spotify.begin_login();
    let second = f.spotify.begin_login();
    assert!(!f.spotify.complete_login(first, &session(COOKIE)).unwrap());
    f.spotify.cancel().unwrap();
    assert!(!f.spotify.complete_login(second, &session(COOKIE)).unwrap());

    assert!(f.secrets.keys().is_empty());
    assert_eq!(f.library.spotify_import().unwrap(), None);
}

#[test]
fn a_login_that_cannot_be_saved_can_still_be_reported() {
    let f = fixture();
    *f.secrets.fail_set_of.lock().unwrap() = Some("manifest".to_owned());
    let attempt = f.spotify.begin_login();

    let stored = f.spotify.complete_login(attempt, &session(COOKIE));

    assert!(stored.is_err());
    assert!(f.spotify.fail_login(attempt, "not saved"));
    let message = "not saved".to_owned();
    assert_eq!(f.state(), ImportState::Stopped { message });
    assert!(f.secrets.keys().is_empty());
    // One that was replaced has nothing to say.
    f.spotify.begin_login();
    assert!(!f.spotify.fail_login(attempt, "late"));
}

fn changed() -> ImportState {
    ImportState::Stopped {
        message: CHANGED.to_owned(),
    }
}

#[tokio::test]
async fn a_rejected_totp_version_stops_at_once_and_keeps_the_sign_in() {
    for (status, body) in [(400, TOTP_REJECTED), (200, TOTP_VERSION_EXPIRED)] {
        let f = fixture();
        f.log_in();
        f.ok(web_page());
        f.ok(SERVER_TIME);
        f.reply(status, body);

        f.spotify.run().await;

        assert_eq!(f.state(), changed(), "{status}");
        assert_eq!(f.http.sent(), 3);
        assert!(f.stored_secret().contains(COOKIE));
        assert!(!f.spotify.needs_login());
    }
}

#[tokio::test]
async fn an_unknown_persisted_query_stops_at_once() {
    for status in [200, 400, 412] {
        let f = fixture();
        f.log_in();
        f.token_flow();
        f.reply(status, QUERY_NOT_FOUND);

        f.spotify.run().await;

        assert_eq!(f.state(), changed(), "{status}");
        assert_eq!(f.http.sent(), 5);
    }
}

#[tokio::test]
async fn the_pause_after_repeated_tries_does_not_hide_that_spotify_changed() {
    let f = fixture();
    f.log_in();
    for attempt in 1..=3 {
        f.token_flow();
        f.reply(412, QUERY_NOT_FOUND);
        f.spotify.run().await;
        assert_eq!(f.state(), changed(), "attempt {attempt}");
    }
    assert!(f.spotify.paused());
}

#[tokio::test]
async fn the_same_status_without_an_unknown_query_stays_unexpected() {
    let f = fixture();
    f.log_in();
    f.token_flow();
    f.reply(412, r#"{"errors":[{"message":"other"}]}"#);

    f.spotify.run().await;

    let message = "Spotify did not answer as expected".to_owned();
    assert_eq!(f.state(), ImportState::Stopped { message });
}

#[tokio::test]
async fn a_refusal_of_a_request_without_the_cookie_pauses_and_keeps_the_session() {
    // The player page, the server time and the client token.
    for refused in [0, 1, 3] {
        for status in [401, 403] {
            let f = fixture();
            f.log_in();
            let before = [web_page(), SERVER_TIME.to_owned(), token(false)];
            for body in before.into_iter().take(refused) {
                f.ok(body);
            }
            f.reply(status, "");

            f.spotify.run().await;

            assert_eq!(f.state(), ImportState::Paused, "{refused} {status}");
            assert!(f.stored_secret().contains(COOKIE));
            assert!(!f.spotify.needs_login());
            // Backed off like a bot check: a resume waits before it sends.
            f.spotify.resume();
            f.token_flow();
            f.page(1, &[1]);
            f.no_playlists();
            f.spotify.run().await;
            assert!(f.slept() >= Duration::from_secs(60), "{:?}", f.slept());
        }
    }
}

#[tokio::test]
async fn pages_that_keep_failing_pause_although_the_token_flow_works() {
    let f = fixture();
    f.log_in();
    for attempt in 1..=3 {
        f.token_flow();
        f.reply(500, "");
        f.spotify.run().await;
        let paused = f.state() == ImportState::Paused;
        assert_eq!(paused, attempt == 3, "attempt {attempt}: {:?}", f.state());
    }
    f.spotify.run().await;
    assert_eq!(f.http.sent(), 15);
}

#[tokio::test]
async fn a_second_run_asked_for_during_a_failing_one_does_not_retry_it() {
    let f = fixture();
    f.log_in();
    f.token_flow();
    let held = f.http.hold();

    let fail = async {
        while f.http.sent() < 5 {
            tokio::task::yield_now().await;
        }
        let reply = Response {
            status: 500,
            ..Response::default()
        };
        held.send(Ok(reply)).unwrap();
    };
    tokio::join!(f.spotify.run(), f.spotify.run(), fail);

    assert_eq!(f.http.sent(), 5);
    assert!(matches!(f.state(), ImportState::Stopped { .. }));
    // Asked for afterwards, it goes on.
    f.token_flow();
    f.page(1, &[1]);
    f.no_playlists();
    f.spotify.run().await;
    assert_eq!(f.state(), ImportState::Done);
}

#[tokio::test]
async fn a_run_asked_for_while_a_replaced_one_winds_down_still_runs() {
    let f = fixture();
    f.log_in();
    f.token_flow();
    let held = f.http.hold();

    let replace = async {
        while f.http.sent() < 5 {
            tokio::task::yield_now().await;
        }
        f.log_in();
        f.token_flow();
        f.page(1, &[1]);
        f.no_playlists();
        let stale = Response {
            status: 200,
            body: page(1, vec![item(9)]),
            ..Response::default()
        };
        held.send(Ok(stale)).unwrap();
    };
    let second = async {
        while f.http.sent() < 5 {
            tokio::task::yield_now().await;
        }
        f.spotify.run().await;
    };
    tokio::join!(f.spotify.run(), replace, second);

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.titles(), ["Song 1"]);
}

#[tokio::test]
async fn a_library_that_cannot_be_read_stops_the_import_and_keeps_the_session() {
    let f = fixture();
    f.log_in();
    f.break_library();

    assert!(!f.spotify.needs_login());
    f.spotify.run().await;
    assert!(matches!(f.state(), ImportState::Stopped { .. }));
    assert!(f.stored_secret().contains(COOKIE));

    let again = f.restarted();
    assert!(!again.restore());
    assert!(matches!(again.status().state, ImportState::Stopped { .. }));
    assert!(f.stored_secret().contains(COOKIE));
    assert_eq!(f.http.sent(), 0);
}

/// Mirrored in `src/lib/ipc.ts`.
#[test]
fn the_status_has_the_shape_the_ui_expects() {
    let status = |state| ImportStatus {
        revision: 2,
        state,
        imported: 1,
        read: 3,
        total: Some(5),
        playlists: Some(PlaylistProgress { done: 1, total: 2 }),
        sign_in_kept: true,
        update: false,
        updatable: false,
        changes: None,
    };

    assert_eq!(
        serde_json::to_value(status(ImportState::CoolingDown { until_ms: 9 })).unwrap(),
        serde_json::json!({
            "revision": 2, "state": "coolingDown", "untilMs": 9, "imported": 1, "read": 3, "total": 5,
            "playlists": {"done": 1, "total": 2}, "signInKept": true,
            "update": false, "updatable": false, "changes": null
        })
    );
    let stopped = ImportState::Stopped {
        message: "why".to_owned(),
    };
    assert_eq!(
        serde_json::to_value(status(stopped)).unwrap()["message"],
        "why"
    );
}

mod launch;
#[path = "lookup_tests.rs"]
mod lookup;
mod playlists;
mod pull;
mod update;

impl Fixture {
    /// The replies that replace the access token and the client token.
    fn new_tokens(&self) {
        self.ok(SERVER_TIME);
        self.ok(token(false));
        self.ok(CLIENT_TOKEN);
    }

    /// A 401, the new tokens it asks for, and a 401 with those too.
    fn refused_twice(&self) {
        self.reply(401, "");
        self.new_tokens();
        self.reply(401, "");
    }
}

#[tokio::test]
async fn a_page_refused_once_is_asked_again_with_new_tokens() {
    let f = fixture();
    f.log_in();
    f.token_flow();
    f.reply(401, "");
    f.new_tokens();
    f.page(1, &[1]);
    f.no_playlists();

    f.spotify.run().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.titles(), ["Song 1"]);
    assert_eq!(f.offsets(), [0, 0, 0]);
    assert_eq!(f.http.sent(), 10);
    assert!(f.stored_secret().contains(COOKIE));
}

#[tokio::test]
async fn a_page_refused_with_new_tokens_too_expires_the_session() {
    let f = fixture();
    f.log_in();
    f.token_flow();
    f.refused_twice();

    f.spotify.run().await;

    assert_eq!(f.state(), ImportState::Expired);
    assert!(!f.stored_secret().contains(COOKIE));
    assert_eq!(f.http.sent(), 9);
}

#[tokio::test]
async fn a_forbidden_page_is_not_retried() {
    let f = fixture();
    f.log_in();
    f.token_flow();
    f.reply(403, "");

    f.spotify.run().await;

    assert_eq!(f.state(), ImportState::Expired);
    assert_eq!(f.http.sent(), 5);
}

impl Fixture {
    /// Whether Credential Manager answers reads.
    fn credentials_readable(&self, readable: bool) {
        *self.secrets.fail_get.lock().unwrap() = !readable;
    }
}

#[test]
fn a_session_that_cannot_be_read_is_not_released() {
    let f = fixture();
    f.log_in();
    f.library.end_spotify_import().unwrap();
    f.credentials_readable(false);

    f.spotify.release_unused();

    f.credentials_readable(true);
    assert!(f.stored_secret().contains(COOKIE));
    // Once it can be read, it goes: nothing is left to use it for.
    f.spotify.release_unused();
    assert!(f.secrets.keys().is_empty());
}

#[test]
fn a_session_that_cannot_be_read_survives_a_start_with_no_work_left() {
    let f = fixture();
    f.log_in();
    f.library.end_spotify_import().unwrap();
    f.credentials_readable(false);

    assert!(!f.restarted().restore());

    f.credentials_readable(true);
    assert!(f.stored_secret().contains(COOKIE));
}

#[tokio::test]
async fn an_import_that_cannot_read_the_session_stops_instead_of_expiring() {
    let f = fixture();
    f.log_in();
    f.credentials_readable(false);

    f.spotify.run().await;

    let message = "Lumen could not read the Spotify sign-in".to_owned();
    assert_eq!(f.state(), ImportState::Stopped { message });
    assert!(!f.spotify.needs_login());
    assert_eq!(f.http.sent(), 0);
    f.credentials_readable(true);
    assert!(f.stored_secret().contains(COOKIE));
}

#[test]
fn a_start_that_cannot_read_the_session_of_an_import_says_so() {
    let f = fixture();
    f.log_in();
    f.credentials_readable(false);
    let again = f.restarted();

    assert!(!again.restore());

    let message = "Lumen could not read the Spotify sign-in".to_owned();
    assert_eq!(again.status().state, ImportState::Stopped { message });
}
