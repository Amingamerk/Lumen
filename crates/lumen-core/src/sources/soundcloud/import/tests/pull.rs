//! Pulling one playlist: read again, and only what is new is added.

use super::*;
use crate::sources::import::UpdateChanges;

impl Fixture {
    /// Imports three likes and the playlists 8 and 9.
    async fn with_playlists(&self) {
        self.me();
        self.likes(&[1, 2, 3], None);
        self.lists(&[8, 9]);
        self.playlist(8, 1, &[]);
        self.playlist(9, 2, &[]);
        self.import.run().await;
        assert_eq!(self.state(), ImportState::Done);
    }

    fn urls_since(&self, from: usize) -> Vec<String> {
        self.transport.urls()[from..]
            .iter()
            .map(|url| url.split('?').next().unwrap().to_owned())
            .collect()
    }
}

#[tokio::test]
async fn pulling_a_playlist_reads_only_it_and_adds_its_new_songs() {
    let f = Fixture::new();
    f.with_playlists().await;
    let sent = f.transport.sent();
    // Song 1 is known; song 4 is named only, so its description is asked for.
    f.playlist(9, 2, &[1, 4]);
    f.songs(&[4]);

    f.import.pull_playlist("soundcloud-9").await.unwrap();

    assert_eq!(f.urls_since(sent).len(), 2);
    assert_eq!(f.entries("soundcloud-9"), ["Song 2", "Song 1", "Song 4"]);
    assert_eq!(f.entries("soundcloud-8"), ["Song 1"]);
    assert_eq!(f.liked().len(), 3);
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
    f.playlist(9, 2, &[1]);
    f.import.pull_playlist("soundcloud-9").await.unwrap();
    let first = f.library.playlist_track_ids("soundcloud-9").unwrap()[0];
    assert!(
        f.library
            .remove_from_playlist("soundcloud-9", 0, first)
            .unwrap()
            .is_some()
    );

    // SoundCloud dropped song 1 and has song 2, which was taken out here.
    f.playlist(9, 2, &[3]);
    f.import.pull_playlist("soundcloud-9").await.unwrap();

    assert_eq!(f.entries("soundcloud-9"), ["Song 1", "Song 3"]);
}

#[tokio::test]
async fn pulling_keeps_a_name_the_user_chose() {
    let f = Fixture::new();
    f.with_playlists().await;
    f.library.rename_playlist("soundcloud-9", "Mine").unwrap();
    f.playlist(9, 2, &[1]);

    f.import.pull_playlist("soundcloud-9").await.unwrap();

    assert_eq!(f.library.playlist("soundcloud-9").unwrap().name, "Mine");
    assert_eq!(f.entries("soundcloud-9"), ["Song 2", "Song 1"]);
}

#[tokio::test]
async fn pulling_with_nothing_new_changes_nothing() {
    let mut f = Fixture::new();
    let wrote: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = Arc::clone(&wrote);
    f.import = Import::new(Arc::clone(&f.account), Arc::clone(&f.library), |_| {})
        .on_playlist(move |id| sink.lock().unwrap().push(id.to_owned()));
    f.with_playlists().await;
    wrote.lock().unwrap().clear();
    f.playlist(9, 2, &[]);

    f.import.pull_playlist("soundcloud-9").await.unwrap();

    assert_eq!(f.entries("soundcloud-9"), ["Song 2"]);
    // The UI is not told of a playlist that did not change.
    assert!(wrote.lock().unwrap().is_empty());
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
    f.answer(status(500));

    assert!(f.import.pull_playlist("soundcloud-9").await.is_err());

    assert_eq!(f.entries("soundcloud-9"), ["Song 2"]);
    assert!(matches!(f.state(), ImportState::Stopped { .. }));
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
    assert_eq!(f.state(), ImportState::Done);
}

#[tokio::test]
async fn an_update_may_start_by_itself_only_with_an_import_and_a_sign_in() {
    let f = Fixture::new();
    assert!(!f.import.can_update_quietly());

    f.with_playlists().await;
    assert!(f.import.can_update_quietly());
}
