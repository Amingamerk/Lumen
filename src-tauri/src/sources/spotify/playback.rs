//! The separate free account Spotify songs play and are searched on (ADR 0004):
//! its own Credential Manager entries and its own WebView2 profile folder.
//! Nothing here reads the import's session, and the import reads nothing here.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use std::{fs, io};

use serde::Serialize;
use uuid::Uuid;

use super::Session;
use super::search::Login;
use super::web_player::Paused;
use crate::secrets::{SecretError, SecretStore};

/// The Credential Manager name the playback account's cookie is stored under.
pub const PLAYBACK_CREDENTIAL_SERVICE: &str = "lumen-spotify-playback";
/// The name a `--list` run uses instead.
pub const PLAYBACK_LIST_CREDENTIAL_SERVICE: &str = "lumen-spotify-playback-list";
/// The playback account's WebView2 profile, in the app's local data folder.
pub const PLAYBACK_PROFILE: &str = "spotify-playback-profile";
/// The profile of a `--list` run.
pub const PLAYBACK_LIST_PROFILE: &str = "spotify-playback-profile-list";
/// The entry under the credential name.
const KEY: &str = "sp_dc";
/// The device id search sends with the cookie, for as long as that is kept.
const DEVICE_KEY: &str = "device_id";
/// The only page whose looks count.
const PLAYER_ORIGIN: &str = "https://open.spotify.com";
/// How long the signed-in player must have been up before it is judged: it
/// does not draw all of itself at once.
const SETTLE: Duration = Duration::from_secs(6);
/// How long a signed-in player may go without an upgrade button before the
/// account counts as Premium.
const NO_BUTTON: Duration = Duration::from_secs(15);
/// WebView2 holds its profile for a moment after the last window has gone.
const REMOVE_TRIES: u32 = 30;
const REMOVE_PAUSE: Duration = Duration::from_millis(500);

// Fixed texts: they reach the UI.
const SAVE_FAILED: &str = "Lumen could not save the Spotify playback sign-in.";
const LEFT_BEHIND: &str = "Lumen could not delete the Spotify playback profile folder. It tries \
                           again the next time it starts.";

/// What the login window's page shows, read in one script so the values belong
/// to the origin beside them.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerPage {
    pub origin: String,
    /// The document has finished loading.
    pub ready: bool,
    pub login_button: bool,
    /// The signed-in web player's own parts are up.
    pub player: bool,
    /// Only an account without Premium is offered an upgrade.
    pub upgrade_button: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AccountCheck {
    /// Look again later.
    NotYet,
    /// A signed-in account that looks free: its session may be saved.
    Free,
    /// A signed-in account that is offered no upgrade: nothing is saved.
    NoUpgradeButton,
}

/// Judges the account from the looks at one login window.
#[derive(Debug, Default)]
pub struct FreeCheck {
    /// Since when every look has found the signed-in player.
    since: Option<Instant>,
}

impl FreeCheck {
    /// `page` is `None` when the page could not be read.
    pub fn look(&mut self, page: Option<&PlayerPage>, now: Instant) -> AccountCheck {
        let signed_in = page.filter(|page| {
            page.origin == PLAYER_ORIGIN
                && page.ready
                && !page.login_button
                && (page.player || page.upgrade_button)
        });
        let Some(page) = signed_in else {
            self.since = None;
            return AccountCheck::NotYet;
        };
        let up = now.saturating_duration_since(*self.since.get_or_insert(now));
        if page.upgrade_button && up >= SETTLE {
            AccountCheck::Free
        } else if !page.upgrade_button && up >= NO_BUTTON {
            AccountCheck::NoUpgradeButton
        } else {
            AccountCheck::NotYet
        }
    }
}

/// Where the playback account stands. The wire shape is mirrored in
/// `src/lib/ipc.ts`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackStatus {
    /// Rises with every change, so an older one can be dropped.
    pub revision: u64,
    pub connected: bool,
    /// Why the latest login came to nothing, if there is something to say.
    pub problem: Option<&'static str>,
    /// Why no song can start for now.
    pub paused: Option<Paused>,
}

/// One use of the login window. A later login or a disconnect ends it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlaybackAttempt(u64);

/// Fixed texts only: they reach the UI.
#[derive(Debug, PartialEq, thiserror::Error)]
pub enum PlaybackError {
    #[error(transparent)]
    Secret(#[from] SecretError),
    #[error("Lumen could not delete the Spotify playback profile folder")]
    ProfileInUse,
}

struct Inner {
    attempt: u64,
    revision: u64,
    problem: Option<&'static str>,
    paused: Option<Paused>,
}

/// The playback account. The caller makes one of the `async` calls at a time,
/// and has closed the login window before one that deletes the profile.
pub struct PlaybackAccount<S> {
    store: S,
    profile: PathBuf,
    remove_pause: Duration,
    inner: Mutex<Inner>,
    announce: Box<dyn Fn(PlaybackStatus) + Send + Sync>,
}

impl<S: SecretStore> PlaybackAccount<S> {
    pub fn new(
        store: S,
        profile: PathBuf,
        announce: impl Fn(PlaybackStatus) + Send + Sync + 'static,
    ) -> Self {
        Self {
            store,
            profile,
            remove_pause: REMOVE_PAUSE,
            inner: Mutex::new(Inner {
                attempt: 0,
                revision: 0,
                problem: None,
                paused: None,
            }),
            announce: Box::new(announce),
        }
    }

    /// The login window's WebView2 data folder.
    pub fn profile(&self) -> &PathBuf {
        &self.profile
    }

    /// Connected takes both: the stored cookie and the profile it signed in.
    pub fn status(&self) -> PlaybackStatus {
        self.view(&self.lock())
    }

    /// Takes what the safety gate says of playback. Whether that was news.
    pub fn set_paused(&self, paused: Option<Paused>) -> bool {
        let mut inner = self.lock();
        if inner.paused == paused {
            return false;
        }
        inner.paused = paused;
        let problem = inner.problem;
        self.change(&mut inner, problem);
        true
    }

    pub fn is_current(&self, attempt: PlaybackAttempt) -> bool {
        attempt.0 == self.lock().attempt
    }

    /// Rises with every login and disconnect.
    pub fn generation(&self) -> u64 {
        self.lock().attempt
    }

    /// The sign-in a search goes out with, from a browser that says this about
    /// itself: the app's own, the same WebView2 build the web player runs in.
    /// `None` while no account is connected, or if what a request must carry
    /// cannot be had.
    pub fn search_login(&self, user_agent: &str, languages: &[String]) -> Option<Login> {
        // Held throughout, so no disconnect comes between the reads.
        let inner = self.lock();
        if !self.view(&inner).connected {
            return None;
        }
        let sp_dc = String::from_utf8(self.store.get(KEY).ok()??).ok()?;
        let kept = self.store.get(DEVICE_KEY).ok()?;
        let device_id = match kept.and_then(|id| String::from_utf8(id).ok()) {
            Some(id) => id,
            None => {
                let id = Uuid::new_v4().simple().to_string();
                // One that cannot be kept would be a new device every run.
                self.store.set(DEVICE_KEY, id.as_bytes()).ok()?;
                id
            }
        };
        Some(Login {
            generation: inner.attempt,
            session: Session::playback(sp_dc, device_id, user_agent, languages)?,
        })
    }

    /// Starts a login on an empty profile: what an earlier one left behind must
    /// not pass for the new one.
    pub async fn begin_login(&self) -> Result<PlaybackAttempt, PlaybackError> {
        let attempt = {
            let mut inner = self.lock();
            inner.attempt += 1;
            self.forget()?;
            self.change(&mut inner, None);
            PlaybackAttempt(inner.attempt)
        };
        self.remove_profile().await?;
        Ok(attempt)
    }

    /// Stores the cookie of an account that passed the check. False when the
    /// attempt is no longer the current one.
    pub fn complete_login(
        &self,
        attempt: PlaybackAttempt,
        sp_dc: &str,
    ) -> Result<bool, PlaybackError> {
        let mut inner = self.lock();
        if attempt.0 != inner.attempt {
            return Ok(false);
        }
        self.store.set(KEY, sp_dc.as_bytes())?;
        // Used up only now, so a failure above can still be reported.
        inner.attempt += 1;
        self.change(&mut inner, None);
        Ok(true)
    }

    /// Ends a login that saves nothing, and deletes its profile. Does nothing
    /// when the attempt is no longer the current one.
    pub async fn abandon(&self, attempt: PlaybackAttempt, problem: Option<&'static str>) {
        {
            let mut inner = self.lock();
            if attempt.0 != inner.attempt {
                return;
            }
            inner.attempt += 1;
            self.change(&mut inner, problem);
        }
        let removed = self.remove_profile().await;
        // A reason already given matters more: the next run clears up either way.
        if removed.is_err() && problem.is_none() {
            self.change(&mut self.lock(), Some(LEFT_BEHIND));
        }
    }

    /// Ends a login whose cookie could not be stored.
    pub async fn save_failed(&self, attempt: PlaybackAttempt) {
        self.abandon(attempt, Some(SAVE_FAILED)).await;
    }

    /// Deletes the credential and the profile folder, and ends an open login.
    pub async fn disconnect(&self) -> Result<(), PlaybackError> {
        {
            let mut inner = self.lock();
            inner.attempt += 1;
            let deleted = self.forget();
            self.change(&mut inner, None);
            // The profile stays while the cookie does, so the row still says
            // connected and offers Disconnect again.
            deleted?;
        }
        self.remove_profile().await
    }

    /// Deletes the profile an earlier run left without a saved login. Does
    /// nothing once this run has begun a login.
    pub async fn remove_leftovers(&self) {
        let unused = {
            let inner = self.lock();
            // A store that cannot be read says nothing: the profile stays.
            inner.attempt == 0 && matches!(self.store.get(KEY), Ok(None))
        };
        if unused && self.remove_profile().await.is_err() {
            self.change(&mut self.lock(), Some(LEFT_BEHIND));
        }
    }

    /// Deletes what is kept of the sign-in. Only the cookie counts: a device id
    /// left behind is no secret.
    fn forget(&self) -> Result<(), SecretError> {
        self.store.delete(KEY)?;
        let _ = self.store.delete(DEVICE_KEY);
        Ok(())
    }

    /// Deletes the profile folder, waiting while WebView2 lets go of it.
    async fn remove_profile(&self) -> Result<(), PlaybackError> {
        for left in (0..REMOVE_TRIES).rev() {
            let folder = self.profile.clone();
            // A web player's cache takes a while to delete.
            let removed = tokio::task::spawn_blocking(move || fs::remove_dir_all(folder)).await;
            match removed {
                Ok(Ok(())) => return Ok(()),
                Ok(Err(error)) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
                _ if left > 0 => tokio::time::sleep(self.remove_pause).await,
                _ => {}
            }
        }
        Err(PlaybackError::ProfileInUse)
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn view(&self, inner: &Inner) -> PlaybackStatus {
        let stored = matches!(self.store.get(KEY), Ok(Some(cookie)) if !cookie.is_empty());
        PlaybackStatus {
            revision: inner.revision,
            connected: stored && self.profile.is_dir(),
            problem: inner.problem,
            paused: inner.paused,
        }
    }

    /// Takes on the new reason and tells the UI. Under the lock, so statuses go
    /// out in the order of their revisions.
    fn change(&self, inner: &mut Inner, problem: Option<&'static str>) {
        inner.revision += 1;
        inner.problem = problem;
        (self.announce)(self.view(inner));
    }
}

#[cfg(test)]
mod tests {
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
        *fixture.secrets.fail_set_of.lock().unwrap() =
            Some("sp_dc.lumen-spotify-playback".to_owned());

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
}
