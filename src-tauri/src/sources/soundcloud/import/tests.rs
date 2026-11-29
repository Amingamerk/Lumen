use serde_json::{Value, json};

use super::*;
use crate::secrets::fake::MemoryStore;
use crate::sources::soundcloud::search::fake::track;
use crate::sources::soundcloud::testing::{CLIENT_ID, Service, connected, ok, status};
use crate::sources::youtube::Response;
use crate::sources::youtube::testing::{FakeClock, FakeTransport, TempDir};

const NOW: u64 = 1_700_000_000_000;
const LIKES: &str = "https://api-v2.soundcloud.com/users/42/track_likes";
const LISTS: &str = "https://api-v2.soundcloud.com/users/42/playlists_without_albums";

type Run = Import<MemoryStore, FakeTransport, FakeClock>;

struct Fixture {
    _dir: TempDir,
    clock: FakeClock,
    transport: FakeTransport,
    account: Arc<Service>,
    library: Arc<Library>,
    import: Run,
}

impl Fixture {
    fn new() -> Self {
        let dir = TempDir::new();
        let clock = FakeClock::at(NOW);
        let transport = FakeTransport::default();
        let account = connected(&dir, &clock, transport.clone());
        let library = Arc::new(crate::library::testing::memory().0);
        let import = Import::new(Arc::clone(&account), Arc::clone(&library), |_| {});
        Self {
            _dir: dir,
            clock,
            transport,
            account,
            library,
            import,
        }
    }

    /// The app started again: the same library and account.
    fn restart(&mut self) {
        self.import = Import::new(Arc::clone(&self.account), Arc::clone(&self.library), |_| {});
    }

    fn answer(&self, response: Response) {
        self.transport.answer(Ok(response));
    }

    fn me(&self) {
        self.answer(ok(
            json!({"id": 42, "username": "Test Listener"}).to_string()
        ));
    }

    fn likes(&self, ids: &[u64], next: Option<&str>) {
        let items: Vec<Value> = ids
            .iter()
            .map(|id| json!({"track": track(*id, &format!("Song {id}"))}))
            .collect();
        let next = next.map(|offset| format!("{LIKES}?offset={offset}&limit=50"));
        self.answer(ok(
            json!({"collection": items, "next_href": next}).to_string()
        ));
    }

    fn lists(&self, ids: &[u64]) {
        let items: Vec<Value> = ids
            .iter()
            .map(|id| json!({"kind": "playlist", "id": id, "title": format!("Mix {id}")}))
            .collect();
        self.answer(ok(
            json!({"collection": items, "next_href": null}).to_string()
        ));
    }

    /// A playlist whose first song is described and the others only named.
    fn playlist(&self, id: u64, first: u64, others: &[u64]) {
        let mut tracks = vec![track(first, &format!("Song {first}"))];
        tracks.extend(others.iter().map(|id| json!({"id": id, "kind": "track"})));
        self.answer(ok(
            json!({"kind": "playlist", "id": id, "tracks": tracks}).to_string()
        ));
    }

    fn songs(&self, ids: &[u64]) {
        let items: Vec<Value> = ids
            .iter()
            .map(|id| track(*id, &format!("Song {id}")))
            .collect();
        self.answer(ok(Value::from(items).to_string()));
    }

    fn liked(&self) -> Vec<String> {
        let slice = self.library.soundcloud_slice(0, 100).unwrap();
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

#[tokio::test]
async fn two_pages_of_likes_are_imported_in_order() {
    let f = Fixture::new();
    f.me();
    f.likes(&[3, 1], Some("b"));
    f.likes(&[2], None);
    f.lists(&[]);

    f.import.run().await;

    assert_eq!(f.liked(), ["Song 3", "Song 1", "Song 2"]);
    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.import.status().imported, 3);
    assert_eq!(
        f.transport.urls()[1..],
        [
            format!("{LIKES}?client_id={CLIENT_ID}&limit=50&linked_partitioning=1"),
            format!("{LIKES}?offset=b&limit=50&client_id={CLIENT_ID}"),
            format!("{LISTS}?client_id={CLIENT_ID}&limit=50&linked_partitioning=1"),
        ]
    );
}

#[tokio::test]
async fn a_second_import_adds_nothing_twice_and_updates_playlists_in_place() {
    let f = Fixture::new();
    f.me();
    f.likes(&[1, 2], None);
    f.lists(&[9]);
    f.playlist(9, 1, &[5, 6]);
    f.songs(&[6, 5]);
    f.import.run().await;
    assert_eq!(f.entries("soundcloud-9"), ["Song 1", "Song 5", "Song 6"]);

    f.likes(&[4, 1], None);
    f.lists(&[9]);
    // Song 5 is known now, so nothing more is asked.
    f.playlist(9, 5, &[1]);
    f.import.run().await;

    assert_eq!(f.liked(), ["Song 4", "Song 1", "Song 2"]);
    assert_eq!(f.entries("soundcloud-9"), ["Song 5", "Song 1"]);
    assert_eq!(f.library.playlists().unwrap().len(), 1);
    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.transport.sent(), 8);
    assert!(f.transport.urls()[4].contains("/tracks?ids=5%2C6&client_id="));
}

#[tokio::test]
async fn a_429_stops_the_import_and_it_goes_on_from_that_page() {
    let mut f = Fixture::new();
    f.me();
    f.likes(&[1], Some("b"));
    f.answer(status(429));
    f.import.run().await;
    f.stopped("slow down");
    let sent = f.transport.sent();

    // Asked again during the cool-down: nothing is sent.
    f.import.run().await;
    assert_eq!(f.transport.sent(), sent);

    f.restart();
    assert_eq!(f.state(), ImportState::Paused);
    f.clock.advance(std::time::Duration::from_secs(3_600));
    f.likes(&[2], None);
    f.lists(&[]);
    f.import.run().await;

    assert_eq!(f.liked(), ["Song 1", "Song 2"]);
    assert!(f.transport.urls()[sent].contains("offset=b"));
    assert_eq!(f.state(), ImportState::Done);
}

#[tokio::test]
async fn an_expired_session_stops_the_import() {
    let f = Fixture::new();
    f.me();
    f.answer(status(401));
    // The id is looked for again, and the second refusal expires the session.
    f.answer(ok(
        r#"<script src="https://a-v2.sndcdn.com/assets/1.js"></script>"#.to_owned(),
    ));
    f.answer(ok(format!(r#"e={{client_id:"{CLIENT_ID}"}}"#)));
    f.answer(status(401));

    f.import.run().await;

    f.stopped("expired");
    let sent = f.transport.sent();
    f.import.run().await;
    assert_eq!(f.transport.sent(), sent);
}

#[tokio::test]
async fn a_next_page_elsewhere_stops_the_import_and_is_never_asked() {
    let f = Fixture::new();
    f.me();
    f.answer(ok(
        json!({"collection": [], "next_href": "https://evil.test/x"}).to_string(),
    ));

    f.import.run().await;

    f.stopped("did not answer as expected");
    assert_eq!(f.transport.sent(), 2);
}

#[tokio::test]
async fn a_next_page_that_does_not_move_on_stops_the_import() {
    let f = Fixture::new();
    f.me();
    f.likes(&[1], Some("b"));
    f.likes(&[2], Some("b"));

    f.import.run().await;

    f.stopped("did not answer as expected");
    assert_eq!(f.transport.sent(), 3);
}

#[tokio::test]
async fn a_playlist_that_is_gone_is_left_out() {
    let f = Fixture::new();
    f.me();
    f.likes(&[], None);
    f.lists(&[9, 10]);
    f.answer(status(404));
    f.playlist(10, 1, &[]);

    f.import.run().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.entries("soundcloud-10"), ["Song 1"]);
    assert_eq!(f.library.playlists().unwrap().len(), 1);
}

#[tokio::test]
async fn a_cancelled_import_starts_over() {
    let f = Fixture::new();
    f.me();
    f.likes(&[1], Some("b"));
    f.answer(status(500));
    f.import.run().await;

    f.import.cancel();

    assert_eq!(f.state(), ImportState::Idle);
    assert!(f.library.soundcloud_import().unwrap().unwrap().finished);
    assert_eq!(f.liked(), ["Song 1"]);
}

#[tokio::test]
async fn without_a_sign_in_nothing_is_sent() {
    let f = Fixture::new();
    f.account.disconnect().unwrap();

    f.import.run().await;

    f.stopped("not signed in");
    assert_eq!(f.transport.sent(), 0);
}
