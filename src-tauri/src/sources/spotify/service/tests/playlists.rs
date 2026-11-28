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
    assert!(f.secrets.keys().is_empty());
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
    assert_eq!(f.songs_of(&second[0]), ["Song 1", "Song 3", "Song 4"]);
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
    assert!(playlist.from_spotify);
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
    assert_eq!(f.songs_of(&f.playlists()[0]), ["Song 3", "Song 4"]);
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
