use std::time::Duration;

use serde_json::{Value, json};
use uuid::Uuid;

use super::*;
use crate::catalog::{SourceKind, SourceRef, Track};
use crate::secrets::fake::MemoryStore;
use crate::sources::youtube::testing::{
    FakeClock, FakeTransport, TempDir, cookie, music_page, signed_in_cookies,
};
use crate::sources::youtube::{Account, Cookie, GateView, Response, Session};

mod pull;
mod update;

const NOW: u64 = 1_700_000_000_000;

const LIKED_PAGE: &str = include_str!("../fixtures/import_liked.json");
const LIKED_NEXT: &str = include_str!("../fixtures/import_liked_next.json");
const SHELF: &str = include_str!("../fixtures/import_playlist.json");
const SHELF_NEXT: &str = include_str!("../fixtures/import_playlist_next.json");
const EMPTY: &str = include_str!("../fixtures/import_playlist_empty.json");
const LIBRARY: &str = include_str!("../fixtures/import_library.json");
const LIBRARY_NEXT: &str = include_str!("../fixtures/import_library_next.json");
const DELETED: &str = include_str!("../fixtures/import_playlist_deleted.json");

type Service = YouTube<MemoryStore, FakeTransport, FakeClock>;
type Run = Import<MemoryStore, FakeTransport, FakeClock>;

struct Fixture {
    _dir: TempDir,
    clock: FakeClock,
    transport: FakeTransport,
    account: Arc<Service>,
    library: Arc<Library>,
    wrote: Arc<Mutex<Vec<String>>>,
    import: Run,
}

impl Fixture {
    fn new() -> Self {
        let dir = TempDir::new();
        let clock = FakeClock::at(NOW);
        let transport = FakeTransport::default();
        let account = Arc::new(YouTube::new(
            Account::new(MemoryStore::default()),
            transport.clone(),
            clock.clone(),
            dir.path().join("youtube-gate.json"),
            |_| {},
        ));
        sign_in(&account, signed_in_cookies());
        let library = Arc::new(crate::library::testing::memory().0);
        let wrote = Arc::default();
        let import = start(&account, &library, &wrote);
        Self {
            _dir: dir,
            clock,
            transport,
            account,
            library,
            wrote,
            import,
        }
    }

    /// The app started again: the same library and account.
    fn restart(&mut self) {
        self.import = start(&self.account, &self.library, &self.wrote);
    }

    fn answer(&self, body: &str) {
        self.transport.answer(Ok(ok(body)));
    }

    fn status(&self, status: u16) {
        self.transport.answer(Ok(Response {
            status,
            ..Response::default()
        }));
    }

    /// A first page of songs that goes on at `next`, if given.
    fn songs(&self, videos: &[&str], next: Option<&str>) {
        self.answer(&shelf(videos, next).to_string());
    }

    /// A further page of songs.
    fn more(&self, videos: &[&str], next: Option<&str>) {
        let items = rows(videos, next);
        self.answer(
            &json!({"onResponseReceivedActions": [
                {"appendContinuationItemsAction": {"continuationItems": items}}
            ]})
            .to_string(),
        );
    }

    /// The only page of the library's playlists.
    fn lists(&self, ids: &[&str]) {
        let tiles: Vec<Value> = ids
            .iter()
            .map(|id| {
                json!({"musicTwoRowItemRenderer": {"title": {"runs": [{
                    "text": format!("Mix {id}"),
                    "navigationEndpoint": {"browseEndpoint": {"browseId": format!("VL{id}")}}
                }]}}})
            })
            .chain([json!({"musicTwoRowItemRenderer": {
                "title": {"runs": [{"text": "New playlist"}]},
                "navigationEndpoint": {"createPlaylistEndpoint": {}}
            }})])
            .collect();
        self.answer(&signed_in_page(
            "datasync",
            json!({"gridRenderer": {"items": tiles}}),
        ));
    }

    fn liked(&self) -> Vec<String> {
        let slice = self.library.youtube_slice(0, 100).unwrap();
        slice.tracks.into_iter().map(|row| row.title).collect()
    }

    fn entries(&self, id: &str) -> Vec<String> {
        let slice = self.library.playlist_slice(id, 0, 100).unwrap();
        slice.tracks.into_iter().map(|row| row.title).collect()
    }

    fn state(&self) -> ImportState {
        self.import.status().state
    }

    fn stopped(&self, with: &str) {
        let ImportState::Stopped { message } = self.state() else {
            panic!("not stopped: {:?}", self.state());
        };
        assert!(message.contains(with), "{message}");
    }
}

fn start(account: &Arc<Service>, library: &Arc<Library>, wrote: &Arc<Mutex<Vec<String>>>) -> Run {
    let wrote = Arc::clone(wrote);
    Import::new(Arc::clone(account), Arc::clone(library), |_| {})
        .on_playlist(move |id| wrote.lock().unwrap().push(id.to_owned()))
}

fn sign_in(account: &Service, cookies: Vec<Cookie>) {
    let session = Session::capture(music_page(), cookies).unwrap();
    let attempt = account.account().begin_login();
    account.complete_login(attempt, &session, |_| {}).unwrap();
}

/// Signed in again, which gives the session another name.
fn sign_in_again(account: &Service) {
    let mut cookies = signed_in_cookies();
    cookies.push(cookie("PREF", ".youtube.com"));
    sign_in(account, cookies);
}

fn ok(body: &str) -> Response {
    Response {
        status: 200,
        body: body.to_owned(),
        ..Response::default()
    }
}

fn signed_in_page(owner: &str, section: Value) -> String {
    json!({
        "responseContext": {
            "serviceTrackingParams": [
                {"service": "GFEEDBACK", "params": [{"key": "logged_in", "value": "1"}]}
            ],
            "mainAppWebResponseContext": {"datasyncId": owner}
        },
        "contents": {"singleColumnBrowseResultsRenderer": {"tabs": [
            {"tabRenderer": {"content": {"sectionListRenderer": {"contents": [section]}}}}
        ]}}
    })
    .to_string()
}

/// Rows of the songs `videos`, each titled by its video.
fn rows(videos: &[&str], next: Option<&str>) -> Vec<Value> {
    let column = |text: &str| json!({"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": text}]}}});
    let mut items: Vec<Value> = videos
        .iter()
        .map(|video| {
            json!({"musicResponsiveListItemRenderer": {
                "playlistItemData": {"videoId": video},
                "flexColumns": [column(video), column("Someone")]
            }})
        })
        .collect();
    if let Some(token) = next {
        items.push(json!({"continuationItemRenderer": {
            "continuationEndpoint": {"continuationCommand": {"token": token}}
        }}));
    }
    items
}

fn shelf(videos: &[&str], next: Option<&str>) -> Value {
    let section = json!({"musicPlaylistShelfRenderer": {"contents": rows(videos, next)}});
    serde_json::from_str(&signed_in_page("datasync", section)).unwrap()
}

#[tokio::test]
async fn likes_and_every_playlist_are_imported_in_order() {
    let f = Fixture::new();
    for page in [
        LIKED_PAGE,
        LIKED_NEXT,
        LIBRARY,
        LIBRARY_NEXT,
        SHELF,
        SHELF_NEXT,
        EMPTY,
        LIKED_PAGE,
        LIKED_NEXT,
    ] {
        f.answer(page);
    }

    f.import.run().await;

    assert_eq!(f.state(), ImportState::Done);
    // The greyed songs are not in the library, so they are left out.
    let liked = ["Paper Lanterns", "Harbor Session", "Salt Road"];
    assert_eq!(f.liked(), liked);
    assert_eq!(f.entries("youtube-PLfakeRoad"), ["Long Tide", "Low Sun"]);
    assert_eq!(f.entries("youtube-PLfakeRain"), Vec::<String>::new());
    assert_eq!(f.entries("youtube-PLfakeLate"), liked);
    assert_eq!(f.library.playlists().unwrap().len(), 3);
    assert_eq!(
        *f.wrote.lock().unwrap(),
        [
            "youtube-PLfakeRoad",
            "youtube-PLfakeRain",
            "youtube-PLfakeLate"
        ]
    );
    let status = f.import.status();
    assert_eq!((status.imported, status.read), (3, 3));
    assert_eq!(
        status.playlists,
        Some(PlaylistProgress { done: 3, total: 3 })
    );

    let (urls, bodies) = (f.transport.urls(), f.transport.bodies());
    assert_eq!(urls.len(), 9);
    for (at, asked) in [
        (0, r#""browseId":"VLLM""#),
        (1, r#""continuation":"fake-liked-page-2""#),
        (2, r#""browseId":"FEmusic_liked_playlists""#),
        (3, r#""browseId":"FEmusic_liked_playlists""#),
        (4, r#""browseId":"VLPLfakeRoad""#),
        (6, r#""browseId":"VLPLfakeRain""#),
    ] {
        assert!(bodies[at].contains(asked), "{at}: {}", bodies[at]);
    }
    assert!(urls[3].ends_with("&ctoken=fake-grid-page-2&continuation=fake-grid-page-2"));
    assert!(urls[5].ends_with("&ctoken=fake%3D%3Dpage-2&continuation=fake%3D%3Dpage-2"));
    // One request at a time, a second apart at the least.
    assert_eq!(f.clock.slept(), [Duration::from_secs(1); 8]);
}

#[tokio::test]
async fn a_greyed_song_the_library_knows_keeps_its_place() {
    let f = Fixture::new();
    let known = Track {
        id: Uuid::from_u128(7),
        title: "Known before".to_owned(),
        artists: vec!["Ada Brook".to_owned()],
        album: None,
        duration_ms: 1_000,
        artwork_url: None,
        isrc: None,
        sources: vec![SourceRef {
            kind: SourceKind::YouTube,
            id: "goneVideo01".to_owned(),
        }],
    };
    f.library.keep(&known).unwrap();
    f.answer(LIKED_PAGE);
    f.answer(LIKED_NEXT);
    f.lists(&[]);

    f.import.run().await;

    assert_eq!(
        f.liked(),
        [
            "Paper Lanterns",
            "Known before",
            "Harbor Session",
            "Salt Road"
        ]
    );
}

#[tokio::test]
async fn an_account_with_nothing_imports_nothing() {
    let f = Fixture::new();
    f.answer(EMPTY);
    f.lists(&[]);

    f.import.run().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.import.status().imported, 0);
    assert!(f.library.playlists().unwrap().is_empty());
    assert_eq!(f.transport.sent(), 2);
}

#[tokio::test]
async fn a_second_import_adds_nothing_twice_and_updates_playlists_in_place() {
    let f = Fixture::new();
    f.songs(&["songVideo01", "songVideo02"], None);
    f.lists(&["PL9"]);
    f.songs(&["songVideo01", "songVideo03"], None);
    f.import.run().await;

    f.songs(&["songVideo04", "songVideo01"], None);
    f.lists(&["PL9"]);
    f.songs(&["songVideo03"], None);
    f.import.run().await;

    assert_eq!(f.liked(), ["songVideo04", "songVideo01", "songVideo02"]);
    // An update only adds: the songs it holds stay.
    assert_eq!(f.entries("youtube-PL9"), ["songVideo01", "songVideo03"]);
    assert_eq!(f.library.playlists().unwrap().len(), 1);
    assert_eq!(f.state(), ImportState::Done);
}

#[tokio::test]
async fn a_429_stops_the_import_and_it_goes_on_from_that_page() {
    let mut f = Fixture::new();
    f.songs(&["songVideo01"], Some("two"));
    f.status(429);
    f.import.run().await;
    f.stopped("slow down");
    let sent = f.transport.sent();

    // Asked again during the cool-down: nothing is sent.
    f.import.run().await;
    f.stopped("cooling down");
    assert_eq!(f.transport.sent(), sent);

    f.restart();
    assert_eq!(f.state(), ImportState::Paused);
    f.clock.advance(Duration::from_secs(3_600));
    assert_eq!(f.account.status().gate, GateView::Ready);
    f.more(&["songVideo02"], None);
    f.lists(&[]);
    f.import.run().await;

    assert_eq!(f.liked(), ["songVideo01", "songVideo02"]);
    assert!(f.transport.bodies()[sent].contains(r#""continuation":"two""#));
    assert_eq!(f.state(), ImportState::Done);
}

#[tokio::test]
async fn a_refused_sign_in_stops_the_import_and_nothing_more_is_sent() {
    let f = Fixture::new();
    f.songs(&["songVideo01"], Some("two"));
    f.status(401);

    f.import.run().await;

    f.stopped("refused the session");
    f.import.run().await;
    f.stopped("expired");
    assert_eq!(f.transport.sent(), 2);
    assert_eq!(f.liked(), ["songVideo01"]);
}

#[tokio::test]
async fn without_a_sign_in_nothing_is_sent() {
    let f = Fixture::new();
    f.account.disconnect(|_| {}).unwrap();

    f.import.run().await;

    f.stopped("not signed in");
    assert_eq!(f.transport.sent(), 0);
}

#[tokio::test]
async fn an_unreadable_reply_never_empties_an_imported_playlist() {
    let f = Fixture::new();
    f.songs(&[], None);
    f.lists(&["PL9"]);
    f.songs(&["songVideo01"], None);
    f.import.run().await;

    f.songs(&[], None);
    f.lists(&["PL9"]);
    f.answer(&signed_in_page("datasync", json!({"somethingNew": {}})));
    f.import.run().await;

    f.stopped("unexpected answer");
    assert_eq!(f.entries("youtube-PL9"), ["songVideo01"]);
}

#[tokio::test]
async fn a_token_that_does_not_move_on_stops_the_import() {
    let f = Fixture::new();
    f.songs(&["songVideo01"], Some("two"));
    f.more(&["songVideo02"], Some("two"));

    f.import.run().await;

    f.stopped("unexpected answer");
    assert_eq!(f.transport.sent(), 2);
}

#[test]
fn a_list_without_an_end_is_given_up() {
    let (library, _) = crate::library::testing::memory();
    let import = YoutubeImport {
        pages: MAX_PAGES - 1,
        ..library.begin_youtube_import("login").unwrap()
    };

    let more = Some(Continuation::Body("more".to_owned()));
    assert_eq!(turned(&import, more, None), None);
    assert_eq!(
        turned(&import, None, None).map(|after| after.pages),
        Some(0)
    );
}

#[tokio::test]
async fn a_way_on_that_stopped_working_is_read_from_the_start_again() {
    let f = Fixture::new();
    f.songs(&["songVideo01"], Some("old"));
    f.status(400);
    f.import.run().await;
    f.status(400);
    f.import.run().await;
    f.stopped("unexpected answer");

    f.songs(&["songVideo01"], Some("new"));
    f.more(&["songVideo02"], None);
    f.lists(&[]);
    f.import.run().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.liked(), ["songVideo01", "songVideo02"]);
    assert_eq!(f.import.status().read, 2);
    assert!(f.transport.bodies()[3].contains(r#""browseId":"VLLM""#));
}

#[tokio::test]
async fn a_playlist_that_is_gone_is_left_out() {
    let f = Fixture::new();
    f.songs(&[], None);
    f.lists(&["PL9", "PL10"]);
    f.status(404);
    f.songs(&["songVideo01"], None);

    f.import.run().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.entries("youtube-PL10"), ["songVideo01"]);
    assert_eq!(f.library.playlists().unwrap().len(), 1);
}

#[tokio::test]
async fn a_playlist_that_stays_unreadable_is_left_out_at_the_third_try() {
    let f = Fixture::new();
    f.songs(&[], None);
    f.lists(&["PL9", "PL10"]);
    for _ in 0..3 {
        f.status(500);
        f.import.run().await;
    }
    // Three failures in a row pause the gate, as everywhere.
    f.stopped("paused");
    f.account.resume();
    f.songs(&["songVideo01"], None);

    f.import.run().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.entries("youtube-PL10"), ["songVideo01"]);
    assert_eq!(f.library.playlists().unwrap().len(), 1);
    assert!(f.transport.bodies()[5].contains(r#""browseId":"VLPL10""#));
}

#[tokio::test]
async fn a_playlist_that_keeps_failing_on_its_third_page_is_left_out() {
    let f = Fixture::new();
    f.songs(&[], None);
    f.lists(&["PL9", "PL10"]);
    f.songs(&["songVideo01"], Some("two"));
    f.more(&["songVideo02"], Some("three"));
    f.status(500);
    f.import.run().await;
    f.status(500);
    f.import.run().await;
    f.stopped("unexpected answer");

    // Read from the start again: the first two pages do not forgive the third.
    f.songs(&["songVideo01"], Some("two"));
    f.more(&["songVideo02"], Some("three"));
    f.status(500);
    f.songs(&["songVideo03"], None);
    f.import.run().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.entries("youtube-PL10"), ["songVideo03"]);
    assert_eq!(f.library.playlists().unwrap().len(), 1);
}

#[tokio::test]
async fn a_playlist_whose_way_on_goes_in_a_circle_is_left_out() {
    let f = Fixture::new();
    f.songs(&[], None);
    f.lists(&["PL9", "PL10"]);
    f.songs(&["songVideo01"], Some("two"));
    f.more(&["songVideo02"], Some("three"));
    f.more(&["songVideo02"], Some("three"));
    f.import.run().await;
    f.more(&["songVideo02"], Some("three"));
    f.import.run().await;
    f.stopped("unexpected answer");

    f.songs(&["songVideo01"], Some("two"));
    f.more(&["songVideo02"], Some("three"));
    f.more(&["songVideo02"], Some("three"));
    f.songs(&["songVideo03"], None);
    f.import.run().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.entries("youtube-PL10"), ["songVideo03"]);
    assert_eq!(f.library.playlists().unwrap().len(), 1);
}

#[tokio::test]
async fn liked_songs_that_are_all_deleted_do_not_hold_the_import_up() {
    let f = Fixture::new();
    f.answer(DELETED);
    f.lists(&[]);

    f.import.run().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.liked(), Vec::<String>::new());
}

#[tokio::test]
async fn a_changed_shape_never_replaces_an_imported_playlist() {
    let f = Fixture::new();
    f.songs(&[], None);
    f.lists(&["PL9"]);
    f.songs(&["songVideo01", "songVideo02"], None);
    f.import.run().await;

    // One greyed row Lumen knows among rows whose video it no longer finds.
    let moved = json!({"musicResponsiveListItemRenderer": {
        "overlay": {"musicItemThumbnailOverlayRenderer": {"content": {
            "musicPlayButtonRenderer": {}
        }}}
    }});
    let greyed = json!({"musicResponsiveListItemRenderer": {
        "musicItemRendererDisplayPolicy": "MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT"
    }});
    let section = json!({"musicPlaylistShelfRenderer": {
        "contents": [greyed, moved.clone(), moved]
    }});
    f.songs(&[], None);
    f.lists(&["PL9"]);
    f.answer(&signed_in_page("datasync", section));
    f.import.run().await;

    f.stopped("unexpected answer");
    assert_eq!(f.entries("youtube-PL9"), ["songVideo01", "songVideo02"]);
}

#[tokio::test]
async fn cancelling_keeps_what_was_read() {
    let f = Fixture::new();
    f.songs(&["songVideo01"], Some("two"));
    f.status(500);
    f.import.run().await;

    f.import.cancel();

    assert_eq!(f.state(), ImportState::Idle);
    assert!(f.library.youtube_import().unwrap().unwrap().finished);
    assert_eq!(f.liked(), ["songVideo01"]);
}

#[tokio::test]
async fn a_reply_that_comes_after_cancel_is_dropped() {
    let f = Fixture::new();
    let answer = f.transport.hold();

    tokio::join!(f.import.run(), async {
        tokio::task::yield_now().await;
        f.import.cancel();
        let late = ok(&shelf(&["songVideo01"], None).to_string());
        answer.send(Ok(late)).unwrap();
    });

    assert_eq!(f.state(), ImportState::Idle);
    assert_eq!(f.liked(), Vec::<String>::new());
    assert_eq!(f.transport.sent(), 1);
}

#[tokio::test]
async fn the_same_account_signed_in_again_goes_on_where_it_was() {
    let f = Fixture::new();
    f.songs(&["songVideo01"], Some("two"));
    f.status(500);
    f.import.run().await;
    sign_in_again(&f.account);

    // The first request asks whose account this is.
    f.lists(&[]);
    f.more(&["songVideo02"], None);
    f.lists(&[]);
    f.import.run().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.liked(), ["songVideo01", "songVideo02"]);
    assert!(f.transport.bodies()[3].contains(r#""continuation":"two""#));
}

#[tokio::test]
async fn another_account_starts_over() {
    let f = Fixture::new();
    f.songs(&["songVideo01"], Some("two"));
    f.status(500);
    f.import.run().await;
    sign_in_again(&f.account);

    f.answer(&signed_in_page("someone else", json!({"gridRenderer": {}})));
    f.songs(&["songVideo09"], None);
    f.lists(&[]);
    f.import.run().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.liked(), ["songVideo09", "songVideo01"]);
    assert!(f.transport.bodies()[3].contains(r#""browseId":"VLLM""#));
}
