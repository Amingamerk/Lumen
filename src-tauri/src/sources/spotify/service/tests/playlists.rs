//! The playlists, imported in the same run after the liked songs.

use serde_json::{Value, json};

use super::*;
use crate::library::PlaylistSummary;
use crate::sources::spotify::page::fake::id;

/// One song as a playlist page lists it.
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

fn contents(total: usize, songs: &[u32]) -> String {
    let items: Vec<Value> = songs.iter().map(|&n| entry(n)).collect();
    json!({"data": {"playlistV2": {"__typename": "Playlist",
        "content": {"totalCount": total, "items": items}}}})
    .to_string()
}

fn listed(n: u32, name: &str) -> Value {
    json!({"item": {"data": {
        "__typename": "Playlist",
        "uri": format!("spotify:playlist:{}", id(n)),
        "name": name,
        "images": {"items": [{"sources": [
            {"url": format!("https://mosaic.scdn.co/300/{n}"), "width": 300}
        ]}]}
    }}})
}

fn list(total: usize, items: Vec<Value>) -> String {
    json!({"data": {"me": {"libraryV3": {"totalCount": total, "items": items}}}}).to_string()
}

impl Fixture {
    /// An import of no liked songs and these playlists, each as its pages.
    async fn import(&self, playlists: &[(Value, Vec<String>)]) {
        self.log_in();
        self.token_flow();
        self.page(0, &[]);
        let items = playlists.iter().map(|(item, _)| item.clone()).collect();
        self.ok(list(playlists.len(), items));
        for (_, pages) in playlists {
            for page in pages {
                self.ok(page.clone());
            }
        }
        self.spotify.run().await;
    }

    fn playlists(&self) -> Vec<PlaylistSummary> {
        self.library.playlists().unwrap()
    }

    fn songs_of(&self, playlist: &PlaylistSummary) -> Vec<String> {
        let slice = self.library.playlist_slice(&playlist.id, 0, 200).unwrap();
        slice.tracks.into_iter().map(|row| row.title).collect()
    }
}

#[tokio::test]
async fn a_playlist_with_two_pages_imports_in_order() {
    let f = fixture();

    f.import(&[(
        listed(1, "Road trip"),
        vec![contents(3, &[3, 1]), contents(3, &[2])],
    )])
    .await;

    assert_eq!(f.state(), ImportState::Done);
    let playlists = f.playlists();
    assert_eq!(playlists.len(), 1);
    assert_eq!(playlists[0].name, "Road trip");
    assert_eq!(f.songs_of(&playlists[0]), ["Song 3", "Song 1", "Song 2"]);
    assert_eq!(f.offsets(), [0, 0, 0, 2]);
    // Matching still has the playlist's songs to look up.
    assert!(f.spotify.status().sign_in_kept);
}

#[tokio::test]
async fn a_re_import_updates_a_playlist_in_place() {
    let f = fixture();
    f.import(&[(listed(1, "Road trip"), vec![contents(3, &[1, 2, 3])])])
        .await;
    let first = f.playlists();

    f.import(&[(listed(1, "Road trip 2"), vec![contents(3, &[1, 3, 4])])])
        .await;

    let second = f.playlists();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].id, first[0].id);
    assert_eq!(second[0].name, "Road trip 2");
    // An update only adds: Song 2 is no longer on Spotify but stays here.
    assert_eq!(
        f.songs_of(&second[0]),
        ["Song 1", "Song 2", "Song 3", "Song 4"]
    );
}

#[tokio::test]
async fn a_song_in_two_playlists_and_the_liked_songs_is_stored_once() {
    let f = fixture();
    f.log_in();
    f.token_flow();
    f.page(1, &[7]);
    f.ok(list(2, vec![listed(1, "One"), listed(2, "Two")]));
    f.ok(contents(1, &[7]));
    f.ok(contents(2, &[7, 7]));

    f.spotify.run().await;

    let playlists = f.playlists();
    let ids: Vec<_> = playlists
        .iter()
        .flat_map(|p| f.library.playlist_track_ids(&p.id).unwrap())
        .collect();
    let liked = f.library.spotify_slice(0, 10).unwrap().tracks[0].id;
    // Repeats stay as entries, all of the one Track.
    assert_eq!(ids, [liked, liked, liked]);
}

#[tokio::test]
async fn a_playlist_keeps_its_own_cover() {
    let f = fixture();

    f.import(&[(listed(1, "Road trip"), vec![contents(1, &[1])])])
        .await;

    let playlist = &f.playlists()[0];
    assert!(playlist.imported_from.is_some());
    let cover = playlist.cover_track.expect("a cover");
    assert_eq!(
        f.library.artwork_url(cover).unwrap().as_deref(),
        Some("https://mosaic.scdn.co/300/1")
    );
}

#[tokio::test]
async fn a_broken_off_re_import_leaves_the_old_list_and_goes_on_after_a_restart() {
    let f = fixture();
    f.import(&[(listed(1, "Road trip"), vec![contents(2, &[1, 2])])])
        .await;

    f.log_in();
    f.token_flow();
    f.page(0, &[]);
    f.ok(list(1, vec![listed(1, "Road trip")]));
    f.ok(contents(2, &[3]));
    f.reply(500, "");
    f.spotify.run().await;

    assert!(matches!(f.state(), ImportState::Stopped { .. }));
    assert_eq!(f.songs_of(&f.playlists()[0]), ["Song 1", "Song 2"]);
    let again = f.restarted();
    assert!(again.restore());
    f.token_flow();
    f.ok(contents(2, &[4]));
    again.run().await;

    assert_eq!(again.status().state, ImportState::Done);
    assert_eq!(
        f.songs_of(&f.playlists()[0]),
        ["Song 1", "Song 2", "Song 3", "Song 4"]
    );
    assert_eq!(f.offsets().last(), Some(&1));
}

#[tokio::test]
async fn a_playlist_that_is_gone_and_entries_that_are_no_playlist_are_passed_over() {
    let f = fixture();
    let folder = json!({"item": {"data": {"__typename": "Folder", "name": "F"}}});
    let gone = r#"{"data":{"playlistV2":{"__typename":"NotFound"}}}"#.to_owned();

    f.import(&[
        (folder, vec![]),
        (listed(1, "Gone"), vec![gone]),
        (listed(2, "Kept"), vec![contents(1, &[1])]),
    ])
    .await;

    assert_eq!(f.state(), ImportState::Done);
    let names: Vec<String> = f.playlists().into_iter().map(|p| p.name).collect();
    assert_eq!(names, ["Kept"]);
}

#[tokio::test]
async fn each_finished_playlist_is_told_and_its_progress_counted() {
    let mut f = fixture();
    let told: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = Arc::clone(&told);
    f.spotify = f
        .restarted()
        .on_playlist(move |id| sink.lock().unwrap().push(id.to_owned()));

    f.import(&[
        (listed(1, "One"), vec![contents(1, &[1])]),
        (listed(2, "Two"), vec![contents(1, &[2])]),
    ])
    .await;

    let ids: Vec<String> = f.playlists().into_iter().map(|p| p.id).collect();
    assert_eq!(*told.lock().unwrap(), ids);
    let progress: Vec<_> = f
        .heard
        .lock()
        .unwrap()
        .iter()
        .filter_map(|status| status.playlists)
        .map(|p| (p.done, p.total))
        .collect();
    assert!(progress.contains(&(1, 2)), "{progress:?}");
    assert_eq!(progress.last(), Some(&(2, 2)));
}

#[tokio::test]
async fn cancelling_drops_the_half_read_playlists() {
    let f = fixture();
    f.log_in();
    f.token_flow();
    f.page(0, &[]);
    f.ok(list(1, vec![listed(1, "Road trip")]));
    f.ok(contents(2, &[1]));
    f.reply(500, "");
    f.spotify.run().await;

    f.spotify.cancel().unwrap();

    assert!(f.playlists().is_empty());
    assert!(f.library.next_spotify_playlist().unwrap().is_none());
    assert!(f.secrets.keys().is_empty());
}

#[tokio::test]
async fn playlists_are_asked_for_as_the_web_player_asks() {
    let f = fixture();

    f.import(&[(listed(1, "Road trip"), vec![contents(1, &[1])])])
        .await;

    let bodies: Vec<Value> = f
        .http
        .bodies()
        .iter()
        .filter_map(|body| serde_json::from_str::<Value>(body).ok())
        .filter(|body| body["operationName"].is_string())
        .collect();
    let asked: Vec<&str> = bodies
        .iter()
        .filter_map(|body| body["operationName"].as_str())
        .collect();
    assert_eq!(
        asked,
        ["fetchLibraryTracks", "libraryV3", "fetchPlaylistContents"]
    );
    assert_eq!(bodies[1]["variables"]["filters"], json!(["Playlists"]));
    assert_eq!(
        bodies[2]["variables"]["uri"],
        json!(format!("spotify:playlist:{}", id(1)))
    );
    // The cookie still goes to the token endpoint only.
    let with_cookie = f
        .http
        .headers()
        .iter()
        .filter(|headers| headers.iter().any(|(name, _)| *name == "cookie"))
        .count();
    assert_eq!(with_cookie, 1);
}

const GENERIC_ERROR: &str = r#"{"data":{"playlistV2":{"__typename":"GenericError"}}}"#;
const REPLY_ERRORS: &str = r#"{"errors":[{"message":"boom"}],"data":{"playlistV2":null}}"#;

impl Fixture {
    /// A first import of two playlists of one song each.
    async fn import_two(&self) {
        self.import(&[
            (listed(1, "One"), vec![contents(1, &[1])]),
            (listed(2, "Two"), vec![contents(1, &[2])]),
        ])
        .await;
    }

    /// Starts a second import of the same two, up to their pages.
    fn again_two(&self) {
        self.log_in();
        self.token_flow();
        self.page(0, &[]);
        self.ok(list(2, vec![listed(1, "One"), listed(2, "Two")]));
    }

    fn all_songs(&self) -> Vec<Vec<String>> {
        self.playlists().iter().map(|p| self.songs_of(p)).collect()
    }
}

#[tokio::test]
async fn a_forbidden_playlist_is_passed_over_and_keeps_its_copy() {
    let f = fixture();
    f.import_two().await;
    f.again_two();
    f.reply(403, "");
    f.ok(contents(1, &[3]));

    f.spotify.run().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(
        f.all_songs(),
        vec![vec!["Song 1"], vec!["Song 2", "Song 3"]]
    );
    assert!(f.spotify.status().sign_in_kept);
}

#[tokio::test]
async fn playlists_forbidden_in_a_row_pause_the_import() {
    let f = fixture();
    f.log_in();
    f.token_flow();
    f.page(0, &[]);
    let four = (1..=4).map(|n| listed(n, "P")).collect();
    f.ok(list(4, four));
    for _ in 0..3 {
        f.reply(403, "");
    }

    f.spotify.run().await;

    assert_eq!(f.state(), ImportState::Paused);
    assert!(f.stored_secret().contains(COOKIE));
    f.spotify.resume();
    f.token_flow();
    f.ok(contents(1, &[4]));
    f.spotify.run().await;
    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.all_songs(), [["Song 4"]]);
}

#[tokio::test]
async fn a_sign_in_refused_on_a_playlist_page_expires_the_session() {
    let f = fixture();
    f.import_two().await;
    f.again_two();
    f.refused_twice();

    f.spotify.run().await;

    assert_eq!(f.state(), ImportState::Expired);
    assert!(!f.stored_secret().contains(COOKIE));
    assert_eq!(f.library.spotify_queued().unwrap(), 2);
}

#[tokio::test]
async fn a_playlist_spotify_cannot_show_is_passed_over() {
    for kind in ["GenericError", "SomethingNew"] {
        let f = fixture();
        f.import_two().await;
        f.again_two();
        f.ok(GENERIC_ERROR.replace("GenericError", kind));
        f.ok(contents(1, &[3]));

        f.spotify.run().await;

        assert_eq!(f.state(), ImportState::Done, "{kind}");
        assert_eq!(
            f.all_songs(),
            vec![vec!["Song 1"], vec!["Song 2", "Song 3"]],
            "{kind}"
        );
    }
}

#[tokio::test]
async fn a_playlist_that_keeps_failing_is_given_up_after_three_tries() {
    let f = fixture();
    f.import_two().await;
    f.again_two();
    for attempt in 1..=3 {
        if attempt > 1 {
            f.token_flow();
        }
        f.ok(REPLY_ERRORS);
        f.spotify.run().await;
    }

    // The third failure in a row also pauses the gate.
    assert_eq!(f.state(), ImportState::Paused);
    f.spotify.resume();
    f.token_flow();
    f.ok(contents(1, &[3]));
    f.spotify.run().await;
    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(
        f.all_songs(),
        vec![vec!["Song 1"], vec!["Song 2", "Song 3"]]
    );
}

#[tokio::test]
async fn a_reply_of_an_unknown_shape_writes_nothing() {
    let strange = json!({"data": {"playlistV2": {"__typename": "Playlist",
        "content": {"totalCount": 1, "items": [{"entry": {}}]}}}})
    .to_string();
    let no_total = json!({"data": {"playlistV2": {"__typename": "Playlist",
        "content": {"items": [entry(3)]}}}})
    .to_string();
    let partly = json!({"data": {"playlistV2": {"__typename": "Playlist",
    "content": {"totalCount": 2, "items": [
        {"itemV2": {"data": {"__typename": "Episode"}}},
        {"itemV2": {"data": {"__typename": "SomethingNew"}}}
    ]}}}})
    .to_string();
    for pages in [
        vec![strange],
        // One known item does not vouch for the unknown ones.
        vec![partly],
        vec![no_total],
        // An empty page before the end.
        vec![contents(2, &[])],
        vec![contents(2, &[3]), contents(2, &[])],
    ] {
        let f = fixture();
        f.import(&[(listed(1, "One"), vec![contents(1, &[1])])])
            .await;
        f.log_in();
        f.token_flow();
        f.page(0, &[]);
        f.ok(list(1, vec![listed(1, "One")]));
        for page in &pages {
            f.ok(page.clone());
        }

        f.spotify.run().await;

        assert!(
            matches!(f.state(), ImportState::Stopped { .. }),
            "{pages:?}"
        );
        assert_eq!(f.all_songs(), [["Song 1"]], "{pages:?}");
    }
}

#[tokio::test]
async fn items_that_are_known_to_be_no_song_are_left_out() {
    let f = fixture();
    let others = json!({"data": {"playlistV2": {"__typename": "Playlist",
    "content": {"totalCount": 3, "items": [
        {"itemV2": {"data": {"__typename": "Episode"}}},
        {"itemV2": {"data": {"__typename": "LocalTrack"}}},
        {"itemV2": {"data": {"__typename": "NotFound"}}}
    ]}}}})
    .to_string();

    f.import(&[(listed(1, "Talk"), vec![others])]).await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.playlists()[0].track_count, 0);
}

#[tokio::test]
async fn a_song_may_carry_its_address_beside_its_data() {
    let f = fixture();
    let mut item = entry(1);
    let uri = item["itemV2"]["data"]["uri"].take();
    item["itemV2"]["_uri"] = uri;
    let page = json!({"data": {"playlistV2": {"__typename": "Playlist",
        "content": {"totalCount": 1, "items": [item]}}}})
    .to_string();

    f.import(&[(listed(1, "One"), vec![page])]).await;

    assert_eq!(f.all_songs(), [["Song 1"]]);
}

#[tokio::test]
async fn a_cover_from_an_unknown_host_leaves_the_songs_to_cover_the_playlist() {
    let f = fixture();
    let mut item = listed(1, "One");
    item["item"]["data"]["images"]["items"][0]["sources"][0]["url"] =
        json!("https://covers.example/1");
    let mut song = entry(1);
    song["itemV2"]["data"]["albumOfTrack"]["coverArt"]["sources"] =
        json!([{"url": "https://i.scdn.co/image/song", "width": 300}]);
    let page = json!({"data": {"playlistV2": {"__typename": "Playlist",
        "content": {"totalCount": 1, "items": [song]}}}})
    .to_string();

    f.import(&[(item, vec![page])]).await;

    let cover = f.playlists()[0].cover_track.expect("a cover");
    assert_eq!(
        f.library.artwork_url(cover).unwrap().as_deref(),
        Some("https://i.scdn.co/image/song")
    );
}

#[tokio::test]
async fn a_failing_token_flow_does_not_count_against_a_playlist() {
    let f = fixture();
    f.import_two().await;
    f.again_two();
    f.refused_twice();
    f.spotify.run().await;
    f.log_in();
    for _ in 0..3 {
        f.ok(web_page());
        f.ok("junk");
        f.spotify.run().await;
    }

    assert_eq!(f.state(), ImportState::Paused);
    assert_eq!(f.library.spotify_queued().unwrap(), 2);
}

#[tokio::test]
async fn a_good_page_forgets_the_failed_tries_before_it() {
    let f = fixture();
    f.import(&[(listed(1, "One"), vec![REPLY_ERRORS.to_owned()])])
        .await;
    f.token_flow();
    f.ok(REPLY_ERRORS);
    f.spotify.run().await;
    f.token_flow();
    f.ok(contents(2, &[1]));
    f.ok(REPLY_ERRORS);
    f.spotify.run().await;
    f.token_flow();
    f.ok(contents(2, &[2]));
    f.spotify.run().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.all_songs(), [["Song 1", "Song 2"]]);
}

#[tokio::test]
async fn a_playlist_page_refused_once_is_asked_again_with_new_tokens() {
    let f = fixture();
    f.import_two().await;
    f.again_two();
    f.reply(401, "");
    f.new_tokens();
    f.ok(contents(1, &[1]));
    f.ok(contents(1, &[3]));

    f.spotify.run().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(
        f.all_songs(),
        vec![vec!["Song 1"], vec!["Song 2", "Song 3"]]
    );
}
