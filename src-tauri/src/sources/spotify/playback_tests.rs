use std::fs::OpenOptions;
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Arc;

use serde_json::json;

use super::super::search::Login;
use super::*;
use crate::library::testing::library_at;
use crate::secrets::fake::MemoryStore;
use crate::sources::spotify::session::fake::session;
use crate::sources::spotify::{CREDENTIAL_SERVICE, LIST_CREDENTIAL_SERVICE, Spotify};
use crate::sources::youtube::testing::{FakeClock, FakeTransport, TempDir};

const COOKIE: &str = "fake-playback-sp-dc";
const IMPORT_COOKIE: &str = "fake-import-sp-dc";
const PREMIUM: &str = "That account looks like Premium.";

/// A Credential Manager shared by several credential names, as the real one
/// is.
#[derive(Clone)]
struct Named {
    service: &'static str,
    all: MemoryStore,
}

impl SecretStore for Named {
    fn get(&self, key: &str) -> Result<Option<Vec<u8>>, SecretError> {
        self.all.get(&format!("{key}.{}", self.service))
    }

    fn set(&self, key: &str, value: &[u8]) -> Result<(), SecretError> {
        self.all.set(&format!("{key}.{}", self.service), value)
    }

    fn delete(&self, key: &str) -> Result<(), SecretError> {
        self.all.delete(&format!("{key}.{}", self.service))
    }
}

type Heard = Arc<Mutex<Vec<PlaybackStatus>>>;

struct Fixture {
    dir: TempDir,
    secrets: MemoryStore,
    heard: Heard,
    account: PlaybackAccount<Named>,
}

fn account(dir: &TempDir, secrets: &MemoryStore, heard: &Heard) -> PlaybackAccount<Named> {
    let sink = Arc::clone(heard);
    let store = Named {
        service: PLAYBACK_CREDENTIAL_SERVICE,
        all: secrets.clone(),
    };
    let mut account =
        PlaybackAccount::new(store, dir.path().join(PLAYBACK_PROFILE), move |status| {
            sink.lock().unwrap().push(status)
        });
    account.remove_pause = Duration::from_millis(20);
    account
}

fn fixture() -> Fixture {
    let dir = TempDir::new();
    let secrets = MemoryStore::default();
    let heard = Heard::default();
    let account = account(&dir, &secrets, &heard);
    Fixture {
        dir,
        secrets,
        heard,
        account,
    }
}

/// What WebView2 does when the login window opens on a profile.
fn write_profile(folder: &Path) {
    fs::create_dir_all(folder.join("EBWebView")).unwrap();
    fs::write(folder.join("EBWebView").join("Cookies"), "cookies").unwrap();
}

impl Fixture {
    async fn connect(&self) {
        let attempt = self.account.begin_login().await.unwrap();
        write_profile(self.account.profile());
        assert!(self.account.complete_login(attempt, COOKIE).unwrap());
    }

    fn last(&self) -> PlaybackStatus {
        self.heard
            .lock()
            .unwrap()
            .last()
            .cloned()
            .expect("a status")
    }
}

fn page(change: impl FnOnce(&mut PlayerPage)) -> PlayerPage {
    let mut page = PlayerPage {
        origin: "https://open.spotify.com".to_owned(),
        ready: true,
        login_button: false,
        player: true,
        upgrade_button: true,
    };
    change(&mut page);
    page
}

/// The verdicts of one look a second for `seconds` seconds.
fn watched(page: &PlayerPage, seconds: u64) -> Vec<AccountCheck> {
    let start = Instant::now();
    let mut check = FreeCheck::default();
    (0..=seconds)
        .map(|second| check.look(Some(page), start + Duration::from_secs(second)))
        .collect()
}

#[test]
fn the_playback_account_has_a_credential_and_a_profile_of_its_own() {
    let credentials = [
        CREDENTIAL_SERVICE,
        LIST_CREDENTIAL_SERVICE,
        PLAYBACK_CREDENTIAL_SERVICE,
        PLAYBACK_LIST_CREDENTIAL_SERVICE,
    ];
    for (at, name) in credentials.iter().enumerate() {
        assert!(!credentials[at + 1..].contains(name), "{name}");
    }
    assert_eq!(PLAYBACK_CREDENTIAL_SERVICE, "lumen-spotify-playback");
    // The import logs in InPrivate on the app's default profile.
    assert_ne!(PLAYBACK_PROFILE, "EBWebView");
    assert_ne!(PLAYBACK_LIST_PROFILE, "EBWebView");
    assert_ne!(PLAYBACK_PROFILE, PLAYBACK_LIST_PROFILE);
}

#[tokio::test]
async fn neither_spotify_account_touches_the_other() {
    let fixture = fixture();
    let library = Arc::new(library_at(&fixture.dir.path().join("lumen.db")).0);
    let import_store = Named {
        service: CREDENTIAL_SERVICE,
        all: fixture.secrets.clone(),
    };
    let import = Spotify::new(
        import_store,
        FakeTransport::default(),
        FakeClock::at(1_700_000_000_000),
        library,
        fixture.dir.path().join("spotify-gate.json"),
        |_| {},
    );
    let default_profile = fixture.dir.path().join("EBWebView");
    write_profile(&default_profile);
    let entries = |name: &str| {
        let all = fixture.secrets.entries.lock().unwrap().clone();
        all.into_iter()
            .filter(|(key, _)| key.ends_with(&format!(".{name}")))
            .collect::<Vec<_>>()
    };
    let log_in_to_import = || {
        let attempt = import.begin_login();
        let stored = import.complete_login(attempt, &session(IMPORT_COOKIE));
        assert!(stored.unwrap());
    };

    // Connecting and disconnecting playback leaves the import alone.
    log_in_to_import();
    let imported = entries(CREDENTIAL_SERVICE);
    assert!(!imported.is_empty());
    fixture.connect().await;
    assert_eq!(entries(CREDENTIAL_SERVICE), imported);
    fixture.account.disconnect().await.unwrap();
    assert_eq!(entries(CREDENTIAL_SERVICE), imported);
    assert!(default_profile.join("EBWebView").join("Cookies").exists());

    // And the other way round.
    fixture.connect().await;
    let playing = entries(PLAYBACK_CREDENTIAL_SERVICE);
    import.cancel().unwrap();
    assert!(entries(CREDENTIAL_SERVICE).is_empty());
    assert_eq!(entries(PLAYBACK_CREDENTIAL_SERVICE), playing);
    log_in_to_import();
    assert_eq!(entries(PLAYBACK_CREDENTIAL_SERVICE), playing);
    assert!(fixture.account.status().connected);
    assert!(fixture.account.profile().exists());
}

#[test]
fn a_free_account_passes_once_its_player_has_settled() {
    let verdicts = watched(&page(|_| {}), 6);

    assert_eq!(verdicts[..6], [AccountCheck::NotYet; 6]);
    assert_eq!(verdicts[6], AccountCheck::Free);
}

#[test]
fn a_signed_in_player_without_an_upgrade_button_is_refused_after_a_wait() {
    let verdicts = watched(&page(|page| page.upgrade_button = false), 15);

    assert_eq!(verdicts[..15], [AccountCheck::NotYet; 15]);
    assert_eq!(verdicts[15], AccountCheck::NoUpgradeButton);
}

#[test]
fn a_late_upgrade_button_still_counts() {
    let start = Instant::now();
    let at = |second| start + Duration::from_secs(second);
    let without = page(|page| page.upgrade_button = false);
    let mut check = FreeCheck::default();

    assert_eq!(check.look(Some(&without), at(0)), AccountCheck::NotYet);
    assert_eq!(check.look(Some(&without), at(10)), AccountCheck::NotYet);
    assert_eq!(check.look(Some(&page(|_| {})), at(11)), AccountCheck::Free);
}

#[test]
fn nothing_but_the_loaded_signed_in_player_is_judged() {
    let others = [
        page(|page| page.origin = "https://accounts.spotify.com".to_owned()),
        page(|page| page.origin = "https://open.spotify.com.example.org".to_owned()),
        page(|page| page.ready = false),
        page(|page| page.login_button = true),
        page(|page| {
            page.player = false;
            page.upgrade_button = false;
        }),
    ];
    for other in others {
        assert_eq!(watched(&other, 60), [AccountCheck::NotYet; 61], "{other:?}");
    }
}

#[test]
fn an_interrupted_player_starts_its_wait_again() {
    let start = Instant::now();
    let at = |second| start + Duration::from_secs(second);
    let loaded = page(|page| page.upgrade_button = false);
    let signed_out = page(|page| page.login_button = true);
    for interruption in [None, Some(&signed_out)] {
        let mut check = FreeCheck::default();
        check.look(Some(&loaded), at(0));
        check.look(interruption, at(10));

        assert_eq!(check.look(Some(&loaded), at(20)), AccountCheck::NotYet);
        assert_eq!(check.look(Some(&loaded), at(34)), AccountCheck::NotYet);
        assert_eq!(
            check.look(Some(&loaded), at(35)),
            AccountCheck::NoUpgradeButton
        );
    }
}

#[tokio::test]
async fn a_page_without_an_upgrade_button_is_refused_and_nothing_is_saved() {
    let fixture = fixture();
    let attempt = fixture.account.begin_login().await.unwrap();
    write_profile(fixture.account.profile());
    let verdicts = watched(&page(|page| page.upgrade_button = false), 60);
    assert!(!verdicts.contains(&AccountCheck::Free));
    assert!(verdicts.contains(&AccountCheck::NoUpgradeButton));

    fixture.account.abandon(attempt, Some(PREMIUM)).await;

    assert!(fixture.secrets.keys().is_empty());
    assert!(!fixture.account.profile().exists());
    assert!(!fixture.last().connected);
    assert_eq!(fixture.last().problem, Some(PREMIUM));
    // The refused attempt is over.
    assert!(!fixture.account.complete_login(attempt, COOKIE).unwrap());
    assert!(fixture.secrets.keys().is_empty());
}

#[tokio::test]
async fn a_completed_login_is_stored_under_the_playback_name_and_announced() {
    let fixture = fixture();
    assert!(!fixture.account.status().connected);

    fixture.connect().await;

    assert_eq!(fixture.secrets.keys(), ["sp_dc.lumen-spotify-playback"]);
    assert!(fixture.last().connected);
    assert_eq!(fixture.last().problem, None);
    assert_eq!(fixture.account.status(), fixture.last());
    // The next run finds it.
    let again = account(&fixture.dir, &fixture.secrets, &fixture.heard);
    again.remove_leftovers().await;
    assert!(again.status().connected);
    assert!(again.profile().exists());
}

#[tokio::test]
async fn disconnecting_removes_the_credential_and_the_profile_folder() {
    let fixture = fixture();
    fixture.connect().await;

    fixture.account.disconnect().await.unwrap();

    assert!(fixture.secrets.keys().is_empty());
    assert!(!fixture.account.profile().exists());
    assert!(!fixture.last().connected);
    // Disconnecting nothing is fine too.
    fixture.account.disconnect().await.unwrap();
}

#[tokio::test]
async fn a_new_login_starts_from_an_empty_profile_and_no_credential() {
    let fixture = fixture();
    write_profile(fixture.account.profile());
    // Left by something else, such as the spike.
    fixture
        .secrets
        .set("sp_dc.lumen-spotify-playback", b"old")
        .unwrap();
    // A credential without a profile is no login.
    fs::remove_dir_all(fixture.account.profile()).unwrap();
    assert!(!fixture.account.status().connected);
    write_profile(fixture.account.profile());

    let attempt = fixture.account.begin_login().await.unwrap();

    assert!(fixture.account.is_current(attempt));
    assert!(!fixture.account.profile().exists());
    assert!(fixture.secrets.keys().is_empty());
    write_profile(fixture.account.profile());
    assert!(!fixture.account.status().connected);
}

#[tokio::test]
async fn a_replaced_or_cancelled_attempt_changes_nothing() {
    let fixture = fixture();
    let first = fixture.account.begin_login().await.unwrap();
    let second = fixture.account.begin_login().await.unwrap();
    write_profile(fixture.account.profile());

    assert!(!fixture.account.is_current(first));
    assert!(!fixture.account.complete_login(first, COOKIE).unwrap());
    fixture.account.abandon(first, Some(PREMIUM)).await;
    assert!(fixture.account.profile().exists());
    assert_eq!(fixture.account.status().problem, None);

    fixture.account.disconnect().await.unwrap();
    assert!(!fixture.account.complete_login(second, COOKIE).unwrap());
    assert!(fixture.secrets.keys().is_empty());
}

#[tokio::test]
async fn a_login_that_cannot_be_saved_leaves_nothing_behind() {
    let fixture = fixture();
    let attempt = fixture.account.begin_login().await.unwrap();
    write_profile(fixture.account.profile());
    *fixture.secrets.fail_set_of.lock().unwrap() = Some("sp_dc.lumen-spotify-playback".to_owned());

    let stored = fixture.account.complete_login(attempt, COOKIE);

    assert_eq!(stored, Err(PlaybackError::Secret(SecretError::Store)));
    fixture.account.save_failed(attempt).await;
    assert!(!fixture.account.profile().exists());
    assert_eq!(fixture.last().problem, Some(SAVE_FAILED));
    assert!(!fixture.last().connected);
}

#[tokio::test]
async fn a_failed_credential_delete_keeps_the_account_connected_to_try_again() {
    let fixture = fixture();
    fixture.connect().await;
    *fixture.secrets.changes_left.lock().unwrap() = Some(0);

    let disconnected = fixture.account.disconnect().await;

    assert_eq!(disconnected, Err(PlaybackError::Secret(SecretError::Store)));
    assert!(fixture.last().connected);
    assert!(fixture.account.profile().exists());
}

/// Holds a file so that Windows refuses to delete it.
fn hold(folder: &Path) -> fs::File {
    OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(folder.join("EBWebView").join("Cookies"))
        .unwrap()
}

#[tokio::test]
async fn a_profile_still_in_use_is_deleted_once_it_is_let_go() {
    let mut fixture = fixture();
    fixture.account.remove_pause = Duration::from_millis(100);
    fixture.connect().await;
    let held = hold(fixture.account.profile());
    let release = tokio::task::spawn_blocking(move || {
        std::thread::sleep(Duration::from_millis(300));
        drop(held);
    });

    fixture.account.disconnect().await.unwrap();

    release.await.unwrap();
    assert!(!fixture.account.profile().exists());
}

#[tokio::test]
async fn a_profile_that_stays_in_use_is_reported_and_removed_by_the_next_run() {
    let mut fixture = fixture();
    fixture.account.remove_pause = Duration::from_millis(1);
    fixture.connect().await;
    let held = hold(fixture.account.profile());

    let disconnected = fixture.account.disconnect().await;

    assert_eq!(disconnected, Err(PlaybackError::ProfileInUse));
    assert!(fixture.secrets.keys().is_empty());
    assert!(!fixture.last().connected);
    let attempt = fixture.account.begin_login().await;
    assert_eq!(attempt, Err(PlaybackError::ProfileInUse));
    drop(held);

    let again = account(&fixture.dir, &fixture.secrets, &fixture.heard);
    again.remove_leftovers().await;
    assert!(!again.profile().exists());
}

#[tokio::test]
async fn a_cancelled_login_that_leaves_its_profile_says_so() {
    let mut fixture = fixture();
    fixture.account.remove_pause = Duration::from_millis(1);
    let attempt = fixture.account.begin_login().await.unwrap();
    write_profile(fixture.account.profile());
    let _held = hold(fixture.account.profile());

    fixture.account.abandon(attempt, None).await;

    assert_eq!(fixture.last().problem, Some(LEFT_BEHIND));
}

#[tokio::test]
async fn leftovers_are_left_alone_once_a_login_has_begun() {
    let fixture = fixture();
    fixture.account.begin_login().await.unwrap();
    write_profile(fixture.account.profile());

    fixture.account.remove_leftovers().await;

    assert!(fixture.account.profile().exists());
}

/// Mirrored in `src/lib/ipc.ts`.
#[tokio::test]
async fn the_status_has_the_shape_the_ui_expects_and_holds_no_cookie() {
    let fixture = fixture();
    fixture.connect().await;
    let status = fixture.account.status();

    assert_eq!(
        serde_json::to_value(&status).unwrap(),
        json!({
            "revision": status.revision,
            "connected": true,
            "problem": null,
            "paused": null,
        })
    );
    let said = format!("{:?}", fixture.heard.lock().unwrap());
    assert!(!said.contains(COOKIE), "{said}");
}

fn searching(account: &PlaybackAccount<Named>) -> Option<Login> {
    let languages = ["da-DK".to_owned(), "en".to_owned()];
    account.search_login("Mozilla/5.0 FakeAgent", &languages)
}

#[tokio::test]
async fn search_signs_in_with_the_playback_cookie_and_a_device_id_that_stays() {
    let fixture = fixture();
    assert!(searching(&fixture.account).is_none());
    fixture.connect().await;

    let login = searching(&fixture.account).expect("a connected account");

    assert_eq!(login.session.sp_dc, COOKIE);
    assert_eq!(login.session.user_agent, "Mozilla/5.0 FakeAgent");
    assert_eq!(login.session.accept_language, "da-DK,en;q=0.9");
    assert_eq!(login.session.device_id.len(), 32);
    assert!(!login.session.expired);
    assert_eq!(login.generation, fixture.account.generation());
    // The next run is the same device.
    let again = account(&fixture.dir, &fixture.secrets, &fixture.heard);
    let next = searching(&again).expect("still connected");
    assert_eq!(next.session.device_id, login.session.device_id);
}

#[tokio::test]
async fn another_sign_in_is_another_device_and_generation_and_a_disconnect_forgets_it() {
    let fixture = fixture();
    fixture.connect().await;
    let first = searching(&fixture.account).unwrap();

    fixture.account.disconnect().await.unwrap();

    assert!(searching(&fixture.account).is_none());
    assert!(fixture.secrets.keys().is_empty());
    fixture.connect().await;
    let second = searching(&fixture.account).unwrap();
    assert_ne!(second.generation, first.generation);
    assert_ne!(second.session.device_id, first.session.device_id);
    // A new login drops it too.
    fixture.account.begin_login().await.unwrap();
    assert!(fixture.secrets.keys().is_empty());
}

#[tokio::test]
async fn search_never_uses_the_import_account() {
    let fixture = fixture();
    fixture.connect().await;
    fixture.account.disconnect().await.unwrap();
    fixture
        .secrets
        .set("sp_dc.lumen-spotify", IMPORT_COOKIE.as_bytes())
        .unwrap();
    write_profile(fixture.account.profile());

    assert!(searching(&fixture.account).is_none());
}

#[tokio::test]
async fn search_gets_no_sign_in_it_cannot_send_as_the_same_browser() {
    let fixture = fixture();
    fixture.connect().await;
    // A device id that cannot be kept would be a new device every time.
    *fixture.secrets.fail_set_of.lock().unwrap() =
        Some("device_id.lumen-spotify-playback".to_owned());
    assert!(searching(&fixture.account).is_none());
    *fixture.secrets.fail_set_of.lock().unwrap() = None;
    assert!(
        fixture
            .account
            .search_login(
                "bad
agent",
                &[]
            )
            .is_none()
    );
}

#[tokio::test]
async fn a_pause_of_playback_is_part_of_the_status_and_told_once() {
    let fixture = fixture();
    fixture.connect().await;
    let before = fixture.last().revision;
    let paused = Paused::Until { until_ms: 5_000 };

    assert!(fixture.account.set_paused(Some(paused)));
    assert!(!fixture.account.set_paused(Some(paused)));

    assert_eq!(fixture.last().paused, Some(paused));
    assert_eq!(fixture.last().revision, before + 1);
    assert_eq!(fixture.account.status(), fixture.last());
    assert!(fixture.account.set_paused(None));
    assert_eq!(fixture.last().paused, None);
}
