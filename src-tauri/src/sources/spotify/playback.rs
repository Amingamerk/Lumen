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
#[path = "playback_tests.rs"]
mod tests;
