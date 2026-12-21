use serde_json::{Value, json};

use super::*;
use crate::catalog::{TrackSlice, Unplayable};
use crate::secrets::fake::MemoryStore;
use crate::sources::soundcloud::search::{self, fake::track};
use crate::sources::soundcloud::testing::{CLIENT_ID, Service, connected, ok, status};
use crate::sources::youtube::testing::{FakeClock, FakeTransport, TempDir};
use crate::sources::youtube::{GateView, PauseReason, Response};

mod pull;
mod update;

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

    /// Likes nothing and lists playlist 9, which only names its songs.
    fn named_playlist(&self, ids: &[u64]) {
        self.me();
        self.likes(&[], None);
        self.lists(&[9]);
        let tracks: Vec<Value> = ids.iter().map(|id| json!({"id": id})).collect();
        self.answer(ok(
            json!({"kind": "playlist", "id": 9, "tracks": tracks}).to_string()
        ));
    }

    /// The ids of each request for songs, as its address names them.
    fn asked(&self) -> Vec<String> {
        let urls = self.transport.urls().into_iter();
        urls.filter_map(|url| {
            let (_, query) = url.split_once("/tracks?ids=")?;
            Some(query.split('&').next()?.replace("%2C", ","))
        })
        .collect()
    }

    /// Puts song `id` in the library, with nothing said about playing it.
    fn known(&self, id: u64) -> crate::catalog::Track {
        let song = search::imported(track(id, &format!("Song {id}"))).expect("a song");
        self.library.like(&song.track).unwrap();
        song.track
    }

    /// Each title with why it cannot be played, as the rows show it.
    fn marks(&self, slice: TrackSlice) -> Vec<(String, Option<Unplayable>)> {
        let rows = slice.tracks.into_iter();
        rows.map(|row| (row.title, row.unplayable)).collect()
    }

    fn liked_marks(&self) -> Vec<(String, Option<Unplayable>)> {
        self.marks(self.library.soundcloud_slice(0, 100).unwrap())
    }

    fn entry_marks(&self, id: &str) -> Vec<(String, Option<Unplayable>)> {
        self.marks(self.library.playlist_slice(id, 0, 100).unwrap())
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
    // An update only adds: the songs it holds stay, and Song 1 is not added twice.
    assert_eq!(f.entries("soundcloud-9"), ["Song 1", "Song 5", "Song 6"]);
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

/// Song `id` as a reply describes one that SoundCloud will not stream.
fn barred(id: u64, why: &str) -> Value {
    let mut song = track(id, &format!("Song {id}"));
    match why {
        "block" => song["policy"] = json!("BLOCK"),
        "snip" => song["policy"] = json!("SNIP"),
        "closed" => song["streamable"] = json!(false),
        "drm" => {
            song["media"] = json!({"transcodings": [
                {"snipped": false, "format": {"protocol": "ctr-encrypted-hls"}}
            ]});
        }
        _ => unreachable!("{why}"),
    }
    song
}

fn mark(id: u64, why: Option<Unplayable>) -> (String, Option<Unplayable>) {
    (format!("Song {id}"), why)
}

#[tokio::test]
async fn songs_soundcloud_will_not_stream_are_marked_at_import() {
    use Unplayable::{Blocked, Preview, Refused};
    let f = Fixture::new();
    let songs = || {
        vec![
            track(1, "Song 1"),
            barred(2, "block"),
            barred(3, "snip"),
            barred(4, "closed"),
            barred(5, "drm"),
        ]
    };
    let items: Vec<Value> = songs().into_iter().map(|t| json!({"track": t})).collect();
    f.me();
    f.answer(ok(
        json!({"collection": items, "next_href": null}).to_string()
    ));
    f.lists(&[9]);
    // One playlist song is described in the playlist, the rest when asked.
    f.answer(ok(json!({"kind": "playlist", "id": 9, "tracks": [
        barred(6, "snip"), {"id": 7, "kind": "track"}, {"id": 2, "kind": "track"}
    ]})
    .to_string()));
    f.answer(ok(
        json!([barred(7, "block"), barred(2, "block")]).to_string()
    ));

    f.import.run().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(
        f.liked_marks(),
        [
            mark(1, None),
            mark(2, Some(Blocked)),
            mark(3, Some(Preview)),
            mark(4, Some(Refused)),
            mark(5, Some(Refused)),
        ]
    );
    assert_eq!(
        f.entry_marks("soundcloud-9"),
        [
            mark(6, Some(Preview)),
            mark(7, Some(Blocked)),
            mark(2, Some(Blocked)),
        ]
    );
}

#[tokio::test]
async fn a_later_import_updates_what_can_be_played() {
    let f = Fixture::new();
    f.me();
    f.answer(ok(json!({"collection": [
        {"track": barred(1, "block")}, {"track": track(2, "Song 2")}, {"track": track(3, "Song 3")}
    ], "next_href": null})
    .to_string()));
    f.lists(&[]);
    f.import.run().await;

    f.answer(ok(json!({"collection": [
        {"track": track(1, "Song 1")}, {"track": barred(2, "snip")}
    ], "next_href": null})
    .to_string()));
    f.lists(&[]);
    f.import.run().await;

    assert_eq!(
        f.liked_marks(),
        [
            mark(1, None),
            mark(2, Some(Unplayable::Preview)),
            mark(3, None),
        ]
    );
}

#[tokio::test]
async fn one_empty_reply_marks_nothing_and_the_songs_are_still_read() {
    let f = Fixture::new();
    let old = f.known(6);
    f.named_playlist(&[6, 7, 8]);
    f.songs(&[]);
    // Asked alone, song 6 is there, so the others are asked for together again.
    f.songs(&[6]);
    f.songs(&[7, 8]);

    f.import.run().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.asked(), ["6,7,8", "6", "7,8"]);
    assert_eq!(f.library.unplayable(&old).unwrap(), None);
    assert_eq!(f.entries("soundcloud-9"), ["Song 6", "Song 7", "Song 8"]);
}

#[tokio::test]
async fn a_playlist_whose_remaining_songs_are_all_removed_is_imported() {
    use Unplayable::Gone;
    let f = Fixture::new();
    f.known(7);
    f.known(8);
    f.me();
    f.likes(&[], None);
    f.lists(&[9]);
    f.playlist(9, 1, &[7, 8, 9]);
    // Neither together nor alone is any of them given.
    for _ in 0..4 {
        f.songs(&[]);
    }

    f.import.run().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.asked(), ["7,8,9", "7", "8", "9"]);
    // Song 9, which Lumen never had, is left out.
    assert_eq!(
        f.entry_marks("soundcloud-9"),
        [mark(1, None), mark(7, Some(Gone)), mark(8, Some(Gone))]
    );
}

#[tokio::test]
async fn a_failure_after_an_empty_reply_marks_nothing_and_still_counts() {
    let f = Fixture::new();
    let old = f.known(7);
    f.named_playlist(&[7, 8]);
    for _ in 0..3 {
        f.songs(&[]);
        f.answer(status(500));
        f.import.run().await;
    }

    // The empty replies are no progress, so the third failure in a row pauses.
    assert_eq!(
        f.account.status().gate,
        GateView::Paused {
            reason: PauseReason::RepeatedFailures
        }
    );
    assert_eq!(f.asked(), ["7,8", "7", "7,8", "7", "7,8", "7"]);
    assert_eq!(f.library.unplayable(&old).unwrap(), None);
}

#[tokio::test]
async fn empty_replies_that_keep_proving_wrong_stop_the_import() {
    let f = Fixture::new();
    f.named_playlist(&[1, 2, 3, 4, 5]);
    for id in 1..=3 {
        f.songs(&[]);
        f.songs(&[id]);
    }

    f.import.run().await;

    f.stopped("did not answer as expected");
    assert_eq!(f.asked().len(), 6);

    f.songs(&[4, 5]);
    f.import.run().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(
        f.entries("soundcloud-9"),
        ["Song 1", "Song 2", "Song 3", "Song 4", "Song 5"]
    );
}

#[tokio::test]
async fn a_known_song_soundcloud_no_longer_gives_is_marked_as_removed() {
    use Unplayable::{Gone, Refused};
    let f = Fixture::new();
    // Song 7 is known from before Lumen noted what can be played.
    let old = search::imported(track(7, "Song 7")).expect("a song");
    f.library.like(&old.track).unwrap();
    f.me();
    f.answer(ok(json!({"collection": [
        {"track": track(5, "Song 5")}, {"track": barred(6, "closed")}
    ], "next_href": null})
    .to_string()));
    f.lists(&[9]);
    f.answer(ok(json!({"kind": "playlist", "id": 9, "tracks": [
        track(1, "Song 1"), {"id": 5}, {"id": 6}, {"id": 7}, {"id": 8}
    ]})
    .to_string()));
    // SoundCloud only names song 6, and gives none of those asked for.
    f.answer(ok(json!([{"id": 6, "kind": "track"}]).to_string()));

    f.import.run().await;

    assert_eq!(f.state(), ImportState::Done);
    // Song 5 was just seen to be playable, so it is not asked for.
    assert!(f.transport.urls()[4].contains("/tracks?ids=6%2C7%2C8&client_id="));
    // Song 8, which Lumen never had, is left out.
    assert_eq!(
        f.entry_marks("soundcloud-9"),
        [
            mark(1, None),
            mark(5, None),
            mark(6, Some(Refused)),
            mark(7, Some(Gone)),
        ]
    );
}

#[tokio::test]
async fn many_removed_songs_in_a_row_stop_the_run_until_the_next_one() {
    let f = Fixture::new();
    let ids: Vec<u64> = (1..=25).collect();
    for &id in &ids {
        f.known(id);
    }
    f.me();
    f.likes(&[], None);
    f.lists(&[9]);
    f.playlist(9, 1, &ids);
    for _ in 0..=MAX_GONE_IN_A_ROW {
        f.songs(&[]);
    }

    f.import.run().await;

    // One request for them together, then at most MAX_GONE_IN_A_ROW alone.
    f.stopped("did not answer as expected");
    assert_eq!(f.asked().len(), 1 + MAX_GONE_IN_A_ROW);
}

#[tokio::test]
async fn a_queued_playlist_whose_id_is_no_number_is_an_error_and_is_never_asked_for() {
    let f = Fixture::new();
    f.me();
    let import = f.library.begin_soundcloud_import(42).unwrap();
    let listed = SoundcloudImport {
        liked_done: true,
        list_done: true,
        ..import
    };
    let broken = crate::library::SoundcloudPlaylist {
        soundcloud_id: "not-a-number".to_owned(),
        name: "Broken".to_owned(),
        cover_url: None,
        marker: None,
    };
    f.library
        .store_soundcloud_list(&[(0, broken)], &listed)
        .unwrap();

    f.import.run().await;

    f.stopped("Lumen could not read the id of a SoundCloud playlist, so it was left out");
    let urls = f.transport.urls();
    assert!(
        !urls.iter().any(|url| url.contains("/playlists/")),
        "{urls:?}"
    );
    // It does not hold up the next run.
    assert_eq!(f.library.next_soundcloud_playlist().unwrap(), None);
}
