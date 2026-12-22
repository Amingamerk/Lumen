//! A song's radio: the answer the library keeps, or one request through the
//! gate. Further pages are never read.

use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError};

use serde_json::Value;

use super::account::Generation;
use super::client::{self, Fault};
use super::gate::{GateClock, Kind, Verdict};
use super::search::{is_video_id, text, track};
use super::service::{ServiceError, YouTube};
use super::session::Session;
use super::transport::Transport;
use crate::catalog::{SourceKind, Track};
use crate::library::Library;
use crate::secrets::SecretStore;

/// The songs of a radio reply, in its order, each once. `None` for a reply
/// Lumen cannot use: no queue, or only songs it cannot read. An entry of a kind
/// Lumen does not know, or of an unavailable song, is skipped.
pub(super) fn songs(reply: &Value) -> Option<Vec<Track>> {
    let entries = reply["contents"]["singleColumnMusicWatchNextResultsRenderer"]["tabbedRenderer"]
        ["watchNextTabbedResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]
        ["musicQueueRenderer"]["content"]["playlistPanelRenderer"]["contents"]
        .as_array()?;
    let mut songs = Vec::new();
    let mut seen = HashSet::new();
    let mut unreadable = false;
    for entry in entries {
        // A song with a music video comes wrapped with it: the song is the
        // primary one.
        let primary = &entry["playlistPanelVideoWrapperRenderer"]["primaryRenderer"];
        let entry = if primary.is_object() { primary } else { entry };
        let row = &entry["playlistPanelVideoRenderer"];
        if !row.is_object() || !row["unplayableText"].is_null() {
            continue;
        }
        match song(row) {
            Some((video, track)) => {
                if seen.insert(video) {
                    songs.push(track);
                }
            }
            None => unreadable = true,
        }
    }
    (!songs.is_empty() || !unreadable).then_some(songs)
}

/// One song of the queue, with its video id. `None` without an id, title,
/// artist or length.
fn song(row: &Value) -> Option<(String, Track)> {
    let video = row["videoId"].as_str().filter(|id| is_video_id(id))?;
    let runs = |field: &str| -> Vec<&Value> {
        row[field]["runs"]
            .as_array()
            .into_iter()
            .flatten()
            .collect()
    };
    let title: String = runs("title").into_iter().filter_map(text).collect();
    // The artists come first, then the album or the play count.
    let lines = [runs("longBylineText"), runs("lengthText")];
    let artwork = row["thumbnail"]["thumbnails"]
        .as_array()
        // The last one is the largest.
        .and_then(|sizes| sizes.last())
        .and_then(|size| size["url"].as_str())
        .map(str::to_owned);
    track(video, title, &lines, false, artwork)
}

impl<S: SecretStore, T: Transport, C: GateClock> YouTube<S, T, C> {
    /// Keeps radio answers in `library`. Without one, every radio is asked for.
    pub fn keep_radios_in(&self, library: Arc<Library>) {
        // Set once, at start.
        let _ = self.radios.set(library);
    }

    /// The name of the login whose kept radios may be shown, if one is signed
    /// in. Sends nothing and does not ask the gate.
    pub fn radio_login(&self) -> Option<String> {
        let (_, session) = self.account().session_for_request().ok()?;
        Some(session.login_id())
    }

    /// The songs of the radio of `video`, without that song. A kept answer
    /// sends nothing; otherwise one request, none if `wanted` says no once it
    /// is this radio's turn.
    pub async fn radio(
        &self,
        video: &str,
        wanted: impl Fn() -> bool,
    ) -> Result<Vec<Track>, ServiceError> {
        let (_, session) = self.account().session_for_request()?;
        if let Some(songs) = self.kept_radio_blocking(&session.login_id(), video).await {
            return Ok(songs);
        }
        let outcome = self
            .through_gate(Kind::Api, wanted, |lease| async move {
                let login = lease.session.login_id();
                // The same seed may have been answered while this one waited.
                if let Some(songs) = self.kept_radio_blocking(&login, video).await {
                    return (Verdict::Neutral, Ok(songs));
                }
                let build = |session: &Session, now_ms| client::radio(session, video, now_ms);
                let (verdict, found) = self.send("radio", lease.session, build, songs).await;
                let found: Result<Vec<Track>, Fault> = found.map(|mut songs| {
                    songs.retain(|song| song.sources.iter().all(|source| source.id != video));
                    songs
                });
                // An answer that was paid for is kept, wanted or not.
                if let Ok(songs) = &found {
                    self.keep_radio(lease.generation, &login, video, songs)
                        .await;
                }
                (verdict, found)
            })
            .await?;
        if outcome == Err(Fault::Rejected) {
            self.searches().clear();
        }
        Ok(outcome?)
    }

    /// The radio of `video` kept for the login there is, which sends nothing.
    pub(super) fn kept(&self, video: &str) -> Option<Vec<Track>> {
        let (_, session) = self.account().session_for_request().ok()?;
        self.kept_radio(&session.login_id(), video)
    }

    /// Drops every kept radio, as the login they belong to is gone.
    pub(super) fn forget_radios(&self) {
        let _writing = self
            .radio_writes
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(library) = self.radios.get() {
            // A row that stays is of a login that is never asked about again.
            let _ = library.forget_radios(SourceKind::YouTube);
        }
    }

    /// A library that fails keeps nothing: the radio is asked for.
    fn kept_radio(&self, login: &str, video: &str) -> Option<Vec<Track>> {
        let library = self.radios.get()?;
        let kept = library.radio(SourceKind::YouTube, login, video);
        kept.ok().flatten()
    }

    /// Reads SQLite on the blocking pool; a failure means the radio is asked for.
    async fn kept_radio_blocking(&self, login: &str, video: &str) -> Option<Vec<Track>> {
        let library = self.radios.get()?.clone();
        let (login, video) = (login.to_owned(), video.to_owned());
        tokio::task::spawn_blocking(move || {
            library
                .radio(SourceKind::YouTube, &login, &video)
                .ok()
                .flatten()
        })
        .await
        .ok()
        .flatten()
    }

    async fn keep_radio(&self, generation: Generation, login: &str, video: &str, songs: &[Track]) {
        let Some(library) = self.radios.get().cloned() else {
            return;
        };
        let generation_clock = self.account().generation_clock();
        let radio_writes = Arc::clone(&self.radio_writes);
        let (login, video, songs) = (login.to_owned(), video.to_owned(), songs.to_vec());
        let _ = tokio::task::spawn_blocking(move || {
            // Held, so a disconnect cannot drop the rows between check and write.
            let _writing = radio_writes.lock().unwrap_or_else(PoisonError::into_inner);
            if !generation.matches(generation_clock.load(Ordering::SeqCst)) {
                return;
            }
            let _ = library.keep_radio(SourceKind::YouTube, &login, &video, &songs);
        })
        .await;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    use serde_json::json;
    use tokio::task::yield_now;

    use super::*;
    use crate::catalog::SourceRef;
    use crate::secrets::fake::MemoryStore;
    use crate::sources::youtube::account::{Account, AccountStatus};
    use crate::sources::youtube::gate::{FakeClock, TempDir};
    use crate::sources::youtube::session::fake::{cookie, music_page, signed_in_cookies};
    use crate::sources::youtube::transport::fake::FakeTransport;
    use crate::sources::youtube::transport::{Response, TransportError};
    use crate::sources::youtube::{GateError, GateView, PauseReason, Session};

    const RADIO: &str = include_str!("fixtures/radio.json");
    const SIGNED_OUT: &str = include_str!("fixtures/signed_out.json");
    const NEXT: &str = "https://music.youtube.com/youtubei/v1/next?prettyPrint=false";
    const SEED: &str = "seedVideo01";
    const NOW: u64 = 1_700_000_000_000;

    type Service = YouTube<MemoryStore, FakeTransport, FakeClock>;

    struct Fixture {
        dir: TempDir,
        store: MemoryStore,
        transport: FakeTransport,
        clock: FakeClock,
        library: Arc<Library>,
        service: Arc<Service>,
    }

    fn start(
        dir: &TempDir,
        store: &MemoryStore,
        transport: &FakeTransport,
        clock: &FakeClock,
        library: &Arc<Library>,
    ) -> Arc<Service> {
        let service = Arc::new(Service::new(
            Account::new(store.clone()),
            transport.clone(),
            clock.clone(),
            dir.path().join("youtube-gate.json"),
            |_| {},
        ));
        service.keep_radios_in(Arc::clone(library));
        service
    }

    fn signed_out() -> Fixture {
        let dir = TempDir::new();
        let store = MemoryStore::default();
        let transport = FakeTransport::default();
        let clock = FakeClock::at(NOW);
        let library = Library::open(&dir.path().join("library.db"), clock.clone()).unwrap();
        let library = Arc::new(library);
        let service = start(&dir, &store, &transport, &clock, &library);
        Fixture {
            dir,
            store,
            transport,
            clock,
            library,
            service,
        }
    }

    /// A signed-in service.
    fn fixture() -> Fixture {
        let fixture = signed_out();
        sign_in(&fixture.service, signed_in_cookies());
        fixture
    }

    fn sign_in(service: &Service, cookies: Vec<crate::sources::youtube::Cookie>) {
        let session = Session::capture(music_page(), cookies).unwrap();
        let attempt = service.account().begin_login();
        service.complete_login(attempt, &session, |_| {}).unwrap();
    }

    /// The cookies of a login other than the first.
    fn other_cookies() -> Vec<crate::sources::youtube::Cookie> {
        let mut cookies = signed_in_cookies();
        cookies.push(cookie("SECOND_LOGIN", ".youtube.com"));
        cookies
    }

    fn ok(body: &str) -> Result<Response, TransportError> {
        Ok(Response {
            status: 200,
            body: body.to_owned(),
            ..Response::default()
        })
    }

    fn status(status: u16) -> Result<Response, TransportError> {
        Ok(Response {
            status,
            ..Response::default()
        })
    }

    async fn radio(f: &Fixture) -> Result<Vec<Track>, ServiceError> {
        f.service.radio(SEED, || true).await
    }

    fn videos(songs: &[Track]) -> Vec<&str> {
        songs.iter().map(|t| t.sources[0].id.as_str()).collect()
    }

    /// A reply whose panel holds `contents`.
    fn panel(contents: Value) -> String {
        json!({
            "responseContext": { "serviceTrackingParams": [
                { "params": [{ "key": "logged_in", "value": "1" }] }
            ]},
            "contents": { "singleColumnMusicWatchNextResultsRenderer": { "tabbedRenderer": {
                "watchNextTabbedResultsRenderer": { "tabs": [{ "tabRenderer": { "content": {
                    "musicQueueRenderer": { "content": {
                        "playlistPanelRenderer": { "contents": contents }
                    }}
                }}}]}
            }}}
        })
        .to_string()
    }

    #[tokio::test]
    async fn a_radio_is_asked_for_as_the_web_client_asks_and_only_once() {
        let f = fixture();
        f.transport.answer(ok(RADIO));
        assert!(RADIO.contains("continuations"));

        radio(&f).await.unwrap();

        assert_eq!(f.transport.urls(), [NEXT]);
        let body: Value = serde_json::from_str(&f.transport.bodies()[0]).unwrap();
        assert_eq!(body["videoId"], SEED);
        assert_eq!(body["playlistId"], "RDAMVMseedVideo01");
        assert_eq!(body["params"], "wAEB");
        assert_eq!(body["enablePersistentPlaylistPanel"], true);
        assert_eq!(body["isAudioOnly"], true);
        assert_eq!(body["tunerSettingValue"], "AUTOMIX_SETTING_NORMAL");
        assert_eq!(body["context"]["client"]["clientName"], "WEB_REMIX");
        assert_eq!(body.get("watchEndpointMusicSupportedConfigs"), None);
    }

    #[tokio::test]
    async fn the_songs_of_the_radio_are_read_without_the_seed_and_unknown_entries() {
        let f = fixture();
        f.transport.answer(ok(RADIO));

        let songs = radio(&f).await.unwrap();

        // No seed, no unavailable, lengthless, oddly named or unknown entry, no
        // repeat, and the song of a wrapper rather than its video.
        assert_eq!(
            videos(&songs),
            ["radioVid002", "radioVid003", "radioVid004"]
        );
        let (first, second, third) = (&songs[0], &songs[1], &songs[2]);
        assert_eq!(first.title, "Salt Road");
        assert_eq!(first.artists, ["Nils Harbor"]);
        assert_eq!(first.duration_ms, 245_000);
        assert_eq!(
            first.artwork_url.as_deref(),
            Some("https://art.invalid/radioVid002-544.jpg")
        );
        assert_eq!(
            first.sources,
            [SourceRef {
                kind: SourceKind::YouTube,
                id: "radioVid002".to_owned(),
            }]
        );
        assert_eq!(second.artists, ["Vera Quill", "The Tin Owls"]);
        assert_eq!(second.duration_ms, 3_723_000);
        assert_eq!(third.artwork_url, None);
    }

    #[tokio::test]
    async fn a_radio_gives_the_same_song_the_id_a_search_does() {
        let f = fixture();
        f.transport.answer(ok(RADIO));

        let songs = radio(&f).await.unwrap();

        let expected = uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_URL, b"youtube:radioVid002");
        assert_eq!(songs[0].id, expected);
    }

    #[tokio::test]
    async fn a_radio_with_nothing_but_the_seed_is_an_empty_answer() {
        let f = fixture();
        let alone = panel(json!([{ "playlistPanelVideoRenderer": {
            "videoId": SEED,
            "title": { "runs": [{ "text": "Paper Lanterns" }] },
            "longBylineText": { "runs": [{ "text": "Ada Brook" }] },
            "lengthText": { "runs": [{ "text": "3:14" }] }
        }}]));
        f.transport.answer(ok(&alone));

        assert_eq!(radio(&f).await, Ok(Vec::new()));
        assert_eq!(radio(&f).await, Ok(Vec::new()));
        assert_eq!(f.transport.sent(), 1);
    }

    #[tokio::test]
    async fn an_unusable_reply_fails_with_a_fixed_text_and_is_not_kept() {
        let no_panel = json!({
            "responseContext": { "serviceTrackingParams": [
                { "params": [{ "key": "logged_in", "value": "1" }] }
            ]},
            "contents": { "somethingElse": {} }
        })
        .to_string();
        let unreadable = panel(json!([
            { "playlistPanelVideoRenderer": { "videoId": "radioVid002" } }
        ]));
        for body in [no_panel, unreadable, "<html></html>".to_owned()] {
            let f = fixture();
            f.transport.answer(ok(&body));
            f.transport.answer(ok(RADIO));

            let error = radio(&f).await.unwrap_err();

            assert_eq!(error, ServiceError::Unexpected, "{body}");
            assert_eq!(error.to_string(), "YouTube Music gave an unexpected answer");
            // Nothing was kept, so the next press asks again.
            assert_eq!(radio(&f).await.unwrap().len(), 3);
        }
    }

    #[tokio::test]
    async fn a_kept_radio_sends_nothing_also_after_a_restart() {
        let f = fixture();
        f.transport.answer(ok(RADIO));
        let first = radio(&f).await.unwrap();

        assert_eq!(radio(&f).await.as_ref(), Ok(&first));
        let restarted = start(&f.dir, &f.store, &f.transport, &f.clock, &f.library);
        assert_eq!(restarted.radio(SEED, || true).await, Ok(first));
        assert_eq!(f.transport.sent(), 1);
    }

    #[tokio::test]
    async fn reading_a_kept_radio_does_not_block_the_async_worker() {
        let f = fixture();
        f.transport.answer(ok(RADIO));
        let first = radio(&f).await.unwrap();
        let library = Arc::clone(&f.library);
        let (ready, is_ready) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let holder = thread::spawn(move || {
            let _busy = library.hold();
            ready.send(()).unwrap();
            let _ = wait.recv();
        });
        is_ready.recv_timeout(Duration::from_secs(1)).unwrap();

        let awake = Arc::new(AtomicBool::new(false));
        let pulse = Arc::clone(&awake);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(5)).await;
            pulse.store(true, Ordering::SeqCst);
        });
        let pulse = Arc::clone(&awake);
        let (observed, before_release) = mpsc::channel();
        let watcher = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            let _ = observed.send(pulse.load(Ordering::SeqCst));
            let _ = release.send(());
        });

        let cached = radio(&f).await;

        watcher.join().unwrap();
        holder.join().unwrap();
        assert!(before_release.recv().unwrap());
        assert_eq!(cached, Ok(first));
    }

    /// Waits until the first request is out. One turn of the runtime is not
    /// always enough: the request reads the library on another thread first.
    async fn first_sent(f: &Fixture) {
        while f.transport.sent() == 0 {
            yield_now().await;
        }
    }

    #[tokio::test]
    async fn writing_a_radio_cache_does_not_block_the_async_worker() {
        let f = fixture();
        let held = f.transport.hold();
        let asked = tokio::spawn({
            let service = Arc::clone(&f.service);
            async move { service.radio(SEED, || true).await }
        });
        first_sent(&f).await;
        let library = Arc::clone(&f.library);
        let (ready, is_ready) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let holder = thread::spawn(move || {
            let _busy = library.hold();
            ready.send(()).unwrap();
            let _ = wait.recv();
        });
        is_ready.recv_timeout(Duration::from_secs(1)).unwrap();

        let awake = Arc::new(AtomicBool::new(false));
        let pulse = Arc::clone(&awake);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(5)).await;
            pulse.store(true, Ordering::SeqCst);
        });
        let pulse = Arc::clone(&awake);
        let (observed, before_release) = mpsc::channel();
        let watcher = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            let _ = observed.send(pulse.load(Ordering::SeqCst));
            let _ = release.send(());
        });
        held.send(ok(RADIO)).unwrap();

        let result = asked.await.unwrap();

        watcher.join().unwrap();
        holder.join().unwrap();
        assert!(before_release.recv().unwrap());
        assert_eq!(result.unwrap().len(), 3);
    }

    #[tokio::test]
    async fn a_kept_radio_is_asked_for_again_after_a_day() {
        let f = fixture();
        f.transport.answer(ok(RADIO));
        f.transport.answer(ok(RADIO));
        radio(&f).await.unwrap();

        f.clock.advance(Duration::from_secs(24 * 3_600));
        radio(&f).await.unwrap();

        assert_eq!(f.transport.sent(), 2);
    }

    #[tokio::test]
    async fn a_kept_radio_is_given_during_a_cool_down() {
        let f = fixture();
        f.transport.answer(ok(RADIO));
        f.transport.answer(status(429));
        radio(&f).await.unwrap();
        let other = f.service.radio("otherVideo1", || true).await;
        assert_eq!(other, Err(ServiceError::RateLimited));

        assert_eq!(radio(&f).await.unwrap().len(), 3);
        assert_eq!(f.transport.sent(), 2);
    }

    #[tokio::test]
    async fn signed_out_or_expired_sends_nothing() {
        let f = signed_out();
        assert_eq!(radio(&f).await, Err(ServiceError::Disconnected));

        sign_in(&f.service, signed_in_cookies());
        f.transport.answer(status(401));
        assert_eq!(radio(&f).await, Err(ServiceError::Rejected));
        assert_eq!(radio(&f).await, Err(ServiceError::Expired));
        assert_eq!(f.transport.sent(), 1);
    }

    #[tokio::test]
    async fn a_refused_session_expires_and_nothing_is_retried() {
        for reply in [status(401), status(403), ok(SIGNED_OUT)] {
            let f = fixture();
            f.transport.answer(reply);

            assert_eq!(radio(&f).await, Err(ServiceError::Rejected));

            assert_eq!(f.service.account().status(), Ok(AccountStatus::Expired));
            assert_eq!(f.transport.sent(), 1);
        }
    }

    #[tokio::test]
    async fn a_429_cools_down_for_retry_after_and_nothing_is_retried() {
        let f = fixture();
        f.transport.answer(Ok(Response {
            status: 429,
            retry_after: Some("7200".to_owned()),
            ..Response::default()
        }));

        assert_eq!(radio(&f).await, Err(ServiceError::RateLimited));

        let GateView::CoolingDown { until_ms } = f.service.status().gate else {
            panic!("not cooling down");
        };
        assert!(until_ms >= NOW + 7_200_000, "{until_ms}");
        assert_eq!(
            radio(&f).await,
            Err(ServiceError::Gate(GateError::CoolingDown))
        );
        assert_eq!(f.transport.sent(), 1);
    }

    #[tokio::test]
    async fn a_bot_check_pauses_and_a_paused_gate_sends_nothing() {
        let f = fixture();
        f.transport.answer(Ok(Response {
            status: 200,
            body: "<html>unusual traffic</html>".to_owned(),
            ..Response::default()
        }));

        assert_eq!(radio(&f).await, Err(ServiceError::Blocked));

        let paused = GateView::Paused {
            reason: PauseReason::BotCheck,
        };
        assert_eq!(f.service.status().gate, paused);
        f.clock.advance(Duration::from_secs(48 * 3_600));
        assert_eq!(radio(&f).await, Err(ServiceError::Gate(GateError::Paused)));
        assert_eq!(f.transport.sent(), 1);
    }

    #[tokio::test]
    async fn a_radio_no_longer_wanted_sends_nothing() {
        let f = fixture();

        let outcome = f.service.radio(SEED, || false).await;

        assert_eq!(outcome, Err(ServiceError::Gate(GateError::Superseded)));
        assert_eq!(f.transport.sent(), 0);
    }

    #[tokio::test]
    async fn a_radio_replaced_while_it_waits_sends_nothing() {
        let f = fixture();
        let held = f.transport.hold();
        let wanted = Arc::new(AtomicBool::new(true));
        let first = tokio::spawn({
            let service = Arc::clone(&f.service);
            async move { service.radio("firstVideo1", || true).await }
        });
        first_sent(&f).await;
        let waiting = tokio::spawn({
            let (service, wanted) = (Arc::clone(&f.service), Arc::clone(&wanted));
            async move {
                service
                    .radio(SEED, move || wanted.load(Ordering::SeqCst))
                    .await
            }
        });
        yield_now().await;

        wanted.store(false, Ordering::SeqCst);
        held.send(ok(RADIO)).unwrap();

        first.await.unwrap().unwrap();
        assert_eq!(
            waiting.await.unwrap(),
            Err(ServiceError::Gate(GateError::Superseded))
        );
        assert_eq!(f.transport.sent(), 1);
    }

    #[tokio::test]
    async fn a_seed_answered_while_it_waited_sends_nothing_more() {
        let f = fixture();
        let held = f.transport.hold();
        let ask = || {
            let service = Arc::clone(&f.service);
            tokio::spawn(async move { service.radio(SEED, || true).await })
        };
        let first = ask();
        first_sent(&f).await;
        let second = ask();
        yield_now().await;

        held.send(ok(RADIO)).unwrap();

        let first = first.await.unwrap().unwrap();
        assert_eq!(second.await.unwrap(), Ok(first));
        assert_eq!(f.transport.sent(), 1);
    }

    #[tokio::test]
    async fn the_login_of_kept_radios_is_told_without_a_request() {
        let f = signed_out();
        assert_eq!(f.service.radio_login(), None);
        sign_in(&f.service, signed_in_cookies());
        f.transport.answer(status(429));
        radio(&f).await.unwrap_err();

        // Also while the gate lets nothing through: nothing is sent for it.
        let login = f.service.radio_login().unwrap();

        assert!(f.service.ready_login().is_err());
        let kind = SourceKind::YouTube;
        f.library.keep_radio(kind, &login, SEED, &[]).unwrap();
        assert_eq!(radio(&f).await, Ok(Vec::new()));
        assert_eq!(f.transport.sent(), 1);
    }

    #[tokio::test]
    async fn a_disconnect_drops_the_kept_radios() {
        let f = fixture();
        f.transport.answer(ok(RADIO));
        f.transport.answer(ok(RADIO));
        radio(&f).await.unwrap();

        f.service.disconnect(|_| {}).unwrap();
        sign_in(&f.service, signed_in_cookies());
        radio(&f).await.unwrap();

        assert_eq!(f.transport.sent(), 2);
    }

    #[tokio::test]
    async fn a_new_login_drops_the_kept_radios() {
        let f = fixture();
        f.transport.answer(ok(RADIO));
        radio(&f).await.unwrap();
        let login = f.service.ready_login().unwrap().1;
        assert!(
            f.library
                .radio(SourceKind::YouTube, &login, SEED)
                .unwrap()
                .is_some()
        );

        sign_in(&f.service, other_cookies());

        assert_eq!(
            f.library.radio(SourceKind::YouTube, &login, SEED).unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn a_late_answer_for_a_login_that_is_gone_is_not_kept() {
        let f = fixture();
        let login = f.service.ready_login().unwrap().1;
        let held = f.transport.hold();
        let asked = tokio::spawn({
            let service = Arc::clone(&f.service);
            async move { service.radio(SEED, || true).await }
        });
        first_sent(&f).await;

        f.service.disconnect(|_| {}).unwrap();
        held.send(ok(RADIO)).unwrap();
        let _ = asked.await.unwrap();

        assert_eq!(
            f.library.radio(SourceKind::YouTube, &login, SEED).unwrap(),
            None
        );
    }
}
