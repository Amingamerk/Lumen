//! Resolves SoundCloud songs through the web API of the connected account: no
//! yt-dlp run. Each request passes the SoundCloud gate. A stream is kept in
//! memory until near its expiry, and only for the login that asked for it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::{ResolveError, Resolver, StreamInfo, lasts_until, reuse_ms};
use crate::catalog::{SourceKind, SourceRef};
use crate::library::Library;
use crate::secrets::SecretStore;
use crate::sources::soundcloud::{SoundCloud, StreamFault};
use crate::sources::youtube::{GateClock, Transport};

/// Streams of one login, by track id.
#[derive(Default)]
struct Cache {
    login: u64,
    streams: HashMap<String, StreamInfo>,
}

impl Cache {
    /// Drops what another login resolved.
    fn follow(&mut self, login: u64) {
        if std::mem::replace(&mut self.login, login) != login {
            self.streams.clear();
        }
    }
}

pub struct SoundCloudResolver<S, T, C> {
    service: Arc<SoundCloud<S, T, C>>,
    clock: C,
    /// Held while a stream is asked for, so that a second asker waits for it.
    turn: tokio::sync::Mutex<()>,
    cache: Mutex<Cache>,
    /// Where an import's marks are, if the library is open.
    library: Option<Arc<Library>>,
}

impl<S, T, C: GateClock> SoundCloudResolver<S, T, C> {
    pub fn new(service: Arc<SoundCloud<S, T, C>>, clock: C) -> Self {
        Self {
            service,
            clock,
            turn: Default::default(),
            cache: Mutex::default(),
            library: None,
        }
    }

    /// Frees the songs that resolve of the marks `library` holds on them.
    #[must_use]
    pub fn clearing_marks_in(mut self, library: Arc<Library>) -> Self {
        self.library = Some(library);
        self
    }

    /// A library that fails costs the mark's removal and nothing else.
    async fn clear_mark(&self, id: &str) {
        let Some(library) = self.library.clone() else {
            return;
        };
        let ids = [id.to_owned()];
        let work = move || library.clear_soundcloud_marks(&ids);
        let _ = tokio::task::spawn_blocking(work).await;
    }

    /// A stream of this login with enough time left.
    fn cached(&self, login: u64, id: &str) -> Option<StreamInfo> {
        let needed = self
            .clock
            .wall_ms()
            .saturating_add(reuse_ms(SourceKind::SoundCloud));
        let mut cache = self.cache();
        cache.follow(login);
        let found = cache.streams.get(id);
        found.filter(|stream| lasts_until(stream, needed)).cloned()
    }

    fn keep(&self, login: u64, id: &str, stream: &StreamInfo) {
        let now = self.clock.wall_ms();
        let mut cache = self.cache();
        cache.follow(login);
        // Expired ones go, so the map does not only grow.
        cache.streams.retain(|_, kept| lasts_until(kept, now));
        cache.streams.insert(id.to_owned(), stream.clone());
    }

    /// A panic elsewhere must not lose resolving for good.
    fn cache(&self) -> MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<S, T, C> Resolver for SoundCloudResolver<S, T, C>
where
    S: SecretStore + Send + Sync,
    T: Transport,
    C: GateClock + Clone,
{
    async fn resolve(
        &self,
        reference: &SourceRef,
        wanted: impl Fn() -> bool + Send + Sync,
    ) -> Result<StreamInfo, ResolveError> {
        if reference.kind != SourceKind::SoundCloud {
            return Err(ResolveError::Unsupported);
        }
        let id = &reference.id;
        if let Some(stream) = self.cached(self.service.ready_login()?, id) {
            return Ok(stream);
        }
        let _turn = self.turn.lock().await;
        if !wanted() {
            return Err(StreamFault::Superseded.into());
        }
        // It may have been resolved while this one waited.
        let login = self.service.ready_login()?;
        if let Some(stream) = self.cached(login, id) {
            return Ok(stream);
        }
        let stream = StreamInfo::from_soundcloud(self.service.stream(id, &wanted).await?);
        if self.service.ready_login()? != login {
            return Err(StreamFault::Superseded.into());
        }
        // An answer that was paid for is kept, wanted or not.
        self.keep(login, id, &stream);
        self.clear_mark(id).await;
        Ok(stream)
    }

    fn forget(&self, reference: &SourceRef) {
        if reference.kind == SourceKind::SoundCloud {
            self.cache().streams.remove(&reference.id);
        }
    }

    fn forget_all(&self) {
        self.cache().streams.clear();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;

    use super::*;
    use crate::audio::Media;
    use crate::catalog::{SourceKind, Unplayable};
    use crate::library::testing::mark_soundcloud;
    use crate::secrets::fake::MemoryStore;
    use crate::sources::soundcloud::StreamFault;
    use crate::sources::soundcloud::testing::{
        CLIENT_ID, Service, TOKEN, address, connected, link, ok, session, status, track,
    };
    use crate::sources::youtube::testing::{FOLLOW_GAP, FakeClock, FakeTransport, TempDir};
    use crate::sources::youtube::{AccountStatus, GateView, Response};

    const NOW_MS: u64 = 1_700_000_000_000;
    const EXPIRES_S: u64 = NOW_MS / 1_000 + 3_600;

    struct Rig {
        _dir: TempDir,
        clock: FakeClock,
        transport: FakeTransport,
        service: Arc<Service>,
        resolver: SoundCloudResolver<MemoryStore, FakeTransport, FakeClock>,
    }

    fn rig() -> Rig {
        let dir = TempDir::new();
        let clock = FakeClock::at(NOW_MS);
        let transport = FakeTransport::default();
        let service = connected(&dir, &clock, transport.clone());
        let resolver = SoundCloudResolver::new(Arc::clone(&service), clock.clone());
        Rig {
            _dir: dir,
            clock,
            transport,
            service,
            resolver,
        }
    }

    fn song(id: &str) -> SourceRef {
        SourceRef {
            kind: SourceKind::SoundCloud,
            id: id.to_owned(),
        }
    }

    impl Rig {
        fn answer(&self, response: Response) {
            self.transport.answer(Ok(response));
        }

        /// The two replies that give song 42 a stream good until `expires_s`.
        fn playable(&self, expires_s: u64) {
            self.answer(track(42, &["hls", "progressive"]));
            self.answer(link(&address(42, expires_s)));
        }

        async fn resolve(&self) -> Result<StreamInfo, ResolveError> {
            self.resolver.resolve(&song("42"), || true).await
        }

        async fn fault(&self) -> StreamFault {
            match self.resolve().await {
                Err(ResolveError::SoundCloud(fault)) => fault,
                other => panic!("no SoundCloud fault: {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn the_address_is_asked_for_shortly_after_the_song() {
        let rig = rig();
        rig.playable(EXPIRES_S);
        let before = rig.clock.slept().len();

        rig.resolve().await.unwrap();

        // The first may wait for the requests of the sign-in before it.
        assert_eq!(rig.clock.slept()[before..].last(), Some(&FOLLOW_GAP));
        assert_eq!(rig.transport.sent(), 2);
    }

    #[tokio::test]
    async fn a_soundcloud_ref_resolves_to_a_url_with_its_expiry() {
        let rig = rig();
        rig.playable(EXPIRES_S);

        let stream = rig.resolve().await.unwrap();

        assert_eq!(stream.expires_at, Some(EXPIRES_S));
        assert_eq!(
            stream.media(),
            Media::Stream {
                url: address(42, EXPIRES_S),
                headers: vec![("user-agent".to_owned(), "Mozilla/5.0 FakeAgent".to_owned())],
                expires_at: Some(EXPIRES_S),
            }
        );
        assert_eq!(
            rig.transport.urls(),
            [
                format!("https://api-v2.soundcloud.com/tracks/42?client_id={CLIENT_ID}"),
                format!(
                    "https://api-v2.soundcloud.com/media/soundcloud:tracks:42/fake/stream/progressive?track_authorization=FAKEauth&client_id={CLIENT_ID}"
                ),
            ]
        );
        let signed = format!("OAuth {TOKEN}");
        for headers in rig.transport.headers() {
            assert!(headers.contains(&("authorization", signed.clone())));
        }
        assert!(!format!("{stream:?}").contains("sndcdn"));
    }

    #[tokio::test]
    async fn a_song_soundcloud_will_not_stream_says_why_and_asks_for_no_address() {
        let whole = json!([{
            "url": "https://api-v2.soundcloud.com/media/x/stream/progressive",
            "snipped": false, "format": {"protocol": "progressive"}
        }]);
        let preview = json!([{
            "url": "https://api-v2.soundcloud.com/media/x/preview/progressive",
            "snipped": true, "format": {"protocol": "progressive"}
        }]);
        let encrypted = json!([{
            "url": "https://api-v2.soundcloud.com/media/x/stream/ctr-encrypted-hls",
            "snipped": false, "format": {"protocol": "ctr-encrypted-hls"}
        }]);
        for (policy, streamable, forms, why, said) in [
            (
                "SNIP",
                true,
                &preview,
                Unplayable::Preview,
                "SoundCloud only lets Lumen play a preview of this song",
            ),
            (
                "ALLOW",
                true,
                &preview,
                Unplayable::Preview,
                "SoundCloud only lets Lumen play a preview of this song",
            ),
            (
                "BLOCK",
                true,
                &whole,
                Unplayable::Blocked,
                "this song is not available here on SoundCloud",
            ),
            (
                "ALLOW",
                false,
                &whole,
                Unplayable::Refused,
                "SoundCloud does not let Lumen play this song",
            ),
            (
                "ALLOW",
                true,
                &encrypted,
                Unplayable::Refused,
                "SoundCloud does not let Lumen play this song",
            ),
        ] {
            let rig = rig();
            rig.answer(ok(json!({
                "id": 42, "policy": policy, "streamable": streamable,
                "media": {"transcodings": forms}
            })
            .to_string()));

            let error = rig.resolve().await.unwrap_err();

            assert_eq!(error, StreamFault::Barred(why).into(), "{policy} {forms}");
            assert_eq!(error.to_string(), said);
            assert!(error.is_about_the_song() && !error.worth_retrying());
            assert_eq!(rig.transport.sent(), 1);
        }
    }

    #[tokio::test]
    async fn a_song_that_resolves_loses_its_mark() {
        let library = Arc::new(crate::library::testing::memory().0);
        let marked = mark_soundcloud(&library, 42);
        let mut rig = rig();
        rig.resolver = rig.resolver.clearing_marks_in(Arc::clone(&library));
        rig.answer(status(404));
        rig.resolve().await.unwrap_err();
        assert!(library.unplayable(&marked).unwrap().is_some());
        rig.playable(EXPIRES_S);

        rig.resolve().await.unwrap();

        assert_eq!(library.unplayable(&marked).unwrap(), None);
    }

    #[tokio::test]
    async fn a_removed_song_is_said_to_be_no_longer_on_soundcloud() {
        let rig = rig();
        rig.answer(status(404));

        let error = rig.resolve().await.unwrap_err();

        assert_eq!(error, StreamFault::Barred(Unplayable::Gone).into());
        assert_eq!(error.to_string(), "this song is no longer on SoundCloud");
        assert!(error.is_about_the_song() && !error.worth_retrying());
        assert_eq!(rig.transport.sent(), 1);
    }

    #[tokio::test]
    async fn a_missing_address_leaves_the_other_form() {
        let rig = rig();
        rig.answer(track(42, &["hls", "progressive"]));
        rig.answer(status(404));
        rig.answer(link(&address(42, EXPIRES_S)));

        assert!(rig.resolve().await.is_ok());
        let urls = rig.transport.urls();
        assert!(urls[1].contains("/stream/progressive?"));
        assert!(urls[2].contains("/stream/hls?"));
    }

    #[tokio::test]
    async fn an_address_on_another_server_is_refused_with_a_fixed_text() {
        let rig = rig();
        rig.answer(track(42, &["progressive"]));
        rig.answer(link("https://evil.test/secret.mp3"));

        let error = rig.resolve().await.unwrap_err();

        assert_eq!(error, StreamFault::UnexpectedHost.into());
        assert_eq!(error.to_string(), "the audio was on an unexpected server");
    }

    #[tokio::test]
    async fn an_unreadable_reply_fails_and_no_address_is_made_up() {
        for replies in [
            vec![ok("<html></html>".to_owned())],
            vec![track(42, &["progressive"]), ok("{}".to_owned())],
        ] {
            let rig = rig();
            let sent = replies.len();
            replies.into_iter().for_each(|reply| rig.answer(reply));

            assert_eq!(rig.fault().await, StreamFault::Unexpected);
            assert_eq!(rig.transport.sent(), sent);
        }
    }

    #[tokio::test]
    async fn a_stream_is_asked_for_once_until_near_its_expiry() {
        let rig = rig();
        rig.playable(EXPIRES_S);
        rig.resolve().await.unwrap();
        rig.clock.advance(Duration::from_secs(3_600 - 61));
        rig.resolve().await.unwrap();
        assert_eq!(rig.transport.sent(), 2);

        rig.clock.advance(Duration::from_secs(2));
        rig.playable(EXPIRES_S + 3_600);

        let fresh = rig.resolve().await.unwrap();

        assert_eq!(fresh.expires_at, Some(EXPIRES_S + 3_600));
        assert_eq!(rig.transport.sent(), 4);
    }

    #[tokio::test]
    async fn two_resolves_at_once_send_one_sequence() {
        let rig = rig();
        rig.playable(EXPIRES_S);

        let (first, second) = tokio::join!(rig.resolve(), rig.resolve());

        assert_eq!(first, second);
        assert!(first.is_ok());
        assert_eq!(rig.transport.sent(), 2);
    }

    #[tokio::test]
    async fn a_forgotten_stream_is_resolved_afresh() {
        let rig = rig();
        for forget_all in [false, true] {
            rig.playable(EXPIRES_S);
            rig.resolve().await.unwrap();
            if forget_all {
                rig.resolver.forget_all();
            } else {
                rig.resolver.forget(&song("42"));
            }
        }
        rig.playable(EXPIRES_S);

        rig.resolve().await.unwrap();

        assert_eq!(rig.transport.sent(), 6);
    }

    #[tokio::test]
    async fn an_account_change_drops_the_streams() {
        let rig = rig();
        rig.playable(EXPIRES_S);
        rig.resolve().await.unwrap();

        rig.service.disconnect().unwrap();
        assert_eq!(rig.fault().await, StreamFault::Disconnected);

        let attempt = rig.service.begin_login();
        rig.service
            .complete_login(attempt, &session(TOKEN))
            .unwrap();
        // The web player's id went with the sign-out: it is looked up again.
        rig.answer(ok(
            r#"<script src="https://a-v2.sndcdn.com/assets/1-fake.js"></script>"#.to_owned(),
        ));
        rig.answer(ok(format!(r#"e={{client_id:"{CLIENT_ID}"}}"#)));
        rig.playable(EXPIRES_S);

        rig.resolve().await.unwrap();

        assert_eq!(rig.transport.sent(), 6);
    }

    #[tokio::test]
    async fn a_second_refusal_of_the_song_expires_the_sign_in() {
        let rig = rig();
        let rescrape = |rig: &Rig| {
            rig.answer(ok(
                r#"<script src="https://a-v2.sndcdn.com/assets/1-fake.js"></script>"#.to_owned(),
            ));
            rig.answer(ok(format!(r#"e={{client_id:"{CLIENT_ID}"}}"#)));
        };
        rig.answer(status(401));
        rescrape(&rig);
        rig.answer(status(401));

        assert_eq!(rig.fault().await, StreamFault::Expired);
        assert_eq!(rig.service.status().account, AccountStatus::Expired);
        assert_eq!(rig.fault().await, StreamFault::Expired);
        assert_eq!(rig.transport.sent(), 4);
    }

    #[tokio::test]
    async fn a_refused_address_is_the_songs_trouble_not_the_sign_ins() {
        let rig = rig();
        rig.answer(track(42, &["progressive", "hls"]));
        rig.answer(status(403));
        rig.answer(status(403));

        assert_eq!(rig.fault().await, StreamFault::Barred(Unplayable::Refused));
        assert_eq!(rig.service.status().account, AccountStatus::Connected);
        // Each form is asked once, and the id that just worked is kept.
        assert_eq!(rig.transport.sent(), 3);
    }

    #[tokio::test]
    async fn after_too_many_requests_nothing_more_is_sent() {
        let rig = rig();
        rig.answer(Response {
            status: 429,
            retry_after: Some("120".to_owned()),
            ..Response::default()
        });

        assert_eq!(rig.fault().await, StreamFault::RateLimited);
        assert!(matches!(
            rig.service.status().gate,
            GateView::CoolingDown { .. }
        ));
        assert_eq!(rig.fault().await, StreamFault::RateLimited);
        assert_eq!(rig.transport.sent(), 1);
    }

    #[tokio::test]
    async fn nothing_is_sent_for_an_unwanted_a_bad_or_a_foreign_ref() {
        let rig = rig();

        let unwanted = rig.resolver.resolve(&song("42"), || false).await;
        assert_eq!(unwanted, Err(StreamFault::Superseded.into()));
        for id in ["", "4x", "../me", "99999999999999999999999"] {
            let bad = rig.resolver.resolve(&song(id), || true).await;
            assert_eq!(bad, Err(StreamFault::BadId.into()), "{id}");
        }
        for kind in [SourceKind::YouTube, SourceKind::Spotify] {
            let reference = SourceRef {
                kind,
                id: "42".to_owned(),
            };
            let foreign = rig.resolver.resolve(&reference, || true).await;
            assert_eq!(foreign, Err(ResolveError::Unsupported));
        }
        assert_eq!(rig.transport.sent(), 0);
    }
}
