//! Pulling one playlist: read again, and only what is new is added.

use super::update::{contents, list, listed};
use super::*;
use crate::sources::import::UpdateChanges;
use crate::sources::spotify::page::fake::id;

#[tokio::test]
async fn pulling_a_playlist_reads_only_it_and_adds_its_new_songs() {
    let f = fixture();
    f.imported().await;
    let sent = f.http.sent();
    f.ok(contents(&[5, 6, 7]));

    f.spotify
        .pull_playlist(&format!("spotify-{}", id(2)))
        .await
        .unwrap();

    assert_eq!(f.asked_since(sent), ["fetchPlaylistContents"]);
    assert_eq!(f.entries_of(2), ["Song 5", "Song 6", "Song 7"]);
    assert_eq!(f.entries_of(1), ["Song 4"]);
    assert_eq!(f.titles(), ["Song 1", "Song 2", "Song 3"]);
    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(
        f.changes(),
        Some(UpdateChanges {
            songs: 0,
            playlists: 1
        })
    );
}

#[tokio::test]
async fn pulling_never_removes_a_song_and_keeps_a_removed_one_out() {
    let f = fixture();
    f.imported().await;
    let local = format!("spotify-{}", id(2));
    f.ok(contents(&[5, 6]));
    f.spotify.pull_playlist(&local).await.unwrap();
    let first = f.library.playlist_track_ids(&local).unwrap()[0];
    assert!(
        f.library
            .remove_from_playlist(&local, 0, first)
            .unwrap()
            .is_some()
    );

    // Spotify dropped song 6, still has the song taken out here, and a new one.
    f.ok(contents(&[5, 8]));
    f.spotify.pull_playlist(&local).await.unwrap();

    assert_eq!(f.entries_of(2), ["Song 6", "Song 8"]);
}

#[tokio::test]
async fn pulling_keeps_a_name_the_user_chose() {
    let f = fixture();
    f.imported().await;
    let local = format!("spotify-{}", id(1));
    f.library.rename_playlist(&local, "Mine").unwrap();
    f.ok(contents(&[4, 9]));

    f.spotify.pull_playlist(&local).await.unwrap();

    assert_eq!(f.library.playlist(&local).unwrap().name, "Mine");
    assert_eq!(f.entries_of(1), ["Song 4", "Song 9"]);
}

#[tokio::test]
async fn pulling_with_nothing_new_changes_nothing() {
    let mut f = fixture();
    let told: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = Arc::clone(&told);
    f.spotify = f
        .restarted()
        .on_playlist(move |id| sink.lock().unwrap().push(id.to_owned()));
    f.imported().await;
    told.lock().unwrap().clear();
    f.ok(contents(&[4]));

    f.spotify
        .pull_playlist(&format!("spotify-{}", id(1)))
        .await
        .unwrap();

    assert_eq!(f.entries_of(1), ["Song 4"]);
    // The UI is not told of a playlist that did not change.
    assert!(told.lock().unwrap().is_empty());
    assert_eq!(
        f.changes(),
        Some(UpdateChanges {
            songs: 0,
            playlists: 0
        })
    );
}

#[tokio::test]
async fn a_pull_that_cannot_read_the_playlist_says_so_and_changes_nothing() {
    let f = fixture();
    f.imported().await;
    f.reply(500, "{}");

    let refused = f.spotify.pull_playlist(&format!("spotify-{}", id(1))).await;

    assert!(refused.is_err());
    assert_eq!(f.entries_of(1), ["Song 4"]);
}

#[tokio::test]
async fn only_a_playlist_imported_from_spotify_can_be_pulled() {
    let f = fixture();
    f.imported().await;
    let own = f.library.create_playlist("Own").unwrap();
    let sent = f.http.sent();

    assert!(f.spotify.pull_playlist(&own.id).await.is_err());
    assert!(f.spotify.pull_playlist("youtube-PL1").await.is_err());
    assert!(f.spotify.pull_playlist("nope").await.is_err());

    assert_eq!(f.http.sent(), sent);
    assert_eq!(f.state(), ImportState::Done);
}

#[tokio::test]
async fn without_a_sign_in_a_pull_asks_for_one_and_sends_nothing() {
    let f = fixture();
    f.imported().await;
    f.spotify.cancel().unwrap();
    let sent = f.http.sent();
    let local = format!("spotify-{}", id(1));

    assert!(f.spotify.needs_login_to_update());
    assert!(f.spotify.pull_playlist(&local).await.is_err());

    assert_eq!(f.http.sent(), sent);
}

#[tokio::test]
async fn a_sign_in_made_for_a_pull_pulls_that_playlist_and_only_once() {
    let f = fixture();
    f.imported().await;
    f.spotify.cancel().unwrap();
    let local = format!("spotify-{}", id(1));

    let attempt = f.spotify.begin_pull_login(&local);
    assert!(f.spotify.complete_login(attempt, &session(COOKIE)).unwrap());
    assert_eq!(
        f.spotify.take_pull_target().as_deref(),
        Some(local.as_str())
    );
    assert_eq!(f.spotify.take_pull_target(), None);

    // An import asked for while the window is open takes the login over.
    let attempt = f.spotify.begin_pull_login(&local);
    f.spotify.retarget_login(false);
    assert!(f.spotify.complete_login(attempt, &session(COOKIE)).unwrap());
    assert_eq!(f.spotify.take_pull_target(), None);
}

#[tokio::test]
async fn a_pull_after_its_sign_in_runs_though_the_login_set_the_importing_state() {
    let mut f = fixture();
    let told: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = Arc::clone(&told);
    f.spotify = f
        .restarted()
        .on_playlist(move |id| sink.lock().unwrap().push(id.to_owned()));
    f.imported().await;
    f.spotify.cancel().unwrap();
    told.lock().unwrap().clear();
    let local = format!("spotify-{}", id(1));

    let attempt = f.spotify.begin_pull_login(&local);
    assert!(f.spotify.complete_login(attempt, &session(COOKIE)).unwrap());
    assert_eq!(f.state(), ImportState::Importing);
    // Not a second run in the way: the state is the sign-in's own.
    assert_eq!(f.spotify.pull_playlist(&local).await, Err(BUSY.to_owned()));

    f.token_flow();
    f.ok(contents(&[4, 9]));
    f.spotify.pull_playlist_after_login(&local).await.unwrap();

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.entries_of(1), ["Song 4", "Song 9"]);
    assert_eq!(*told.lock().unwrap(), [local]);
}

#[tokio::test]
async fn a_sign_in_that_fails_drops_the_pull_it_was_for() {
    let f = fixture();
    f.imported().await;
    f.spotify.cancel().unwrap();
    let local = format!("spotify-{}", id(1));

    let attempt = f.spotify.begin_pull_login(&local);
    assert!(f.spotify.fail_login(attempt, "closed"));

    assert_eq!(f.spotify.take_pull_target(), None);
}

#[tokio::test]
async fn the_list_is_not_asked_for_by_a_pull() {
    let f = fixture();
    f.imported().await;
    let sent = f.http.sent();
    f.ok(contents(&[4]));
    // The list would have named a new playlist; a pull never asks for it.
    f.ok(list(vec![listed(1, "One", "a"), listed(3, "Three", "a")]));

    f.spotify
        .pull_playlist(&format!("spotify-{}", id(1)))
        .await
        .unwrap();

    assert_eq!(f.http.sent(), sent + 1);
}

#[tokio::test]
async fn an_update_may_start_by_itself_only_with_an_import_and_a_stored_sign_in() {
    let f = fixture();
    assert!(!f.spotify.can_update_quietly());

    f.imported().await;
    assert!(f.spotify.can_update_quietly());

    f.spotify.cancel().unwrap();
    assert!(!f.spotify.can_update_quietly());
}
