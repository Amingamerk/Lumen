//! A song's related songs from the request to the kept answer, over a fake
//! network, a fake clock and an in-memory library.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::task::yield_now;

use super::*;
use crate::catalog::{SourceKind, SourceRef, Track};
use crate::library::testing::{memory, song};
use crate::sources::soundcloud::session::fake::{REFRESH, TOKEN, jwt, session};
use crate::sources::soundcloud::testing::{
    CLIENT_ID, Service, connected, ok, status, web_player, without_client_id,
};
use crate::sources::youtube::testing::{FakeClock, FakeTransport, TempDir};
use crate::sources::youtube::{Response, TransportError};
use crate::sources::{Source, SourceError};

const RELATED: &str = include_str!("../../fixtures/related.json");
const SEED: &str = "123";
const DAY: Duration = Duration::from_secs(24 * 3_600);

struct Fixture {
    _dir: TempDir,
    clock: FakeClock,
    transport: FakeTransport,
    library: Arc<Library>,
    service: Arc<Service>,
}

/// Signed in, with the web player's id known and radios kept.
fn fixture() -> Fixture {
    let dir = TempDir::new();
    // One clock for both, so the library's day is the one a test moves.
    let (library, clock) = memory();
    let library = Arc::new(library);
    let transport = FakeTransport::default();
    let service = connected(&dir, &clock, transport.clone());
    service.keep_radios_in(Arc::clone(&library));
    Fixture {
        _dir: dir,
        clock,
        transport,
        library,
        service,
    }
}

impl Fixture {
    fn answer(&self, response: Response) {
        self.transport.answer(Ok(response));
    }

    async fn radio(&self) -> Result<Vec<Track>, ServiceError> {
        self.service.radio(SEED, || true).await
    }

    fn log_in(&self, token: &str) {
        let attempt = self.service.begin_login();
        let done = self.service.complete_login(attempt, &session(token));
        assert_eq!(done, Ok(true));
    }
}

fn titles(songs: &[Track]) -> Vec<&str> {
    songs.iter().map(|song| song.title.as_str()).collect()
}

fn too_many(retry_after: &str) -> Response {
    Response {
        status: 429,
        retry_after: Some(retry_after.to_owned()),
        ..Response::default()
    }
}

fn signed(transport: &FakeTransport) -> Vec<bool> {
    let headers = transport.headers();
    headers
        .iter()
        .map(|headers| headers.iter().any(|(name, _)| *name == "authorization"))
        .collect()
}

#[tokio::test]
async fn a_radio_is_one_page_asked_of_the_web_api_and_only_once() {
    let f = fixture();
    f.answer(ok(RELATED.to_owned()));

    let first = f.radio().await.unwrap();
    let again = f.radio().await.unwrap();

    assert_eq!(first, again);
    // One page: the reply names a next one, which is never read.
    assert_eq!(
        f.transport.urls(),
        [format!(
            "https://api-v2.soundcloud.com/tracks/123/related?client_id={CLIENT_ID}\
             &limit=50&offset=0&linked_partitioning=1"
        )]
    );
    assert_eq!(f.transport.methods(), ["GET"]);
    assert_eq!(signed(&f.transport), [true]);
}

#[tokio::test]
async fn blocked_preview_and_encrypted_songs_and_the_seed_are_left_out() {
    let f = fixture();
    f.answer(ok(RELATED.to_owned()));

    let songs = f.radio().await.unwrap();

    assert_eq!(
        titles(&songs),
        ["Harbour Lights", "Glass Garden", "Slow Ferry"]
    );
    assert_eq!(
        songs[1].sources,
        [SourceRef {
            kind: SourceKind::SoundCloud,
            id: "208".to_owned()
        }]
    );
    assert_eq!(songs[1].isrc.as_deref(), Some("ZZFAK2400001"));
}

#[tokio::test]
async fn the_source_trait_gives_the_same_songs_and_only_for_its_own_refs() {
    let f = fixture();
    f.answer(ok(RELATED.to_owned()));
    let seed = |kind| SourceRef {
        kind,
        id: SEED.to_owned(),
    };

    for kind in [SourceKind::YouTube, SourceKind::Spotify] {
        let outcome = f.service.related(&seed(kind), || true).await;
        assert_eq!(outcome, Err(SourceError::Unsupported));
    }
    assert_eq!(f.transport.sent(), 0);
    let songs = f
        .service
        .related(&seed(SourceKind::SoundCloud), || true)
        .await
        .unwrap();

    assert_eq!(songs.len(), 3);
    assert_eq!(f.transport.sent(), 1);
}

#[tokio::test]
async fn an_id_that_is_no_number_is_never_sent() {
    let f = fixture();

    for id in ["", "fixture-3", "12/../me", "+12"] {
        assert_eq!(f.service.radio(id, || true).await, Ok(Vec::new()), "{id}");
    }

    assert_eq!(f.transport.sent(), 0);
}

#[tokio::test]
async fn the_token_goes_to_the_web_api_alone() {
    let dir = TempDir::new();
    let clock = FakeClock::at(1_700_000_000_000);
    let transport = FakeTransport::default();
    let (service, _) = without_client_id(&dir, &clock, transport.clone());
    for reply in web_player() {
        transport.answer(Ok(reply));
    }
    transport.answer(Ok(ok(RELATED.to_owned())));

    service.radio(SEED, || true).await.unwrap();

    for (url, signed) in transport.urls().iter().zip(signed(&transport)) {
        assert_eq!(
            signed,
            url.starts_with("https://api-v2.soundcloud.com/"),
            "{url}"
        );
    }
    assert_eq!(signed(&transport), [false, false, true]);
}

#[tokio::test]
async fn a_kept_radio_sends_nothing_also_after_a_restart() {
    let f = fixture();
    f.answer(ok(RELATED.to_owned()));
    let first = f.radio().await.unwrap();
    let (again, _) = without_client_id(&TempDir::new(), &f.clock, f.transport.clone());
    again.keep_radios_in(Arc::clone(&f.library));

    let kept = again.radio(SEED, || true).await.unwrap();

    assert_eq!(kept, first);
    assert_eq!(f.transport.sent(), 1);
}

#[tokio::test]
async fn a_kept_radio_is_asked_for_again_after_a_day() {
    let f = fixture();
    f.answer(ok(RELATED.to_owned()));
    f.radio().await.unwrap();

    f.clock.advance(DAY - Duration::from_secs(5));
    f.radio().await.unwrap();
    assert_eq!(f.transport.sent(), 1);

    f.clock.advance(Duration::from_secs(10));
    f.answer(ok(r#"{"collection": []}"#.to_owned()));

    assert_eq!(f.radio().await, Ok(Vec::new()));
    assert_eq!(f.transport.sent(), 2);
}

#[tokio::test]
async fn signed_out_or_expired_sends_nothing() {
    let f = fixture();
    f.answer(ok(RELATED.to_owned()));
    f.radio().await.unwrap();

    f.service.disconnect().unwrap();

    assert_eq!(f.radio().await, Err(ServiceError::Disconnected));
    assert_eq!(f.transport.sent(), 1);
}

#[tokio::test]
async fn the_login_of_kept_radios_is_told_without_a_request() {
    let f = fixture();
    f.answer(too_many("60"));
    f.radio().await.unwrap_err();

    // Also while the gate lets nothing through: nothing is sent for it.
    let login = f.service.shown_login().unwrap();

    assert!(f.service.ready_login().is_err());
    let kind = SourceKind::SoundCloud;
    f.library.keep_radio(kind, &login, SEED, &[]).unwrap();
    assert_eq!(f.radio().await, Ok(Vec::new()));
    assert_eq!(f.transport.sent(), 1);
    f.service.disconnect().unwrap();
    assert_eq!(f.service.shown_login(), None);
}

#[tokio::test]
async fn a_429_cools_down_for_retry_after_and_nothing_is_retried() {
    let f = fixture();
    f.answer(ok(RELATED.to_owned()));
    f.radio().await.unwrap();
    f.answer(too_many("600"));

    let outcome = f.service.radio("456", || true).await;

    assert_eq!(outcome, Err(ServiceError::RateLimited));
    assert_eq!(
        f.service.status().gate,
        GateView::CoolingDown {
            until_ms: f.clock.wall_ms() + 600_000
        }
    );
    // A kept answer is still given; anything else sends nothing.
    assert_eq!(f.radio().await.unwrap().len(), 3);
    assert_eq!(
        f.service.radio("456", || true).await,
        Err(ServiceError::Gate(GateError::CoolingDown))
    );
    assert_eq!(f.transport.sent(), 2);
}

#[tokio::test]
async fn a_captcha_is_a_bot_check_and_a_paused_gate_sends_nothing() {
    for reply in [
        Response {
            status: 403,
            body: r#"{"url":"https://geo.captcha-delivery.com/captcha/"}"#.to_owned(),
            ..Response::default()
        },
        ok("<html>captcha</html>".to_owned()),
    ] {
        let f = fixture();
        f.answer(reply);

        assert_eq!(f.radio().await, Err(ServiceError::Blocked));
        assert_eq!(f.radio().await, Err(ServiceError::Gate(GateError::Paused)));
        assert_eq!(f.transport.sent(), 1);
    }
}

#[tokio::test]
async fn a_refusal_rescrapes_once_and_a_second_one_expires_the_session() {
    for refusal in [401, 403] {
        let f = fixture();
        f.answer(status(refusal));
        for reply in web_player() {
            f.answer(reply);
        }
        f.answer(status(refusal));

        assert_eq!(f.radio().await, Err(ServiceError::Expired));
        assert_eq!(f.radio().await, Err(ServiceError::Expired));
        assert_eq!(f.transport.sent(), 4);
    }
}

#[tokio::test]
async fn a_refusal_followed_by_an_answer_keeps_the_session() {
    let f = fixture();
    f.answer(status(401));
    for reply in web_player() {
        f.answer(reply);
    }
    f.answer(ok(RELATED.to_owned()));

    assert_eq!(f.radio().await.unwrap().len(), 3);
    assert_eq!(f.transport.sent(), 4);
}

#[tokio::test]
async fn a_song_that_is_gone_has_no_related_songs() {
    let f = fixture();
    f.answer(status(404));

    assert_eq!(f.radio().await, Ok(Vec::new()));
    assert_eq!(f.radio().await, Ok(Vec::new()));
    assert_eq!(f.transport.sent(), 1);
}

#[tokio::test]
async fn an_unusable_reply_fails_and_is_not_kept() {
    let f = fixture();
    for (reply, expected) in [
        (Ok(ok("<html></html>".to_owned())), ServiceError::Unexpected),
        (Ok(status(500)), ServiceError::Unexpected),
        (Err(TransportError::Connect), ServiceError::Offline),
    ] {
        f.transport.answer(reply);

        assert_eq!(f.radio().await, Err(expected));
        f.clock.advance(Duration::from_secs(3_600));
    }
    assert_eq!(f.transport.sent(), 3);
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
    let wanted = AtomicBool::new(true);
    let second = async {
        yield_now().await;
        wanted.store(false, Ordering::SeqCst);
        held.send(Ok(ok(RELATED.to_owned()))).unwrap();
    };

    let (first, waiting, ()) = tokio::join!(
        f.service.radio(SEED, || true),
        f.service.radio("456", || wanted.load(Ordering::SeqCst)),
        second
    );

    assert!(first.is_ok());
    assert_eq!(waiting, Err(ServiceError::Gate(GateError::Superseded)));
    assert_eq!(f.transport.sent(), 1);
}

#[tokio::test]
async fn a_seed_answered_while_it_waited_sends_nothing_more() {
    let f = fixture();
    let held = f.transport.hold();
    let answer = async {
        yield_now().await;
        held.send(Ok(ok(RELATED.to_owned()))).unwrap();
    };

    let (first, second, ()) = tokio::join!(f.radio(), f.radio(), answer);

    assert_eq!(first, second);
    assert_eq!(f.transport.sent(), 1);
}

#[tokio::test]
async fn a_disconnect_or_a_new_login_drops_the_kept_radios_of_soundcloud_alone() {
    let f = fixture();
    let youtube = vec![song(1)];
    f.library
        .keep_radio(SourceKind::YouTube, "yt-login", "seed", &youtube)
        .unwrap();
    let kept = |token: &str| {
        let login = session(token).login_id();
        f.library
            .radio(SourceKind::SoundCloud, &login, SEED)
            .unwrap()
    };
    f.answer(ok(RELATED.to_owned()));
    f.radio().await.unwrap();
    assert!(kept(TOKEN).is_some());

    f.log_in("2-000000-0000000-OTHERtokenFAKE");

    assert_eq!(kept(TOKEN), None);
    f.answer(ok(RELATED.to_owned()));
    f.radio().await.unwrap();
    f.service.disconnect().unwrap();
    assert_eq!(kept("2-000000-0000000-OTHERtokenFAKE"), None);
    assert_eq!(
        f.library
            .radio(SourceKind::YouTube, "yt-login", "seed")
            .unwrap(),
        Some(youtube)
    );
}

#[tokio::test]
async fn a_late_answer_for_a_login_that_is_gone_is_not_kept() {
    let f = fixture();
    let held = f.transport.hold();
    let leave = async {
        yield_now().await;
        f.service.disconnect().unwrap();
        held.send(Ok(ok(RELATED.to_owned()))).unwrap();
    };

    let (_, ()) = tokio::join!(f.radio(), leave);

    let login = session(TOKEN).login_id();
    assert_eq!(
        f.library
            .radio(SourceKind::SoundCloud, &login, SEED)
            .unwrap(),
        None
    );
}

#[test]
fn a_login_id_tells_logins_apart_and_holds_no_token() {
    let one = session(TOKEN).login_id();

    assert_eq!(one, session(TOKEN).login_id());
    assert_ne!(one, session("2-000000-0000000-OTHERtokenFAKE").login_id());
    assert!(!one.contains(TOKEN));
}

#[tokio::test]
async fn a_kept_answer_is_read_without_a_request() {
    let f = fixture();
    let seed = |kind| SourceRef {
        kind,
        id: SEED.to_owned(),
    };
    let own = seed(SourceKind::SoundCloud);
    assert_eq!(f.service.kept_related(&own), None);
    f.answer(ok(RELATED.to_owned()));
    let songs = f.radio().await.unwrap();

    assert_eq!(f.service.kept_related(&own), Some(songs));
    assert_eq!(f.service.kept_related(&seed(SourceKind::YouTube)), None);
    assert_eq!(f.transport.sent(), 1);
}

#[tokio::test]
async fn kept_radios_survive_a_new_token_also_for_a_login_stored_without_a_name() {
    let f = fixture();
    let now_s = f.clock.wall_ms() / 1_000;
    let until = |exp: u64| jwt(&serde_json::json!({ "exp": exp }));
    f.service
        .update(f.service.generation(), |stored| {
            stored.oauth_token = until(now_s + 1_000);
            stored.refresh_token = Some(REFRESH.to_owned());
            stored.login_id = None;
        })
        .unwrap();
    let login = f.service.shown_login();
    f.answer(ok(RELATED.to_owned()));
    let first = f.radio().await.unwrap();

    f.clock.advance(Duration::from_secs(800));
    let tokens = serde_json::json!({
        "access_token": until(now_s + 90_000),
        "refresh_token": "FAKErefreshFAKE0002"
    });
    f.answer(ok(tokens.to_string()));
    f.answer(ok(RELATED.to_owned()));
    f.service.radio("456", || true).await.unwrap();
    assert_eq!(f.transport.methods(), ["GET", "POST", "GET"]);

    assert_eq!(f.service.shown_login(), login);
    assert_eq!(f.radio().await.unwrap(), first);
    assert_eq!(f.transport.sent(), 3);
}

/// The library's connection, taken by another thread until it is let go of or,
/// failing that, five seconds have passed.
fn busy_library(library: &Arc<Library>) -> (impl FnOnce(), std::thread::JoinHandle<bool>) {
    let (held, is_held) = std::sync::mpsc::channel();
    let (let_go, asked) = std::sync::mpsc::channel();
    let library = Arc::clone(library);
    let holder = std::thread::spawn(move || {
        let _busy = library.hold();
        held.send(()).unwrap();
        asked.recv_timeout(Duration::from_secs(5)).is_ok()
    });
    is_held.recv().unwrap();
    (
        move || {
            let _ = let_go.send(());
        },
        holder,
    )
}

#[tokio::test]
async fn a_busy_library_does_not_hold_up_the_async_worker_on_a_kept_radio() {
    let f = fixture();
    f.answer(ok(RELATED.to_owned()));
    let first = f.radio().await.unwrap();
    let (let_go, holder) = busy_library(&f.library);

    // Polled after the radio, so it runs only if the radio gives way.
    let (again, ()) = tokio::join!(f.radio(), async { let_go() });

    assert!(
        holder.join().unwrap(),
        "the radio waited on the runtime's thread"
    );
    assert_eq!(again.unwrap(), first);
}

#[tokio::test]
async fn a_busy_library_does_not_hold_up_the_async_worker_when_a_radio_is_kept() {
    let f = fixture();
    let held = f.transport.hold();
    let service = Arc::clone(&f.service);
    let radio = tokio::spawn(async move { service.radio(SEED, || true).await });
    while f.transport.sent() < 1 {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    let (let_go, holder) = busy_library(&f.library);
    held.send(Ok(ok(RELATED.to_owned()))).unwrap();

    let other = async {
        // Long enough for the radio to reach the write.
        tokio::time::sleep(Duration::from_millis(200)).await;
        let_go();
    };
    let (radio, ()) = tokio::join!(radio, other);

    assert!(
        holder.join().unwrap(),
        "the radio was kept on the runtime's thread"
    );
    assert!(!radio.unwrap().unwrap().is_empty());
}
