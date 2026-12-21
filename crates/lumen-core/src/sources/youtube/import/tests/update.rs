//! The update: only what is new since the last import.

use super::*;
use crate::sources::import::UpdateChanges;

/// One playlist tile with the line under its title.
fn tile(id: &str, name: &str, line: &str) -> Value {
    json!({"musicTwoRowItemRenderer": {
        "title": {"runs": [{
            "text": name,
            "navigationEndpoint": {"browseEndpoint": {"browseId": format!("VL{id}")}}
        }]},
        "subtitle": {"runs": [{"text": "Playlist"}, {"text": " • "}, {"text": line}]}
    }})
}

impl Fixture {
    /// The only page of the library's playlists, as `(id, name, line)`.
    fn marked(&self, owner: &str, playlists: &[(&str, &str, &str)]) {
        let tiles: Vec<Value> = playlists
            .iter()
            .map(|(id, name, line)| tile(id, name, line))
            .collect();
        self.answer(&signed_in_page(
            owner,
            json!({"gridRenderer": {"items": tiles}}),
        ));
    }

    /// The liked songs as `owner` sees them.
    fn liked_by(&self, owner: &str, videos: &[&str], next: Option<&str>) {
        let section = json!({"musicPlaylistShelfRenderer": {"contents": rows(videos, next)}});
        self.answer(&signed_in_page(owner, section));
    }

    /// Imports three liked songs and the playlists `PL1` and `PL2`.
    async fn imported(&self) {
        self.songs(&["likedVideo1", "likedVideo2", "likedVideo3"], None);
        self.marked(
            "datasync",
            &[("PL1", "One", "1 song"), ("PL2", "Two", "1 song")],
        );
        self.songs(&["oneVideo001"], None);
        self.songs(&["twoVideo001"], None);
        self.import.run().await;
        assert_eq!(self.state(), ImportState::Done);
        self.wrote.lock().unwrap().clear();
    }

    /// The `browseId`s and continuations asked for since `from` requests.
    fn asked_since(&self, from: usize) -> Vec<String> {
        self.transport.bodies()[from..]
            .iter()
            .map(|body| {
                let body: Value = serde_json::from_str(body).unwrap();
                body["browseId"]
                    .as_str()
                    .or_else(|| body["continuation"].as_str())
                    .unwrap_or_default()
                    .to_owned()
            })
            .collect()
    }

    /// Playlists still to be read.
    fn queued(&self) -> usize {
        self.library.youtube_queued().unwrap()
    }

    fn changes(&self) -> Option<UpdateChanges> {
        self.import.status().changes
    }
}

#[tokio::test]
async fn one_new_like_reads_one_page_and_goes_on_top() {
    let f = Fixture::new();
    f.imported().await;
    let sent = f.transport.sent();
    f.songs(
        &["newVideo001", "likedVideo1", "likedVideo2", "likedVideo3"],
        Some("more"),
    );
    f.marked(
        "datasync",
        &[("PL1", "One", "1 song"), ("PL2", "Two", "1 song")],
    );

    f.import.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(
        f.liked(),
        ["newVideo001", "likedVideo1", "likedVideo2", "likedVideo3"]
    );
    assert_eq!(f.asked_since(sent), ["VLLM", "FEmusic_liked_playlists"]);
    assert_eq!(
        f.changes(),
        Some(UpdateChanges {
            songs: 1,
            playlists: 0
        })
    );
    let status = f.import.status();
    assert!(status.update && status.updatable);
}

#[tokio::test]
async fn an_update_with_no_changes_sends_two_requests_and_says_so() {
    let f = Fixture::new();
    f.imported().await;
    let sent = f.transport.sent();
    f.songs(&["likedVideo1", "likedVideo2", "likedVideo3"], None);
    f.marked(
        "datasync",
        &[("PL1", "One", "1 song"), ("PL2", "Two", "1 song")],
    );

    f.import.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.transport.sent(), sent + 2);
    assert_eq!(
        f.changes(),
        Some(UpdateChanges {
            songs: 0,
            playlists: 0
        })
    );
    assert!(f.wrote.lock().unwrap().is_empty());
}

#[tokio::test]
async fn likes_are_read_until_the_known_ones_and_keep_the_services_order() {
    let f = Fixture::new();
    f.imported().await;
    f.songs(&["newVideo001", "newVideo002", "newVideo003"], Some("two"));
    // A song liked anew since stands between the new ones.
    f.more(
        &["likedVideo3", "newVideo004", "likedVideo1", "likedVideo2"],
        None,
    );
    f.marked(
        "datasync",
        &[("PL1", "One", "1 song"), ("PL2", "Two", "1 song")],
    );

    f.import.update().await;

    assert_eq!(
        f.liked(),
        [
            "newVideo001",
            "newVideo002",
            "newVideo003",
            "likedVideo3",
            "newVideo004",
            "likedVideo1",
            "likedVideo2"
        ]
    );
    assert_eq!(
        f.changes(),
        Some(UpdateChanges {
            songs: 4,
            playlists: 0
        })
    );
}

#[tokio::test]
async fn only_new_playlists_are_read_and_a_rename_needs_no_read() {
    let f = Fixture::new();
    f.imported().await;
    let sent = f.transport.sent();
    f.songs(&["likedVideo1", "likedVideo2", "likedVideo3"], None);
    // PL2 has a new song at YouTube Music, which only pulling it brings.
    f.marked(
        "datasync",
        &[
            ("PL1", "One renamed", "1 song"),
            ("PL2", "Two", "2 songs"),
            ("PL3", "Three", "1 song"),
        ],
    );
    f.songs(&["threeVideo1"], None);

    f.import.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(
        f.asked_since(sent),
        ["VLLM", "FEmusic_liked_playlists", "VLPL3"]
    );
    assert_eq!(f.entries("youtube-PL2"), ["twoVideo001"]);
    assert_eq!(f.entries("youtube-PL3"), ["threeVideo1"]);
    let names: Vec<String> = f
        .library
        .playlists()
        .unwrap()
        .into_iter()
        .map(|playlist| playlist.name)
        .collect();
    assert_eq!(names, ["One renamed", "Two", "Three"]);
    assert_eq!(
        f.changes(),
        Some(UpdateChanges {
            songs: 0,
            playlists: 2
        })
    );
    assert_eq!(
        f.import.status().playlists,
        Some(PlaylistProgress { done: 1, total: 1 })
    );

    // Nothing of them is read by the next update either.
    let sent = f.transport.sent();
    f.songs(&["likedVideo1", "likedVideo2", "likedVideo3"], None);
    f.marked(
        "datasync",
        &[
            ("PL1", "One renamed", "1 song"),
            ("PL2", "Two", "3 songs"),
            ("PL3", "Three", "1 song"),
        ],
    );
    f.import.update().await;

    assert_eq!(f.transport.sent(), sent + 2);
}

#[tokio::test]
async fn a_playlist_without_a_count_is_not_read_again_and_one_gone_stays() {
    let f = Fixture::new();
    f.imported().await;
    let sent = f.transport.sent();
    f.songs(&["likedVideo1", "likedVideo2", "likedVideo3"], None);
    f.marked("datasync", &[("PL1", "One", "Somebody")]);

    f.import.update().await;

    assert_eq!(f.transport.sent(), sent + 2);
    assert_eq!(f.entries("youtube-PL1"), ["oneVideo001"]);
    assert_eq!(f.entries("youtube-PL2"), ["twoVideo001"]);
    assert_eq!(
        f.changes(),
        Some(UpdateChanges {
            songs: 0,
            playlists: 0
        })
    );
}

#[tokio::test]
async fn another_account_is_not_updated_from() {
    let f = Fixture::new();
    f.imported().await;
    sign_in_again(&f.account);
    let sent = f.transport.sent();
    f.liked_by("someone else", &["otherVideo1"], None);

    f.import.update().await;

    f.stopped("another account");
    assert_eq!(f.transport.sent(), sent + 1);
    assert_eq!(f.liked(), ["likedVideo1", "likedVideo2", "likedVideo3"]);
}

#[tokio::test]
async fn the_same_account_signed_in_again_is_updated_from() {
    let f = Fixture::new();
    f.imported().await;
    sign_in_again(&f.account);
    f.songs(
        &["newVideo001", "likedVideo1", "likedVideo2", "likedVideo3"],
        None,
    );
    f.marked(
        "datasync",
        &[("PL1", "One", "1 song"), ("PL2", "Two", "1 song")],
    );

    f.import.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.liked().len(), 4);
}

#[tokio::test]
async fn without_an_import_there_is_nothing_to_update() {
    let f = Fixture::new();

    f.import.update().await;

    f.stopped("import");
    assert_eq!(f.transport.sent(), 0);
    assert!(!f.import.status().updatable);
}

#[tokio::test]
async fn an_unreadable_reply_to_an_update_writes_nothing() {
    let f = Fixture::new();
    f.imported().await;
    f.answer("{}");

    f.import.update().await;

    assert!(matches!(f.state(), ImportState::Stopped { .. }));
    assert_eq!(f.liked(), ["likedVideo1", "likedVideo2", "likedVideo3"]);
    assert!(f.import.status().updatable);
}

#[tokio::test]
async fn cancelling_an_update_midway_writes_no_part_of_the_likes() {
    let f = Fixture::new();
    f.imported().await;
    let sent = f.transport.sent();
    f.songs(&["newVideo001"], Some("two"));
    let held = f.transport.hold();

    tokio::join!(f.import.update(), async {
        while f.transport.sent() < sent + 2 {
            tokio::task::yield_now().await;
        }
        f.import.cancel();
        held.send(Ok(ok("{}"))).unwrap();
    });

    assert_eq!(f.state(), ImportState::Idle);
    assert_eq!(f.liked(), ["likedVideo1", "likedVideo2", "likedVideo3"]);
    assert!(f.import.status().updatable);
}

#[tokio::test]
async fn an_update_stopped_in_a_playlist_goes_on_with_the_playlists() {
    let f = Fixture::new();
    f.imported().await;
    f.songs(&["likedVideo1", "likedVideo2", "likedVideo3"], None);
    f.marked(
        "datasync",
        &[
            ("PL1", "One", "1 song"),
            ("PL2", "Two", "1 song"),
            ("PL3", "Three", "2 songs"),
            ("PL4", "Four", "1 song"),
        ],
    );
    f.songs(&["threeVideo1", "threeVideo2"], None);
    f.status(500);
    f.import.update().await;
    assert!(matches!(f.state(), ImportState::Stopped { .. }));
    assert_eq!(f.entries("youtube-PL3"), ["threeVideo1", "threeVideo2"]);
    assert!(!f.library.has_playlist("youtube-PL4").unwrap());
    assert!(!f.import.status().updatable);

    let sent = f.transport.sent();
    f.clock.advance(Duration::from_secs(3600));
    f.songs(&["fourVideo01"], None);
    f.import.run().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.transport.sent(), sent + 1);
    assert_eq!(f.entries("youtube-PL4"), ["fourVideo01"]);
    assert_eq!(
        f.changes(),
        Some(UpdateChanges {
            songs: 0,
            playlists: 2
        })
    );
}

#[tokio::test]
async fn a_playlist_that_stays_unreadable_stops_no_later_update() {
    let f = Fixture::new();
    f.songs(&["likedVideo1", "likedVideo2", "likedVideo3"], None);
    // Two that cannot be read, the second with a line that says nothing which
    // changes with its songs, and one between them that can.
    let playlists = [
        ("PL1", "One", "1 song"),
        ("PL2", "Two", "1 song"),
        ("PL3", "Three", "YouTube Music"),
    ];
    f.marked("datasync", &playlists);
    let third_try = || async {
        for _ in 0..3 {
            f.answer("{}");
            f.import.run().await;
            assert!(f.queued() == 0 || matches!(f.state(), ImportState::Stopped { .. }));
            f.clock.advance(Duration::from_secs(3600));
        }
        // Three failures in a row also pause the gate, as everywhere.
        f.account.resume();
    };
    third_try().await;
    f.songs(&["twoVideo001"], None);
    third_try().await;
    assert_eq!(f.state(), ImportState::Done);

    let sent = f.transport.sent();
    f.clock.advance(Duration::from_secs(3600));
    f.songs(&["likedVideo1", "likedVideo2", "likedVideo3"], None);
    f.marked("datasync", &playlists);
    f.import.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.asked_since(sent), ["VLLM", "FEmusic_liked_playlists"]);
}

/// An import made again and given up before it read anything.
fn cancel_a_re_import(f: &Fixture) {
    let login = f.library.youtube_import().unwrap().unwrap().login;
    f.library.begin_youtube_import(&login).unwrap();
    f.import.cancel();
}

#[tokio::test]
async fn a_re_import_cancelled_before_the_likes_is_still_updated() {
    let f = Fixture::new();
    f.imported().await;
    cancel_a_re_import(&f);
    assert!(f.import.status().updatable);
    let sent = f.transport.sent();
    f.songs(
        &["newVideo001", "likedVideo1", "likedVideo2", "likedVideo3"],
        Some("more"),
    );
    f.marked(
        "datasync",
        &[("PL1", "One", "1 song"), ("PL2", "Two", "1 song")],
    );

    f.import.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(
        f.liked(),
        ["newVideo001", "likedVideo1", "likedVideo2", "likedVideo3"]
    );
    assert_eq!(f.asked_since(sent), ["VLLM", "FEmusic_liked_playlists"]);
    let import = f.library.youtube_import().unwrap().unwrap();
    assert!(import.finished && import.liked_done && import.list_done);
    assert!(f.import.status().updatable);
}

#[tokio::test]
async fn a_re_import_cancelled_before_the_likes_still_knows_its_account() {
    let f = Fixture::new();
    f.imported().await;
    let owner = f.library.youtube_import().unwrap().unwrap().owner;
    assert!(owner.is_some());
    cancel_a_re_import(&f);
    assert_eq!(f.library.youtube_import().unwrap().unwrap().owner, owner);
    f.liked_by(
        "someone else",
        &["likedVideo1", "likedVideo2", "likedVideo3"],
        None,
    );

    f.import.update().await;

    f.stopped("another account");
}

#[tokio::test]
async fn partial_likes_of_a_cancelled_first_import_are_updated() {
    let f = Fixture::new();
    f.songs(&["likedVideo1", "likedVideo2", "likedVideo3"], Some("two"));
    f.status(500);
    f.import.run().await;
    assert!(matches!(f.state(), ImportState::Stopped { .. }));
    assert!(!f.import.status().updatable);
    f.import.cancel();
    assert!(f.import.status().updatable);

    f.clock.advance(Duration::from_secs(3600));
    f.songs(
        &["newVideo001", "likedVideo1", "likedVideo2", "likedVideo3"],
        Some("more"),
    );
    f.marked("datasync", &[]);
    f.import.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(
        f.liked(),
        ["newVideo001", "likedVideo1", "likedVideo2", "likedVideo3"]
    );
}

#[tokio::test]
async fn imported_playlists_alone_are_updatable() {
    let f = Fixture::new();
    f.imported().await;
    cancel_a_re_import(&f);
    f.library.execute_for_test("DELETE FROM youtube_likes");
    assert!(f.import.status().updatable);
    f.songs(&["likedVideo1", "likedVideo2", "likedVideo3"], None);
    f.marked(
        "datasync",
        &[("PL1", "One", "1 song"), ("PL2", "Two", "1 song")],
    );

    f.import.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.liked(), ["likedVideo1", "likedVideo2", "likedVideo3"]);
}

#[tokio::test]
async fn songs_without_an_import_row_are_updated() {
    let f = Fixture::new();
    f.imported().await;
    f.library.execute_for_test("DELETE FROM youtube_import");
    assert!(f.import.status().updatable);
    f.songs(
        &["newVideo001", "likedVideo1", "likedVideo2", "likedVideo3"],
        Some("more"),
    );
    f.marked(
        "datasync",
        &[("PL1", "One", "1 song"), ("PL2", "Two", "1 song")],
    );

    f.import.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(
        f.liked(),
        ["newVideo001", "likedVideo1", "likedVideo2", "likedVideo3"]
    );
    let import = f.library.youtube_import().unwrap().unwrap();
    assert!(import.finished && import.liked_done);
    assert_eq!(import.run, 1);
}

#[tokio::test]
async fn songs_without_an_import_row_are_not_updated_from_another_account() {
    let f = Fixture::new();
    f.imported().await;
    f.library.execute_for_test("DELETE FROM youtube_import");
    f.liked_by("someone else", &["otherVideo1"], None);

    f.import.update().await;

    f.stopped("another account");
    assert_eq!(f.liked(), ["likedVideo1", "likedVideo2", "likedVideo3"]);
}

#[tokio::test]
async fn a_first_import_cancelled_with_nothing_read_is_not_updatable() {
    let f = Fixture::new();
    f.library.begin_youtube_import("login").unwrap();
    f.import.cancel();
    assert!(!f.import.status().updatable);

    f.import.update().await;

    f.stopped("import first");
    assert_eq!(f.transport.sent(), 0);
}

/// More pages of liked songs than an unverified update may read, none of them
/// known, and the playlists a full read would go on to.
fn foreign_likes(f: &Fixture, owner: &str) {
    f.liked_by(owner, &["otherVid000"], Some("page0"));
    for page in 1..7 {
        let next = format!("page{page}");
        let video = format!("otherVid{page:03}");
        f.more(&[video.as_str()], (page < 6).then_some(next.as_str()));
    }
    f.marked(owner, &[("PL9", "Theirs", "1 song")]);
    f.songs(&["theirVideo1"], None);
}

fn refused_within_the_budget(f: &Fixture, sent: usize, playlists: usize) {
    f.stopped("another account");
    assert_eq!(f.transport.sent(), sent + 5);
    assert_eq!(f.liked(), ["likedVideo1", "likedVideo2", "likedVideo3"]);
    assert_eq!(f.library.playlists().unwrap().len(), playlists);
}

#[tokio::test]
async fn another_accounts_cancelled_re_import_does_not_vouch_for_it() {
    let f = Fixture::new();
    f.imported().await;
    let playlists = f.library.playlists().unwrap().len();
    sign_in_again(&f.account);
    let (_, login) = f.account.ready_login().unwrap();
    f.library.begin_youtube_import(&login).unwrap();
    f.import.cancel();
    assert_eq!(f.library.youtube_import().unwrap().unwrap().owner, None);
    let sent = f.transport.sent();
    foreign_likes(&f, "someone else");

    f.import.update().await;

    refused_within_the_budget(&f, sent, playlists);
}

#[tokio::test]
async fn songs_without_an_import_row_tell_another_account_within_a_few_pages() {
    let f = Fixture::new();
    f.imported().await;
    let playlists = f.library.playlists().unwrap().len();
    f.library.execute_for_test("DELETE FROM youtube_import");
    let sent = f.transport.sent();
    foreign_likes(&f, "someone else");

    f.import.update().await;

    refused_within_the_budget(&f, sent, playlists);
}
