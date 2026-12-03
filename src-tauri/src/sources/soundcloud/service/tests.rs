use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::task::yield_now;

use super::*;
use crate::catalog::{Results, SearchKind};
use crate::secrets::ChunkedSecret;
use crate::secrets::fake::MemoryStore;
use crate::sources::Source;
use crate::sources::soundcloud::search::fake as found;
use crate::sources::soundcloud::session::Profile;
use crate::sources::soundcloud::session::fake::{TOKEN, session};
use crate::sources::youtube::AccountStatus;
use crate::sources::youtube::testing::{FakeClock, FakeTransport, TempDir};

const NOW: u64 = 1_700_000_000_000;
// Fake 32 character ids. Real ones never appear in this repository.
const ID: &str = "FAKEaaaaFAKEaaaaFAKEaaaaFAKE0001";
const NEW_ID: &str = "FAKEbbbbFAKEbbbbFAKEbbbbFAKE0002";
const HOME: &str = "https://soundcloud.com/";
const ME: &str = "https://api-v2.soundcloud.com/me?client_id=";

type Service = SoundCloud<MemoryStore, FakeTransport, FakeClock>;

struct Fixture {
    dir: TempDir,
    clock: FakeClock,
    transport: FakeTransport,
    store: MemoryStore,
    seen: Arc<Mutex<Vec<Status>>>,
    service: Arc<Service>,
}

impl Fixture {
    fn new() -> Self {
        let dir = TempDir::new();
        let clock = FakeClock::at(NOW);
        let transport = FakeTransport::default();
        let store = MemoryStore::default();
        let seen = Arc::default();
        let service = Arc::new(Self::build(&dir, &clock, &transport, &store, &seen));
        Self {
            dir,
            clock,
            transport,
            store,
            seen,
            service,
        }
    }

    fn build(
        dir: &TempDir,
        clock: &FakeClock,
        transport: &FakeTransport,
        store: &MemoryStore,
        seen: &Arc<Mutex<Vec<Status>>>,
    ) -> Service {
        let seen = Arc::clone(seen);
        SoundCloud::new(
            store.clone(),
            transport.clone(),
            clock.clone(),
            dir.path().join("soundcloud-gate.json"),
            move |status| seen.lock().unwrap().push(status),
        )
    }

    /// The app started again on the same disk and Credential Manager.
    fn restart(&self) -> Service {
        Self::build(
            &self.dir,
            &self.clock,
            &self.transport,
            &self.store,
            &self.seen,
        )
    }

    fn log_in(&self) {
        let attempt = self.service.begin_login();
        let done = self.service.complete_login(attempt, &session(TOKEN));
        assert_eq!(done, Ok(true));
    }

    /// Signed in and checked once, so the id is known. Three requests.
    async fn connected() -> Self {
        let f = Self::new();
        f.log_in();
        f.scrape(ID);
        f.reply(200, ME_BODY);
        f.service.check().await;
        assert_eq!(f.transport.sent(), 3);
        f
    }

    fn answer(&self, response: Response) {
        self.transport.answer(Ok(response));
    }

    fn reply(&self, status: u16, body: &str) {
        self.answer(Response {
            status,
            body: body.to_owned(),
            ..Response::default()
        });
    }

    fn redirect(&self, location: &str) {
        self.answer(Response {
            status: 302,
            location: Some(location.to_owned()),
            ..Response::default()
        });
    }

    fn too_many(&self, retry_after: &str) {
        self.answer(Response {
            status: 429,
            retry_after: Some(retry_after.to_owned()),
            ..Response::default()
        });
    }

    /// A home page with one bundle, which holds `id`.
    fn scrape(&self, id: &str) {
        self.reply(200, &home(1));
        self.reply(200, &keyed(id));
    }

    fn stored(&self) -> Option<Session> {
        let bytes = ChunkedSecret::new(self.store.clone()).load().unwrap()?;
        Some(serde_json::from_slice(&bytes).unwrap())
    }

    /// The addresses sent after the first `skip`.
    fn urls_after(&self, skip: usize) -> Vec<String> {
        self.transport.urls().split_off(skip)
    }

    /// Whether each request carried the token.
    fn signed(&self) -> Vec<bool> {
        let headers = self.transport.headers();
        headers
            .iter()
            .map(|headers| headers.iter().any(|(name, _)| *name == "authorization"))
            .collect()
    }
}

const ME_BODY: &str = r#"{"id": 42, "username": "Test Listener"}"#;

fn bundle(nth: usize) -> String {
    format!("https://a-v2.sndcdn.com/assets/{nth}-fake.js")
}

/// A home page that lists this many bundles.
fn home(bundles: usize) -> String {
    (0..bundles)
        .map(|nth| format!(r#"<script crossorigin src="{}"></script>"#, bundle(nth)))
        .collect()
}

fn keyed(id: &str) -> String {
    format!(r#"e={{client_id:"{id}"}}"#)
}

fn paused(reason: PauseReason) -> GateView {
    GateView::Paused { reason }
}

#[test]
fn the_random_wait_varies_although_windows_counts_in_steps_of_100_ns() {
    // The system clock's number: nanoseconds, always a multiple of 100.
    let waits: std::collections::BTreeSet<_> = (0..10_000)
        .map(|tick| random_wait(tick * 100, 500))
        .collect();

    assert!(waits.len() > 400, "only {}", waits.len());
    assert!(waits.iter().all(|wait| *wait < Duration::from_millis(500)));
}

#[test]
fn nobody_is_connected_at_first() {
    let f = Fixture::new();

    let status = f.service.status();

    assert_eq!(status.account, AccountStatus::Disconnected);
    assert_eq!(
        (status.name, status.checking, status.problem),
        (None, false, None)
    );
    assert_eq!(status.gate, GateView::Ready);
    assert_eq!(f.transport.sent(), 0);
}

#[tokio::test]
async fn a_check_finds_the_id_in_the_last_bundle_and_says_who_is_signed_in() {
    let f = Fixture::new();
    f.log_in();
    f.reply(200, &home(3));
    f.reply(200, &keyed(ID));
    f.reply(200, ME_BODY);

    f.service.check().await;

    assert_eq!(
        f.transport.urls(),
        [HOME.to_owned(), bundle(2), format!("{ME}{ID}")]
    );
    assert_eq!(f.transport.methods(), ["GET", "GET", "GET"]);
    assert_eq!(f.signed(), [false, false, true]);
    let status = f.service.status();
    assert_eq!(status.account, AccountStatus::Connected);
    assert_eq!(status.name.as_deref(), Some("Test Listener"));
    assert_eq!((status.checking, status.problem), (false, None));
    let stored = f.stored().unwrap();
    assert_eq!(stored.client_id.as_deref(), Some(ID));
    let profile = Profile {
        id: 42,
        name: "Test Listener".to_owned(),
    };
    assert_eq!(stored.profile, Some(profile));
    // Said while checking, and again at the end, in order.
    let seen = f.seen.lock().unwrap();
    assert!(seen.iter().any(|status| status.checking));
    assert_eq!(seen.last(), Some(&f.service.status()));
    assert!(seen.is_sorted_by(|a, b| a.revision < b.revision));
}

#[tokio::test]
async fn requests_are_spaced_apart() {
    let f = Fixture::connected().await;

    assert_eq!(f.clock.slept(), [Duration::from_secs(1); 2]);
}

#[tokio::test]
async fn the_connection_survives_a_restart_without_a_request() {
    let f = Fixture::connected().await;

    let status = f.restart().status();

    assert_eq!(status.account, AccountStatus::Connected);
    assert_eq!(status.name.as_deref(), Some("Test Listener"));
    assert_eq!(f.transport.sent(), 3);
}

#[tokio::test]
async fn a_found_id_is_not_scraped_again_not_even_after_a_new_login() {
    let f = Fixture::connected().await;
    f.log_in();
    assert_eq!(f.service.status().name, None);
    f.reply(200, ME_BODY);

    f.service.check().await;

    assert_eq!(f.urls_after(3), [format!("{ME}{ID}")]);
}

#[tokio::test]
async fn a_401_rescrapes_once_then_expires_the_session() {
    let f = Fixture::connected().await;
    f.reply(401, "");
    f.scrape(NEW_ID);
    f.reply(401, "");

    f.service.check().await;

    assert_eq!(
        f.urls_after(3),
        [
            format!("{ME}{ID}"),
            HOME.to_owned(),
            bundle(0),
            format!("{ME}{NEW_ID}")
        ]
    );
    let status = f.service.status();
    assert_eq!(status.account, AccountStatus::Expired);
    assert_eq!((status.name, status.problem), (None, None));
    assert_eq!(status.gate, GateView::Ready);
    let stored = f.stored().unwrap();
    assert!(stored.expired);
    assert_eq!(stored.oauth_token, "");

    // Nothing more is sent, also after a restart.
    f.service.check().await;
    let restarted = f.restart();
    restarted.check().await;
    assert_eq!(restarted.status().account, AccountStatus::Expired);
    assert_eq!(f.transport.sent(), 7);
}

#[tokio::test]
async fn a_new_id_that_works_keeps_the_session() {
    for refusal in [401, 403] {
        let f = Fixture::connected().await;
        f.reply(refusal, "");
        f.scrape(NEW_ID);
        f.reply(200, ME_BODY);

        f.service.check().await;

        assert_eq!(f.service.status().account, AccountStatus::Connected);
        assert_eq!(f.stored().unwrap().client_id.as_deref(), Some(NEW_ID));
        assert_eq!(f.transport.sent(), 7);
        // A pause before the one retry.
        assert!(f.clock.slept().contains(&Duration::from_secs(2)));
    }
}

#[tokio::test]
async fn a_failed_rescrape_keeps_the_session_and_says_why() {
    let f = Fixture::connected().await;
    f.reply(401, "");
    f.transport.answer(Err(TransportError::Connect));

    f.service.check().await;

    let status = f.service.status();
    assert_eq!(status.account, AccountStatus::Connected);
    assert_eq!(
        status.problem.as_deref(),
        Some("Lumen could not reach SoundCloud")
    );
    assert_eq!(f.transport.sent(), 5);
}

#[tokio::test]
async fn a_429_cool_down_is_still_in_force_after_a_reload() {
    let f = Fixture::connected().await;
    f.too_many("600");

    f.service.check().await;

    let now = f.service.gate.now_ms();
    let cooling = GateView::CoolingDown {
        until_ms: now + 600_000,
    };
    let status = f.service.status();
    assert_eq!(status.gate, cooling);
    assert_eq!(status.account, AccountStatus::Connected);
    assert_eq!(status.problem, None);

    let restarted = f.restart();
    assert_eq!(restarted.status().gate, cooling);
    restarted.check().await;
    assert_eq!(f.transport.sent(), 4);
}

#[tokio::test]
async fn a_service_is_open_while_signed_in_and_not_cooling_down() {
    let f = Fixture::new();
    assert!(!f.service.open());
    f.log_in();
    assert!(f.service.open());
    f.scrape(ID);
    f.too_many("90");
    f.service.check().await;
    assert!(!f.service.open());
    f.service.watch_cooldown().await;
    assert!(f.service.open());
    f.service.disconnect().unwrap();
    assert!(!f.service.open());
}

#[tokio::test]
async fn the_end_of_a_later_cool_down_is_announced_too() {
    let f = Fixture::connected().await;
    let service = Arc::clone(&f.service);
    let watching = tokio::spawn(async move { service.follow_cooldowns().await });
    yield_now().await;
    f.too_many("90");

    f.service.check().await;
    for _ in 0..20 {
        yield_now().await;
    }

    let last = f.seen.lock().unwrap().last().unwrap().gate;
    assert_eq!(last, GateView::Ready);
    watching.abort();
}

#[tokio::test]
async fn the_end_of_a_cool_down_is_announced() {
    let f = Fixture::connected().await;
    f.too_many("90");
    f.service.check().await;

    f.service.watch_cooldown().await;

    let seen = f.seen.lock().unwrap();
    assert_eq!(seen.last().unwrap().gate, GateView::Ready);
    // Waited out, and nothing sent.
    assert_eq!(f.transport.sent(), 4);
}

#[tokio::test]
async fn a_bot_check_stops_everything_and_keeps_the_session() {
    let f = Fixture::connected().await;
    f.reply(
        403,
        r#"{"url":"https://geo.captcha-delivery.com/captcha/"}"#,
    );

    f.service.check().await;

    assert_eq!(f.service.status().gate, paused(PauseReason::BotCheck));
    assert_eq!(f.service.status().account, AccountStatus::Connected);
    f.service.check().await;
    let restarted = f.restart();
    restarted.check().await;
    assert_eq!(restarted.status().gate, paused(PauseReason::BotCheck));
    assert_eq!(f.transport.sent(), 4);

    restarted.resume();

    assert!(matches!(
        restarted.status().gate,
        GateView::CoolingDown { .. }
    ));
    assert_eq!(f.transport.sent(), 4);
}

#[tokio::test]
async fn a_refused_public_page_is_a_block_that_says_nothing_about_the_login() {
    let f = Fixture::new();
    f.log_in();
    f.reply(403, "");

    f.service.check().await;

    assert_eq!(f.service.status().gate, paused(PauseReason::BotCheck));
    assert_eq!(f.service.status().account, AccountStatus::Connected);
    assert_eq!(f.transport.sent(), 1);
}

#[tokio::test]
async fn a_public_redirect_is_followed_within_soundcloud_without_the_token() {
    let f = Fixture::new();
    f.log_in();
    f.redirect("https://www.soundcloud.com/");
    f.scrape(ID);
    f.reply(200, ME_BODY);

    f.service.check().await;

    assert_eq!(f.transport.urls()[1], "https://www.soundcloud.com/");
    assert_eq!(f.signed(), [false, false, false, true]);
    assert_eq!(f.service.status().problem, None);
}

#[tokio::test]
async fn no_redirect_leads_away_and_none_takes_the_token_along() {
    let away = Fixture::new();
    away.log_in();
    away.redirect("https://evil.test/");
    away.service.check().await;
    assert_eq!(away.transport.sent(), 1);
    assert!(away.service.status().problem.is_some());

    let api = Fixture::connected().await;
    api.redirect("https://api-v2.soundcloud.com/elsewhere");
    api.service.check().await;
    assert_eq!(api.transport.sent(), 4);
    assert!(api.service.status().problem.is_some());
}

#[tokio::test]
async fn endless_redirects_are_given_up() {
    let f = Fixture::new();
    f.log_in();
    for _ in 0..4 {
        f.redirect(HOME);
    }

    f.service.check().await;

    assert_eq!(f.transport.sent(), 4);
    assert!(f.service.status().problem.is_some());
}

#[tokio::test]
async fn a_query_form_id_counts_only_when_no_bundle_has_the_key_form() {
    let f = Fixture::new();
    f.log_in();
    f.reply(200, &home(2));
    f.reply(200, &format!(r#"u="/x?client_id={NEW_ID}""#));
    f.reply(200, "console.log(1)");
    f.reply(200, ME_BODY);

    f.service.check().await;

    assert_eq!(f.urls_after(3), [format!("{ME}{NEW_ID}")]);
}

#[tokio::test]
async fn at_most_twenty_bundles_are_fetched() {
    let f = Fixture::new();
    f.log_in();
    f.reply(200, &home(25));
    for _ in 0..20 {
        f.reply(200, "console.log(1)");
    }

    f.service.check().await;

    assert_eq!(f.transport.sent(), 21);
    let problem = f.service.status().problem.unwrap();
    assert!(problem.contains("web player"), "{problem}");
    assert_eq!(f.service.status().account, AccountStatus::Connected);
}

#[tokio::test]
async fn three_failed_bundles_in_a_row_pause_the_service() {
    let f = Fixture::new();
    f.log_in();
    f.reply(200, &home(5));
    for status in [500, 404, 502] {
        f.reply(status, "");
    }

    f.service.check().await;

    assert_eq!(f.transport.sent(), 4);
    assert_eq!(
        f.service.status().gate,
        paused(PauseReason::RepeatedFailures)
    );
}

#[tokio::test]
async fn disconnecting_forgets_the_session_and_a_late_reply_stores_nothing() {
    let f = Fixture::connected().await;
    let held = f.transport.hold();
    let service = Arc::clone(&f.service);
    let check = tokio::spawn(async move { service.check().await });
    while f.transport.sent() < 4 {
        yield_now().await;
    }

    f.service.disconnect().unwrap();
    held.send(Ok(Response {
        status: 200,
        body: ME_BODY.to_owned(),
        ..Response::default()
    }))
    .ok();
    check.await.unwrap();

    assert!(f.store.keys().is_empty());
    let status = f.service.status();
    assert_eq!(status.account, AccountStatus::Disconnected);
    assert_eq!((status.name.as_deref(), status.checking), (None, false));
    assert_eq!(f.seen.lock().unwrap().last(), Some(&status));
}

#[tokio::test]
async fn only_the_latest_login_attempt_stores_a_session() {
    let f = Fixture::new();
    let first = f.service.begin_login();
    let second = f.service.begin_login();

    assert_eq!(f.service.complete_login(first, &session(TOKEN)), Ok(false));
    assert!(!f.service.fail_login(first, "no"));
    assert!(f.store.keys().is_empty());

    assert_eq!(f.service.complete_login(second, &session(TOKEN)), Ok(true));
    assert_eq!(f.service.complete_login(second, &session(TOKEN)), Ok(false));

    let cancelled = f.service.begin_login();
    f.service.disconnect().unwrap();
    assert_eq!(
        f.service.complete_login(cancelled, &session(TOKEN)),
        Ok(false)
    );
    assert!(f.store.keys().is_empty());
}

#[test]
fn a_failed_login_says_why() {
    let f = Fixture::new();
    let attempt = f.service.begin_login();

    assert!(f.service.fail_login(attempt, "took too long"));

    assert_eq!(f.service.status().problem.as_deref(), Some("took too long"));
}

#[tokio::test]
async fn an_expiry_that_cannot_be_saved_pauses_and_the_token_stays_unsent() {
    let f = Fixture::connected().await;
    f.reply(401, "");
    // The same id again, so nothing is saved before the expiry.
    f.scrape(ID);
    f.reply(401, "");
    *f.store.changes_left.lock().unwrap() = Some(0);

    f.service.check().await;

    assert_eq!(f.service.status().account, AccountStatus::Expired);
    assert_eq!(f.service.status().gate, paused(PauseReason::ExpiryUnsaved));
    f.service.resume();
    f.service.check().await;
    assert_eq!(f.transport.sent(), 7);
}

#[tokio::test]
async fn the_status_holds_no_token_and_no_id() {
    let f = Fixture::connected().await;

    let seen = f.seen.lock().unwrap();
    let shown = serde_json::to_string(&*seen).unwrap();

    assert!(!shown.contains(TOKEN) && !shown.contains(ID), "{shown}");
    assert!(!shown.contains("FakeAgent"), "{shown}");
}

const SEARCH: &str = "https://api-v2.soundcloud.com/search/tracks?q=paper+lanterns&client_id=";

/// Connected, with an answer of one song queued. Three requests so far.
async fn searchable() -> Fixture {
    let f = Fixture::connected().await;
    f.reply(200, &one_song());
    f
}

fn one_song() -> String {
    found::reply(vec![found::track(1, "Paper Lanterns")])
}

async fn search(f: &Fixture, query: &str) -> Result<Parsed, ServiceError> {
    f.service.search_results(query, || true).await
}

fn titles(found: Result<Parsed, ServiceError>) -> Vec<String> {
    match found {
        Ok(Parsed::Found(found)) => found.songs.into_iter().map(|t| t.title).collect(),
        other => panic!("expected songs, got {other:?}"),
    }
}

#[tokio::test]
async fn a_search_is_one_signed_request_for_tracks() {
    let f = searchable().await;

    assert_eq!(
        titles(search(&f, " paper lanterns ").await),
        ["Paper Lanterns"]
    );

    let rest = "&limit=50&offset=0&linked_partitioning=1";
    assert_eq!(f.urls_after(3), [format!("{SEARCH}{ID}{rest}")]);
    assert_eq!(f.signed().last(), Some(&true));
    assert_eq!(f.transport.methods().last(), Some(&"GET"));
}

#[tokio::test]
async fn a_repeated_search_sends_nothing() {
    let f = searchable().await;
    f.reply(200, &found::reply(vec![]));
    search(&f, "paper lanterns").await.unwrap();
    assert_eq!(search(&f, "zzz").await, Ok(Parsed::NoResults));

    assert_eq!(titles(search(&f, " PAPER Lanterns ").await).len(), 1);
    assert_eq!(search(&f, "zzz").await, Ok(Parsed::NoResults));
    assert!(matches!(f.service.cached_results("zzz"), Ok(Some(_))));
    assert_eq!(f.service.cached_results("unseen"), Ok(None));

    assert_eq!(f.transport.sent(), 5);
}

#[tokio::test]
async fn a_first_search_looks_the_id_up_before_it_asks() {
    let f = Fixture::new();
    f.log_in();
    f.scrape(ID);
    f.reply(200, &one_song());

    assert_eq!(titles(search(&f, "paper lanterns").await).len(), 1);

    assert_eq!(f.transport.sent(), 3);
    assert_eq!(f.stored().unwrap().client_id.as_deref(), Some(ID));
}

#[tokio::test]
async fn a_blank_or_unwanted_search_sends_nothing() {
    let f = searchable().await;

    assert_eq!(search(&f, "  ").await, Ok(Parsed::NoResults));
    let unwanted = f.service.search_results("paper", || false).await;

    assert_eq!(unwanted, Err(GateError::Superseded.into()));
    assert_eq!(f.transport.sent(), 3);
}

#[tokio::test]
async fn a_search_replaced_during_the_id_lookup_goes_no_further() {
    let f = Fixture::new();
    f.log_in();
    f.scrape(ID);
    let transport = f.transport.clone();

    let outcome = f
        .service
        .search_results("paper", move || transport.sent() == 0)
        .await;

    assert_eq!(outcome, Err(GateError::Superseded.into()));
    assert_eq!(f.transport.sent(), 1);
}

#[tokio::test]
async fn without_a_usable_session_nothing_is_asked_or_shown() {
    let f = Fixture::new();
    assert_eq!(search(&f, "paper").await, Err(ServiceError::Disconnected));
    assert_eq!(
        f.service.cached_results("paper"),
        Err(ServiceError::Disconnected)
    );
    assert_eq!(f.transport.sent(), 0);
}

#[tokio::test]
async fn a_second_refusal_expires_the_session_and_hides_what_was_found() {
    let f = searchable().await;
    search(&f, "paper lanterns").await.unwrap();
    f.reply(401, "");
    f.scrape(NEW_ID);
    f.reply(401, "");

    assert_eq!(search(&f, "other").await, Err(ServiceError::Expired));

    assert_eq!(f.transport.sent(), 8);
    assert_eq!(
        f.service.cached_results("paper lanterns"),
        Err(ServiceError::Expired)
    );
    assert_eq!(
        f.seen.lock().unwrap().last().unwrap().account,
        AccountStatus::Expired
    );
}

#[tokio::test]
async fn a_429_cools_down_announces_it_and_shows_nothing_kept() {
    let f = searchable().await;
    search(&f, "paper lanterns").await.unwrap();
    f.too_many("120");

    assert_eq!(search(&f, "other").await, Err(ServiceError::RateLimited));

    let cooling = f.seen.lock().unwrap().last().unwrap().gate;
    assert!(
        matches!(cooling, GateView::CoolingDown { .. }),
        "{cooling:?}"
    );
    let blocked = Err(GateError::CoolingDown.into());
    assert_eq!(f.service.cached_results("paper lanterns"), blocked);
    assert_eq!(
        search(&f, "third").await,
        Err(GateError::CoolingDown.into())
    );
    assert_eq!(f.transport.sent(), 5);
}

#[tokio::test]
async fn each_failed_search_says_why_and_is_asked_again_next_time() {
    for (status, body, error) in [
        (500, "", ServiceError::Unexpected),
        (200, "<html></html>", ServiceError::Unexpected),
        (200, "<html>captcha</html>", ServiceError::Blocked),
        (403, "datadome", ServiceError::Blocked),
    ] {
        let f = Fixture::connected().await;
        f.reply(status, body);

        assert_eq!(search(&f, "paper").await, Err(error), "{status} {body}");

        assert_ne!(
            f.service.cached_results("paper"),
            Ok(Some(Parsed::NoResults))
        );
    }
    let f = Fixture::connected().await;
    f.transport.answer(Err(TransportError::Connect));
    assert_eq!(search(&f, "paper").await, Err(ServiceError::Offline));
}

#[tokio::test]
async fn a_new_login_forgets_what_the_old_one_found() {
    let f = searchable().await;
    search(&f, "paper lanterns").await.unwrap();

    f.log_in();

    assert_eq!(f.service.cached_results("paper lanterns"), Ok(None));
}

#[tokio::test]
async fn only_song_searches_are_asked_of_soundcloud() {
    let f = searchable().await;

    for kind in [
        SearchKind::Albums,
        SearchKind::Artists,
        SearchKind::Playlists,
    ] {
        let found = f.service.search("paper lanterns", kind, 50, || true).await;
        assert_eq!(found, Ok(Results::default()), "{kind:?}");
    }
    assert_eq!(f.transport.sent(), 3);
    let found = f
        .service
        .search("paper lanterns", SearchKind::All, 50, || true)
        .await;
    assert_eq!(found.unwrap().songs.len(), 1);
}
