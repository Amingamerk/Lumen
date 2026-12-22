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

pub(super) fn contents(songs: &[u32]) -> String {
    let items: Vec<Value> = songs.iter().map(|&n| entry(n)).collect();
    json!({"data": {"playlistV2": {"__typename": "Playlist",
        "content": {"totalCount": songs.len(), "items": items}}}})
    .to_string()
}

pub(super) fn listed(n: u32, name: &str, revision: &str) -> Value {
    json!({"item": {"data": {
        "__typename": "Playlist",
        "uri": format!("spotify:playlist:{}", id(n)),
        "name": name,
        "revisionId": revision,
        "images": {"items": []}
    }}})
}

/// A list entry with no revision id, only the count of its songs.
fn counted(n: u32, songs: usize) -> Value {
    json!({"item": {"data": {
        "__typename": "Playlist",
        "uri": format!("spotify:playlist:{}", id(n)),
        "name": "Counted",
        "content": {"totalCount": songs},
        "images": {"items": []}
    }}})
}

pub(super) fn list(items: Vec<Value>) -> String {
    json!({"data": {"me": {"libraryV3": {"totalCount": items.len(), "items": items}}}}).to_string()
}

impl Fixture {
    /// Imports three liked songs and the playlists 1 and 2.
    pub(super) async fn imported(&self) {
        self.log_in();
        self.token_flow();
        self.page(3, &[1, 2, 3]);
        self.ok(list(vec![listed(1, "One", "a"), listed(2, "Two", "a")]));
        self.ok(contents(&[4]));
        self.ok(contents(&[5]));
        self.spotify.run().await;
        assert_eq!(self.state(), ImportState::Done);
    }

    pub(super) fn entries_of(&self, n: u32) -> Vec<String> {
        let playlist = format!("spotify-{}", id(n));
        let slice = self.library.playlist_slice(&playlist, 0, 200).unwrap();
        slice.tracks.into_iter().map(|row| row.title).collect()
    }

    /// The query names asked since `from` requests.
    pub(super) fn asked_since(&self, from: usize) -> Vec<String> {
        self.http.bodies()[from..]
            .iter()
            .filter_map(|body| serde_json::from_str::<Value>(body).ok())
            .filter_map(|body| body["operationName"].as_str().map(str::to_owned))
            .collect()
    }

    pub(super) fn changes(&self) -> Option<UpdateChanges> {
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
async fn only_new_playlists_are_read() {
    let f = fixture();
    f.imported().await;
    let before = f.entries_of(2);
    let sent = f.http.sent();
    f.page(3, &[1, 2, 3]);
    // Two has another revision, which only pulling it reads.
    f.ok(list(vec![
        listed(1, "One renamed", "a"),
        listed(2, "Two", "b"),
        listed(3, "Three", "a"),
    ]));
    f.ok(contents(&[7]));

    f.spotify.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(
        f.asked_since(sent),
        ["fetchLibraryTracks", "libraryV3", "fetchPlaylistContents"]
    );
    assert_eq!(f.entries_of(2), before);
    assert_eq!(f.entries_of(3), ["Song 7"]);
    assert_eq!(f.library.playlists().unwrap()[0].name, "One renamed");
    assert_eq!(
        f.changes(),
        Some(UpdateChanges {
            songs: 0,
            playlists: 2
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

impl Fixture {
    /// An import that found nothing, so it left no sign-in behind.
    async fn imported_nothing(&self) {
        self.log_in();
        self.token_flow();
        self.page(0, &[]);
        self.no_playlists();
        self.spotify.run().await;
        assert!(!self.spotify.signed_in());
    }

    /// Imports these liked songs and these empty-handed playlists.
    async fn imported_as(&self, liked: &[u32], playlists: &[u32]) {
        self.log_in();
        self.token_flow();
        self.page(liked.len(), liked);
        let items = playlists.iter().map(|&n| listed(n, "Kept", "a")).collect();
        self.ok(list(items));
        for &n in playlists {
            self.ok(contents(&[100 + n]));
        }
        self.spotify.run().await;
        assert_eq!(self.state(), ImportState::Done);
    }

    fn refused_as_another_account(&self) {
        let ImportState::Stopped { message } = self.state() else {
            panic!("not stopped: {:?}", self.state());
        };
        assert!(message.contains("another account"), "{message}");
    }
}

#[tokio::test]
async fn matching_cannot_forget_the_sign_in_an_update_was_just_given() {
    let f = fixture();
    f.imported_nothing().await;
    f.log_in_to_update();

    // Matching goes on as soon as a sign-in arrives, and has nothing to do.
    f.spotify.release_unused();

    assert!(f.spotify.signed_in());
}

#[tokio::test]
async fn matching_cannot_forget_the_sign_in_in_the_middle_of_an_update() {
    let f = fixture();
    f.imported_nothing().await;
    f.log_in_to_update();
    let sent = f.http.sent();
    // The player page, the update's first request, waits for the test.
    let held = f.http.hold();
    f.ok(SERVER_TIME);
    f.ok(token(false));
    f.ok(CLIENT_TOKEN);
    f.page(0, &[]);
    f.ok(list(vec![listed(1, "One", "a")]));
    f.ok(contents(&[4]));

    tokio::join!(f.spotify.update(), async {
        while f.http.sent() < sent + 1 {
            tokio::task::yield_now().await;
        }
        f.spotify.release_unused();
        assert!(f.spotify.signed_in());
        held.send(Ok(Response {
            status: 200,
            body: web_page(),
            ..Response::default()
        }))
        .unwrap();
    });

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.entries_of(1), ["Song 4"]);
    // Once it is over, the new song is still to be looked up.
    assert!(f.spotify.signed_in());
}

#[tokio::test]
async fn one_shared_liked_song_does_not_make_it_the_same_account() {
    let f = fixture();
    f.imported().await;
    f.page(3, &[70, 2, 71]);
    f.ok(list(vec![listed(1, "One", "a"), listed(2, "Two", "a")]));

    f.spotify.update().await;

    f.refused_as_another_account();
    assert_eq!(f.titles(), ["Song 1", "Song 2", "Song 3"]);
}

#[tokio::test]
async fn a_short_list_of_one_known_song_does_not_outweigh_the_playlists() {
    let f = fixture();
    f.imported().await;
    f.page(1, &[1]);
    f.ok(list(vec![listed(1, "One", "a"), listed(8, "Theirs", "a")]));

    f.spotify.update().await;

    f.refused_as_another_account();
}

#[tokio::test]
async fn one_shared_playlist_does_not_make_it_the_same_account() {
    let f = fixture();
    f.imported().await;
    f.page(2, &[70, 71]);
    f.ok(list(vec![listed(1, "One", "a"), listed(8, "Theirs", "a")]));
    f.ok(contents(&[72]));

    f.spotify.update().await;

    f.refused_as_another_account();
    assert_eq!(f.titles(), ["Song 1", "Song 2", "Song 3"]);
    assert_eq!(f.library.playlists().unwrap().len(), 2);
}

#[tokio::test]
async fn the_known_songs_have_to_turn_up_within_five_pages() {
    let f = fixture();
    f.imported().await;
    let sent = f.http.sent();
    for n in 0..5 {
        f.page(1000, &[70 + n, 1]);
    }

    f.spotify.update().await;

    f.refused_as_another_account();
    assert_eq!(f.asked_since(sent), ["fetchLibraryTracks"; 5]);
}

#[tokio::test]
async fn three_known_songs_in_a_row_may_cross_a_page() {
    let f = fixture();
    f.imported().await;
    f.page(5, &[9, 8, 1]);
    f.page(5, &[2, 3]);
    f.ok(list(vec![listed(1, "One", "a"), listed(2, "Two", "a")]));

    f.spotify.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(
        f.titles(),
        ["Song 9", "Song 8", "Song 1", "Song 2", "Song 3"]
    );
}

#[tokio::test]
async fn with_too_few_likes_to_tell_two_imported_playlists_have_to_be_listed() {
    let f = fixture();
    f.imported_as(&[1], &[1, 2]).await;
    f.page(1, &[1]);
    f.ok(list(vec![listed(1, "Kept", "a"), listed(2, "Kept", "a")]));

    f.spotify.update().await;

    assert_eq!(f.state(), ImportState::Done);

    f.page(1, &[1]);
    f.ok(list(vec![listed(1, "Kept", "a"), listed(8, "Theirs", "a")]));
    f.spotify.update().await;

    f.refused_as_another_account();
}

#[tokio::test]
async fn a_playlist_spotify_will_not_show_is_not_asked_for_again() {
    let f = fixture();
    f.log_in();
    f.token_flow();
    f.page(3, &[1, 2, 3]);
    f.ok(list(vec![listed(1, "One", "a"), listed(2, "Two", "a")]));
    f.ok(contents(&[4]));
    f.reply(403, "");
    f.spotify.run().await;
    assert_eq!(f.state(), ImportState::Done);

    let sent = f.http.sent();
    f.page(3, &[1, 2, 3]);
    f.ok(list(vec![listed(1, "One", "a"), listed(2, "Two", "a")]));
    f.spotify.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.asked_since(sent), ["fetchLibraryTracks", "libraryV3"]);

    // Changed since: it gets another try, and shows this time.
    let sent = f.http.sent();
    f.page(3, &[1, 2, 3]);
    f.ok(list(vec![listed(1, "One", "a"), listed(2, "Two", "b")]));
    f.ok(contents(&[5]));
    f.spotify.update().await;

    assert_eq!(
        f.asked_since(sent),
        ["fetchLibraryTracks", "libraryV3", "fetchPlaylistContents"]
    );
    assert_eq!(f.entries_of(2), ["Song 5"]);
}

#[tokio::test]
async fn an_update_asked_for_while_the_import_login_is_open_takes_it_over() {
    let f = fixture();
    f.imported().await;
    f.spotify.cancel().unwrap();
    let run = f.library.spotify_import().unwrap().unwrap().run;
    let attempt = f.spotify.begin_login();

    f.spotify.retarget_login(true);
    assert!(f.spotify.complete_login(attempt, &session(COOKIE)).unwrap());

    assert!(f.spotify.updating());
    assert_eq!(f.library.spotify_import().unwrap().unwrap().run, run);
}

#[tokio::test]
async fn an_import_asked_for_while_the_update_login_is_open_takes_it_over() {
    let f = fixture();
    f.imported().await;
    f.spotify.cancel().unwrap();
    let run = f.library.spotify_import().unwrap().unwrap().run;
    let attempt = f.spotify.begin_update_login();

    f.spotify.retarget_login(false);
    assert!(f.spotify.complete_login(attempt, &session(COOKIE)).unwrap());

    assert!(!f.spotify.updating());
    assert_eq!(f.library.spotify_import().unwrap().unwrap().run, run + 1);
}

#[tokio::test]
async fn without_a_revision_an_update_still_reads_no_playlist_it_has() {
    let f = fixture();
    f.log_in();
    f.token_flow();
    f.page(3, &[1, 2, 3]);
    f.ok(list(vec![counted(1, 1)]));
    f.ok(contents(&[4]));
    f.spotify.run().await;
    assert_eq!(f.state(), ImportState::Done);

    let sent = f.http.sent();
    f.page(3, &[1, 2, 3]);
    f.ok(list(vec![counted(1, 1)]));
    f.spotify.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.asked_since(sent), ["fetchLibraryTracks", "libraryV3"]);

    // A song count that changed does not make an update read the playlist.
    let sent = f.http.sent();
    f.page(3, &[1, 2, 3]);
    f.ok(list(vec![counted(1, 2)]));
    f.spotify.update().await;

    assert_eq!(f.asked_since(sent), ["fetchLibraryTracks", "libraryV3"]);
    assert_eq!(f.entries_of(1), ["Song 4"]);
}

#[tokio::test]
async fn an_unliked_song_of_three_does_not_stop_later_updates() {
    let f = fixture();
    f.imported().await;
    f.page(2, &[1, 3]);
    f.ok(list(vec![listed(1, "One", "a"), listed(2, "Two", "a")]));

    f.spotify.update().await;

    assert_eq!(f.state(), ImportState::Done);

    f.page(3, &[9, 1, 3]);
    f.ok(list(vec![listed(1, "One", "a"), listed(2, "Two", "a")]));
    f.spotify.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.titles(), ["Song 9", "Song 1", "Song 2", "Song 3"]);
}

#[tokio::test]
async fn an_unliked_song_of_three_and_no_playlists_is_still_updated() {
    let f = fixture();
    f.imported_as(&[1, 2, 3], &[]).await;
    f.page(2, &[1, 2]);
    f.no_playlists();

    f.spotify.update().await;

    assert_eq!(f.state(), ImportState::Done);
}

#[tokio::test]
async fn with_no_likes_and_one_playlist_an_update_goes_through() {
    let f = fixture();
    f.imported_as(&[], &[1]).await;
    f.page(0, &[]);
    f.ok(list(vec![listed(1, "Kept", "a")]));

    f.spotify.update().await;

    assert_eq!(f.state(), ImportState::Done);
}

#[tokio::test]
async fn with_one_or_two_likes_and_too_few_playlists_an_update_goes_through() {
    for (liked, playlists) in [(&[1][..], &[][..]), (&[1, 2][..], &[3][..])] {
        let f = fixture();
        f.imported_as(liked, playlists).await;
        f.page(liked.len(), liked);
        let items = playlists.iter().map(|&n| listed(n, "Kept", "a")).collect();
        f.ok(list(items));

        f.spotify.update().await;

        assert_eq!(f.state(), ImportState::Done, "{liked:?}");
    }
}

#[tokio::test]
async fn too_little_to_tell_still_refuses_five_pages_with_none_known() {
    let f = fixture();
    f.imported_as(&[1], &[]).await;
    for n in 0..5 {
        f.page(1000, &[70 + n]);
    }

    f.spotify.update().await;

    f.refused_as_another_account();
}

#[tokio::test]
async fn a_page_of_two_known_songs_is_not_the_end_of_the_read() {
    let f = fixture();
    f.imported().await;
    let sent = f.http.sent();
    f.page(100, &[1, 2]);
    f.page(100, &[3]);
    f.ok(list(vec![listed(1, "One", "a"), listed(2, "Two", "a")]));

    f.spotify.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(
        f.asked_since(sent),
        ["fetchLibraryTracks", "fetchLibraryTracks", "libraryV3"]
    );
}

impl Fixture {
    /// An import made again and given up before it read anything.
    fn give_up_a_re_import(&self) {
        self.library.begin_spotify_import().unwrap();
        self.spotify.cancel().unwrap();
    }

    fn sign_in_to_update(&self) {
        self.log_in_to_update();
        self.token_flow();
    }
}

#[tokio::test]
async fn a_re_import_cancelled_before_the_likes_is_still_updated() {
    let f = fixture();
    f.imported().await;
    f.give_up_a_re_import();
    f.sign_in_to_update();
    assert!(f.library.spotify_import().unwrap().unwrap().finished);
    f.page(100, &[9, 1, 2, 3]);
    f.ok(list(vec![listed(1, "One", "a"), listed(2, "Two", "a")]));

    f.spotify.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.titles(), ["Song 9", "Song 1", "Song 2", "Song 3"]);
    let import = f.library.spotify_import().unwrap().unwrap();
    assert!(import.finished && import.liked_done && import.list_done);
    assert!(f.spotify.status().updatable);
}

#[tokio::test]
async fn partial_likes_of_a_cancelled_first_import_are_updated() {
    let f = fixture();
    f.log_in();
    f.token_flow();
    f.page(100, &[1, 2, 3]);
    f.reply(500, "");
    f.spotify.run().await;
    assert!(matches!(f.state(), ImportState::Stopped { .. }));
    assert_eq!(f.titles(), ["Song 1", "Song 2", "Song 3"]);
    assert!(!f.spotify.status().updatable);
    f.spotify.cancel().unwrap();
    assert!(f.spotify.status().updatable);

    f.clock.advance(Duration::from_secs(600));
    f.log_in_to_update();
    f.token_flow();
    f.page(100, &[9, 1, 2, 3]);
    f.ok(list(vec![]));
    f.spotify.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.titles(), ["Song 9", "Song 1", "Song 2", "Song 3"]);
}

#[tokio::test]
async fn imported_playlists_alone_are_updatable() {
    let f = fixture();
    f.imported().await;
    f.give_up_a_re_import();
    f.library.execute_for_test("DELETE FROM spotify_likes");
    assert!(f.spotify.status().updatable);
    f.sign_in_to_update();
    f.page(3, &[1, 2, 3]);
    f.ok(list(vec![listed(1, "One", "a"), listed(2, "Two", "a")]));

    f.spotify.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.titles(), ["Song 1", "Song 2", "Song 3"]);
}

#[tokio::test]
async fn songs_without_an_import_row_are_updated() {
    let f = fixture();
    f.imported().await;
    f.give_up_a_re_import();
    f.library.execute_for_test("DELETE FROM spotify_import");
    assert!(f.spotify.status().updatable);
    f.sign_in_to_update();
    f.page(100, &[9, 1, 2, 3]);
    f.ok(list(vec![listed(1, "One", "a"), listed(2, "Two", "a")]));

    f.spotify.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.titles(), ["Song 9", "Song 1", "Song 2", "Song 3"]);
    let import = f.library.spotify_import().unwrap().unwrap();
    assert!(import.finished && import.liked_done);
    assert_eq!(import.run, 1);
}

#[tokio::test]
async fn songs_without_an_import_row_are_not_updated_from_another_account() {
    let f = fixture();
    f.imported().await;
    f.give_up_a_re_import();
    f.library.execute_for_test("DELETE FROM spotify_import");
    f.sign_in_to_update();
    f.page(2, &[70, 71]);
    f.ok(list(vec![listed(8, "Theirs", "a")]));

    f.spotify.update().await;

    let ImportState::Stopped { message } = f.state() else {
        panic!("not stopped: {:?}", f.state());
    };
    assert!(message.contains("another account"), "{message}");
    assert_eq!(f.titles(), ["Song 1", "Song 2", "Song 3"]);
}

#[tokio::test]
async fn a_first_import_cancelled_with_nothing_read_is_not_updatable() {
    let f = fixture();
    f.log_in();
    f.spotify.cancel().unwrap();
    assert!(f.library.spotify_import().unwrap().unwrap().finished);
    assert!(!f.spotify.status().updatable);

    f.log_in_to_update();
    f.spotify.update().await;

    let ImportState::Stopped { message } = f.state() else {
        panic!("not stopped: {:?}", f.state());
    };
    assert!(message.contains("import first"), "{message}");
    assert_eq!(f.http.sent(), 0);
}

#[tokio::test]
async fn an_update_refused_once_goes_on_with_new_tokens() {
    let f = fixture();
    f.import_one_for_retry().await;
    let sent = f.http.sent();
    f.token_flow();
    f.reply(401, "");
    f.new_tokens();
    f.page(1, &[1]);
    f.no_playlists();

    // A new process asks for tokens of its own.
    let again = f.restarted();
    let attempt = again.begin_update_login();
    assert!(again.complete_login(attempt, &session(COOKIE)).unwrap());
    again.update().await;

    assert_eq!(again.status().state, ImportState::Done);
    assert_eq!(f.http.sent(), sent + 10);
}

impl Fixture {
    async fn import_one_for_retry(&self) {
        self.log_in();
        self.token_flow();
        self.page(1, &[1]);
        self.no_playlists();
        self.spotify.run().await;
        assert_eq!(self.state(), ImportState::Done);
    }
}

#[tokio::test]
async fn the_cool_downs_of_an_update_count_together_and_the_third_stops_it() {
    let f = fixture();
    f.imported().await;
    // The liked songs, the list of playlists, and a new playlist's songs.
    f.reply(429, "");
    f.ok(SERVER_TIME);
    f.ok(token_until(false, LASTING));
    f.page(3, &[1, 2, 3]);
    f.reply(429, "");
    let new = [(1, "One"), (2, "Two"), (3, "Three")];
    f.ok(list(new.map(|(n, name)| listed(n, name, "a")).to_vec()));
    f.reply(429, "");

    f.spotify.update().await;

    let message = SLOWED_DOWN.to_owned();
    assert_eq!(f.state(), ImportState::Stopped { message });
    assert!(f.spotify.status().update);
    assert!(f.spotify.turn.try_lock().is_ok());

    f.lasting_token_flow();
    f.ok(contents(&[6]));
    f.spotify.run().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.entries_of(3), ["Song 6"]);
}
