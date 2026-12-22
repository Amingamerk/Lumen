//! Pulling one playlist: read again, and only what is new is added.

use super::*;
use crate::sources::import::UpdateChanges;

impl Fixture {
    /// Imports three liked songs and the playlists `PL1` and `PL2`.
    async fn with_playlists(&self) {
        self.songs(&["likedVideo1", "likedVideo2", "likedVideo3"], None);
        self.lists(&["PL1", "PL2"]);
        self.songs(&["oneVideo001"], None);
        self.songs(&["twoVideo001"], None);
        self.import.run().await;
        assert_eq!(self.state(), ImportState::Done);
        self.wrote.lock().unwrap().clear();
    }

    fn asked_after(&self, from: usize) -> Vec<String> {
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
}

#[tokio::test]
async fn pulling_a_playlist_reads_only_it_and_adds_its_new_songs() {
    let f = Fixture::new();
    f.with_playlists().await;
    let sent = f.transport.sent();
    f.songs(&["oneVideo001", "oneVideo002", "oneVideo003"], None);

    f.import.pull_playlist("youtube-PL1").await.unwrap();

    assert_eq!(f.asked_after(sent), ["VLPL1"]);
    assert_eq!(
        f.entries("youtube-PL1"),
        ["oneVideo001", "oneVideo002", "oneVideo003"]
    );
    assert_eq!(f.entries("youtube-PL2"), ["twoVideo001"]);
    assert_eq!(f.liked().len(), 3);
    assert_eq!(*f.wrote.lock().unwrap(), ["youtube-PL1"]);
    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(
        f.import.status().changes,
        Some(UpdateChanges {
            songs: 0,
            playlists: 1
        })
    );
}

#[tokio::test]
async fn pulling_never_removes_a_song_and_keeps_a_removed_one_out() {
    let f = Fixture::new();
    f.with_playlists().await;
    f.songs(&["oneVideo001", "oneVideo002"], None);
    f.import.pull_playlist("youtube-PL1").await.unwrap();
    let first = f.library.playlist_track_ids("youtube-PL1").unwrap()[0];
    assert!(
        f.library
            .remove_from_playlist("youtube-PL1", 0, first)
            .unwrap()
            .is_some()
    );

    // YouTube Music dropped one song, still has the one taken out here, and
    // has a new one.
    f.songs(&["oneVideo001", "oneVideo003"], None);
    f.import.pull_playlist("youtube-PL1").await.unwrap();

    assert_eq!(f.entries("youtube-PL1"), ["oneVideo002", "oneVideo003"]);
}

#[tokio::test]
async fn pulling_keeps_a_name_the_user_chose() {
    let f = Fixture::new();
    f.with_playlists().await;
    f.library.rename_playlist("youtube-PL1", "Mine").unwrap();
    f.songs(&["oneVideo001", "oneVideo002"], None);

    f.import.pull_playlist("youtube-PL1").await.unwrap();

    assert_eq!(f.library.playlist("youtube-PL1").unwrap().name, "Mine");
    assert_eq!(f.entries("youtube-PL1").len(), 2);
}

#[tokio::test]
async fn pulling_with_nothing_new_changes_nothing() {
    let f = Fixture::new();
    f.with_playlists().await;
    f.songs(&["oneVideo001"], None);

    f.import.pull_playlist("youtube-PL1").await.unwrap();

    assert_eq!(f.entries("youtube-PL1"), ["oneVideo001"]);
    // The UI is not told of a playlist that did not change.
    assert!(f.wrote.lock().unwrap().is_empty());
    assert_eq!(
        f.import.status().changes,
        Some(UpdateChanges {
            songs: 0,
            playlists: 0
        })
    );
}

#[tokio::test]
async fn a_pull_that_cannot_read_the_playlist_says_so_and_changes_nothing() {
    let f = Fixture::new();
    f.with_playlists().await;
    f.status(500);

    let refused = f.import.pull_playlist("youtube-PL1").await;

    assert!(refused.is_err());
    assert_eq!(f.entries("youtube-PL1"), ["oneVideo001"]);
    f.stopped("");
}

#[tokio::test]
async fn only_a_playlist_imported_from_this_service_can_be_pulled() {
    let f = Fixture::new();
    f.with_playlists().await;
    let own = f.library.create_playlist("Own").unwrap();
    let sent = f.transport.sent();

    assert!(f.import.pull_playlist(&own.id).await.is_err());
    assert!(f.import.pull_playlist("spotify-abc").await.is_err());
    assert!(f.import.pull_playlist("nope").await.is_err());

    assert_eq!(f.transport.sent(), sent);
}

#[tokio::test]
async fn nothing_is_pulled_for_an_account_that_is_signed_out() {
    let f = Fixture::new();
    f.with_playlists().await;
    let sent = f.transport.sent();
    f.account.disconnect(|_| {}).unwrap();

    assert!(f.import.pull_playlist("youtube-PL1").await.is_err());
    assert_eq!(f.transport.sent(), sent);
}

#[tokio::test]
async fn an_update_may_start_by_itself_only_with_an_import_and_a_sign_in() {
    let f = Fixture::new();
    assert!(!f.import.can_update_quietly());

    f.with_playlists().await;
    assert!(f.import.can_update_quietly());

    f.account.disconnect(|_| {}).unwrap();
    assert!(!f.import.can_update_quietly());
}
