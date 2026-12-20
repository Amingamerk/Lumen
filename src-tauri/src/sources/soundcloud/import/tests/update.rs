//! The update: only what is new since the last import.

use super::*;
use crate::sources::import::UpdateChanges;

impl Fixture {
    /// The only page of the list, as `(id, title, track count)`.
    fn marked(&self, playlists: &[(u64, &str, usize)]) {
        let items: Vec<Value> = playlists
            .iter()
            .map(|(id, title, count)| {
                json!({"kind": "playlist", "id": id, "title": title, "track_count": count,
                    "last_modified": "2026-12-01T10:00:00Z"})
            })
            .collect();
        self.answer(ok(
            json!({"collection": items, "next_href": null}).to_string()
        ));
    }

    /// Imports three likes and the playlists 8 and 9.
    async fn imported(&self) {
        self.me();
        self.likes(&[1, 2, 3], None);
        self.marked(&[(8, "Eight", 1), (9, "Nine", 1)]);
        self.playlist(8, 1, &[]);
        self.playlist(9, 2, &[]);
        self.import.run().await;
        assert_eq!(self.state(), ImportState::Done);
    }

    fn changes(&self) -> Option<UpdateChanges> {
        self.import.status().changes
    }

    fn since(&self, from: usize) -> Vec<String> {
        self.transport.urls()[from..]
            .iter()
            .map(|url| url.split(['?']).next().unwrap().to_owned())
            .collect()
    }
}

#[tokio::test]
async fn one_new_like_reads_one_page_and_goes_on_top() {
    let f = Fixture::new();
    f.imported().await;
    let sent = f.transport.sent();
    f.likes(&[4, 1, 2, 3], Some("more"));
    f.marked(&[(8, "Eight", 1), (9, "Nine", 1)]);

    f.import.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.liked(), ["Song 4", "Song 1", "Song 2", "Song 3"]);
    assert_eq!(f.since(sent), [LIKES, LISTS]);
    assert_eq!(
        f.changes(),
        Some(UpdateChanges {
            songs: 1,
            playlists: 0
        })
    );
    assert!(f.import.status().updatable);
}

#[tokio::test]
async fn an_update_with_no_changes_sends_the_likes_page_and_the_list() {
    let f = Fixture::new();
    f.imported().await;
    let sent = f.transport.sent();
    f.likes(&[1, 2, 3], None);
    f.marked(&[(8, "Eight", 1), (9, "Nine", 1)]);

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
}

#[tokio::test]
async fn only_new_playlists_are_read() {
    let f = Fixture::new();
    f.imported().await;
    let sent = f.transport.sent();
    f.likes(&[1, 2, 3], None);
    // Nine has a new song at SoundCloud, which only pulling it brings.
    f.marked(&[(8, "Eight", 1), (9, "Nine renamed", 2), (10, "Ten", 1)]);
    f.playlist(10, 3, &[]);

    f.import.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.transport.sent(), sent + 3);
    assert_eq!(f.entries("soundcloud-9"), ["Song 2"]);
    assert_eq!(f.entries("soundcloud-10"), ["Song 3"]);
    assert_eq!(f.entries("soundcloud-8"), ["Song 1"]);
    // Nine's new name came with the list, and ten is new.
    assert_eq!(
        f.changes(),
        Some(UpdateChanges {
            songs: 0,
            playlists: 2
        })
    );
}

#[tokio::test]
async fn another_account_is_not_updated_from() {
    let f = Fixture::new();
    f.imported().await;
    // As if the last import had been made with account 7.
    let other = SoundcloudImport {
        user_id: 7,
        ..f.library.soundcloud_import().unwrap().unwrap()
    };
    f.library.store_soundcloud_likes(&[], &other).unwrap();
    let sent = f.transport.sent();

    f.import.update().await;

    f.stopped("another account");
    assert_eq!(f.transport.sent(), sent);
}

#[tokio::test]
async fn a_likes_page_that_fails_writes_nothing() {
    let f = Fixture::new();
    f.imported().await;
    f.likes(&[4, 5, 6], Some("more"));
    f.answer(status(500));

    f.import.update().await;

    assert!(matches!(f.state(), ImportState::Stopped { .. }));
    assert_eq!(f.liked(), ["Song 1", "Song 2", "Song 3"]);
    assert!(f.import.status().updatable);
}

#[tokio::test]
async fn cancelling_an_update_midway_writes_no_part_of_the_likes() {
    let f = Fixture::new();
    f.imported().await;
    let sent = f.transport.sent();
    f.likes(&[4, 5, 6], Some("more"));
    let held = f.transport.hold();

    tokio::join!(f.import.update(), async {
        while f.transport.sent() < sent + 2 {
            tokio::task::yield_now().await;
        }
        f.import.cancel();
        held.send(Ok(ok("{}".to_owned()))).unwrap();
    });

    assert_eq!(f.state(), ImportState::Idle);
    assert_eq!(f.liked(), ["Song 1", "Song 2", "Song 3"]);
    assert!(f.import.status().updatable);
}

#[tokio::test]
async fn a_playlist_that_cannot_be_read_is_not_asked_for_again() {
    let f = Fixture::new();
    f.me();
    f.likes(&[1, 2, 3], None);
    f.marked(&[(8, "Eight", 1), (9, "Nine", 1)]);
    f.playlist(8, 1, &[]);
    f.answer(status(404));
    f.import.run().await;
    assert_eq!(f.state(), ImportState::Done);
    let sent = f.transport.sent();
    f.likes(&[1, 2, 3], None);
    f.marked(&[(8, "Eight", 1), (9, "Nine", 1)]);

    f.import.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.since(sent), [LIKES, LISTS]);
}

/// An import made again and given up before it read anything.
fn cancel_a_re_import(f: &Fixture) {
    f.library.begin_soundcloud_import(42).unwrap();
    f.import.cancel();
}

#[tokio::test]
async fn a_re_import_cancelled_before_the_likes_is_still_updated() {
    let f = Fixture::new();
    f.imported().await;
    cancel_a_re_import(&f);
    assert!(f.import.status().updatable);
    let sent = f.transport.sent();
    f.likes(&[4, 1, 2, 3], Some("more"));
    f.marked(&[(8, "Eight", 1), (9, "Nine", 1)]);

    f.import.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.liked(), ["Song 4", "Song 1", "Song 2", "Song 3"]);
    assert_eq!(f.since(sent), [LIKES, LISTS]);
    let import = f.library.soundcloud_import().unwrap().unwrap();
    assert!(import.finished && import.liked_done && import.list_done);
    assert!(f.import.status().updatable);
}

#[tokio::test]
async fn partial_likes_of_a_cancelled_first_import_are_updated() {
    let f = Fixture::new();
    f.me();
    f.likes(&[1, 2, 3], Some("two"));
    f.answer(status(500));
    f.import.run().await;
    assert!(matches!(f.state(), ImportState::Stopped { .. }));
    assert!(!f.import.status().updatable);
    f.import.cancel();
    assert!(f.import.status().updatable);

    f.clock.advance(std::time::Duration::from_secs(3600));
    f.likes(&[4, 1, 2, 3], Some("more"));
    f.marked(&[]);
    f.import.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.liked(), ["Song 4", "Song 1", "Song 2", "Song 3"]);
}

#[tokio::test]
async fn imported_playlists_alone_are_updatable() {
    let f = Fixture::new();
    f.imported().await;
    cancel_a_re_import(&f);
    f.library.execute_for_test("DELETE FROM soundcloud_likes");
    assert!(f.import.status().updatable);
    f.likes(&[1, 2, 3], None);
    f.marked(&[(8, "Eight", 1), (9, "Nine", 1)]);

    f.import.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.liked(), ["Song 1", "Song 2", "Song 3"]);
}

#[tokio::test]
async fn songs_without_an_import_row_are_updated() {
    let f = Fixture::new();
    f.imported().await;
    f.library.execute_for_test("DELETE FROM soundcloud_import");
    assert!(f.import.status().updatable);
    f.likes(&[4, 1, 2, 3], Some("more"));
    f.marked(&[(8, "Eight", 1), (9, "Nine", 1)]);

    f.import.update().await;

    assert_eq!(f.state(), ImportState::Done);
    assert_eq!(f.liked(), ["Song 4", "Song 1", "Song 2", "Song 3"]);
    let import = f.library.soundcloud_import().unwrap().unwrap();
    assert!(import.finished && import.liked_done);
    assert_eq!((import.run, import.user_id), (1, 42));
}

#[tokio::test]
async fn songs_without_an_import_row_are_not_updated_from_another_account() {
    let f = Fixture::new();
    f.imported().await;
    f.library.execute_for_test("DELETE FROM soundcloud_import");
    f.likes(&[70, 71], None);

    f.import.update().await;

    f.stopped("another account");
    assert_eq!(f.liked(), ["Song 1", "Song 2", "Song 3"]);
}

#[tokio::test]
async fn a_first_import_cancelled_with_nothing_read_is_not_updatable() {
    let f = Fixture::new();
    cancel_a_re_import(&f);
    assert!(!f.import.status().updatable);

    f.import.update().await;

    f.stopped("import first");
    assert_eq!(f.transport.sent(), 0);
}

/// More pages of likes than an unverified update may read, none of them known,
/// and the playlists a full read would go on to.
fn foreign_likes(f: &Fixture) {
    for page in 0..7_u64 {
        let next = format!("page{page}");
        f.likes(&[70 + page], (page < 6).then_some(next.as_str()));
    }
    f.marked(&[(90, "Theirs", 1)]);
    f.playlist(90, 70, &[]);
}

fn refused_within_the_budget(f: &Fixture, sent: usize, playlists: usize) {
    f.stopped("another account");
    assert_eq!(f.since(sent), [LIKES; 5]);
    assert_eq!(f.liked(), ["Song 1", "Song 2", "Song 3"]);
    assert_eq!(f.library.playlists().unwrap().len(), playlists);
}

#[tokio::test]
async fn another_accounts_cancelled_re_import_does_not_vouch_for_it() {
    let f = Fixture::new();
    f.imported().await;
    let playlists = f.library.playlists().unwrap().len();
    // The finished import was account 7's; 42 starts its own and gives it up.
    let first = SoundcloudImport {
        user_id: 7,
        ..f.library.soundcloud_import().unwrap().unwrap()
    };
    f.library.store_soundcloud_likes(&[], &first).unwrap();
    cancel_a_re_import(&f);
    let import = f.library.soundcloud_import().unwrap().unwrap();
    assert_eq!((import.run, import.user_id), (2, 42));
    let sent = f.transport.sent();
    foreign_likes(&f);

    f.import.update().await;

    refused_within_the_budget(&f, sent, playlists);
}

#[tokio::test]
async fn songs_without_an_import_row_tell_another_account_within_a_few_pages() {
    let f = Fixture::new();
    f.imported().await;
    let playlists = f.library.playlists().unwrap().len();
    f.library.execute_for_test("DELETE FROM soundcloud_import");
    let sent = f.transport.sent();
    foreign_likes(&f);

    f.import.update().await;

    refused_within_the_budget(&f, sent, playlists);
}
