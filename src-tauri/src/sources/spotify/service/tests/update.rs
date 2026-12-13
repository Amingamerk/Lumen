//! The update: only what is new since the last import.

use serde_json::{Value, json};

use super::*;
use crate::sources::import::UpdateChanges;
use crate::sources::spotify::page::fake::id;

fn entry(n: u32) -> Value {
    json!({"uid": format!("uid{n}"), "itemV2": {"data": {
        "__typename": "Track",
        "uri": format!("spotify:track:{}", id(n)),
        "name": format!("Song {n}"),
        "artists": {"items": [{"profile": {"name": "Mira Sol"}}]},
        "trackDuration": {"totalMilliseconds": 200_000},
        "albumOfTrack": {"name": "Low Tide", "coverArt": {"sources": []}}
    }}})
}

fn contents(songs: &[u32]) -> String {
    let items: Vec<Value> = songs.iter().map(|&n| entry(n)).collect();
    json!({"data": {"playlistV2": {"__typename": "Playlist",
        "content": {"totalCount": songs.len(), "items": items}}}})
    .to_string()
}

fn listed(n: u32, name: &str, revision: &str) -> Value {
    json!({"item": {"data": {
        "__typename": "Playlist",
        "uri": format!("spotify:playlist:{}", id(n)),
        "name": name,
        "revisionId": revision,
        "images": {"items": []}
    }}})
}

fn list(items: Vec<Value>) -> String {
    json!({"data": {"me": {"libraryV3": {"totalCount": items.len(), "items": items}}}}).to_string()
}

impl Fixture {
    /// Imports three liked songs and the playlists 1 and 2.
    async fn imported(&self) {
        self.log_in();
        self.token_flow();
        self.page(3, &[1, 2, 3]);
        self.ok(list(vec![listed(1, "One", "a"), listed(2, "Two", "a")]));
        self.ok(contents(&[4]));
        self.ok(contents(&[5]));
        self.spotify.run().await;
        assert_eq!(self.state(), ImportState::Done);
    }

    fn entries_of(&self, n: u32) -> Vec<String> {
        let playlist = format!("spotify-{}", id(n));
        let slice = self.library.playlist_slice(&playlist, 0, 200).unwrap();
        slice.tracks.into_iter().map(|row| row.title).collect()
    }

    /// The query names asked since `from` requests.
    fn asked_since(&self, from: usize) -> Vec<String> {
        self.http.bodies()[from..]
            .iter()
            .filter_map(|body| serde_json::from_str::<Value>(body).ok())
            .filter_map(|body| body["operationName"].as_str().map(str::to_owned))
            .collect()
    }

    fn changes(&self) -> Option<UpdateChanges> {
        self.spotify.status().changes
    }

    /// A sign-in for an update, which starts no import.
    fn log_in_to_update(&self) {
        let attempt = self.spotify.begin_update_login();
        let stored = self.spotify.complete_login(attempt, &session(COOKIE));
        assert!(stored.unwrap());
    }
}

#[tokio::test]
async fn one_new_like_reads_one_page_and_goes_on_top() {
    let f = fixture();
    f.imported().await;
    let sent = f.http.sent();
    f.page(100, &[9, 1, 2, 3]);
    f.ok(list(vec![listed(1, "One", "a"), listed(2, "Two", "a")]));

    f.spotify.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.titles(), ["Song 9", "Song 1", "Song 2", "Song 3"]);
    assert_eq!(f.asked_since(sent), ["fetchLibraryTracks", "libraryV3"]);
    assert_eq!(f.http.sent(), sent + 2);
    assert_eq!(
        f.changes(),
        Some(UpdateChanges {
            songs: 1,
            playlists: 0
        })
    );
    let status = f.spotify.status();
    assert!(status.update && status.updatable);
}

#[tokio::test]
async fn only_new_and_changed_playlists_are_read() {
    let f = fixture();
    f.imported().await;
    let sent = f.http.sent();
    f.page(3, &[1, 2, 3]);
    f.ok(list(vec![
        listed(1, "One renamed", "a"),
        listed(2, "Two", "b"),
        listed(3, "Three", "a"),
    ]));
    f.ok(contents(&[5, 6]));
    f.ok(contents(&[7]));

    f.spotify.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(
        f.asked_since(sent),
        [
            "fetchLibraryTracks",
            "libraryV3",
            "fetchPlaylistContents",
            "fetchPlaylistContents"
        ]
    );
    assert_eq!(f.entries_of(2), ["Song 5", "Song 6"]);
    assert_eq!(f.entries_of(3), ["Song 7"]);
    assert_eq!(f.library.playlists().unwrap()[0].name, "One renamed");
    assert_eq!(
        f.changes(),
        Some(UpdateChanges {
            songs: 0,
            playlists: 3
        })
    );
}

#[tokio::test]
async fn an_update_signs_in_without_starting_an_import() {
    let f = fixture();
    f.imported().await;
    let run = f.library.spotify_import().unwrap().unwrap().run;
    f.spotify.cancel().unwrap();
    f.log_in_to_update();
    f.token_flow();
    f.page(3, &[1, 2, 3]);
    f.ok(list(vec![listed(1, "One", "a"), listed(2, "Two", "a")]));
    let sent = f.http.sent();

    f.spotify.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.http.sent(), sent + 6);
    assert_eq!(f.library.spotify_import().unwrap().unwrap().run, run);
}

#[tokio::test]
async fn another_account_is_not_updated_from() {
    let f = fixture();
    f.imported().await;
    f.page(2, &[70, 71]);
    f.ok(list(vec![listed(8, "Theirs", "a")]));

    f.spotify.update().await;

    let ImportState::Stopped { message } = f.state() else {
        panic!("not stopped: {:?}", f.state());
    };
    assert!(message.contains("another account"), "{message}");
    assert_eq!(f.titles(), ["Song 1", "Song 2", "Song 3"]);
    assert_eq!(f.library.playlists().unwrap().len(), 2);
}

#[tokio::test]
async fn without_an_import_there_is_nothing_to_update() {
    let f = fixture();
    f.log_in_to_update();

    f.spotify.update().await;

    assert!(matches!(f.state(), ImportState::Stopped { .. }));
    assert_eq!(f.http.sent(), 0);
    assert!(!f.spotify.status().updatable);
}

#[tokio::test]
async fn an_unreadable_reply_to_an_update_writes_nothing() {
    let f = fixture();
    f.imported().await;
    f.ok("{}");

    f.spotify.update().await;

    assert!(matches!(f.state(), ImportState::Stopped { .. }));
    assert_eq!(f.titles(), ["Song 1", "Song 2", "Song 3"]);
    assert!(f.spotify.status().updatable);
}

#[tokio::test]
async fn cancelling_an_update_midway_writes_no_part_of_the_likes() {
    let f = fixture();
    f.imported().await;
    let sent = f.http.sent();
    f.page(100, &[8, 9, 10, 11]);
    let held = f.http.hold();

    tokio::join!(f.spotify.update(), async {
        while f.http.sent() < sent + 2 {
            tokio::task::yield_now().await;
        }
        f.spotify.cancel().unwrap();
        held.send(Ok(Response::default())).unwrap();
    });

    assert_eq!(f.state(), ImportState::Idle);
    assert_eq!(f.titles(), ["Song 1", "Song 2", "Song 3"]);
    assert!(f.spotify.status().updatable);
}

#[tokio::test]
async fn a_failed_update_leaves_no_sign_in_behind_with_no_work_for_it() {
    let f = fixture();
    f.log_in();
    f.token_flow();
    f.page(0, &[]);
    f.no_playlists();
    f.spotify.run().await;
    assert!(!f.spotify.signed_in());
    f.log_in_to_update();
    f.token_flow();
    f.ok("{}");

    f.spotify.update().await;

    assert!(matches!(f.state(), ImportState::Stopped { .. }));
    assert!(!f.spotify.signed_in());
    assert!(f.spotify.needs_login_to_update());
}
