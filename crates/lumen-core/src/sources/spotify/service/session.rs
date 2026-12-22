//! The stored sign-in: the login that captures it, what an earlier run left
//! of it, and when it is marked expired or forgotten.

use super::{
    GOES_ON_AFTER_LAUNCH, ImportError, ImportState, LoginAttempt, Spotify, unreadable,
    unreadable_session,
};
use crate::library::{LibraryError, SpotifyImport};
use crate::secrets::{SecretError, SecretStore};
use crate::sources::import::UpdateRun;
use crate::sources::spotify::Session;
use crate::sources::youtube::{GateClock, GateView, Transport};

impl<S: SecretStore, T: Transport, C: GateClock + Clone> Spotify<S, T, C> {
    /// Whether going on needs a new login. Not while the library cannot say:
    /// a run then tells why.
    pub fn needs_login(&self) -> bool {
        match self.pending() {
            Ok(Some(_)) => matches!(self.session(), Ok(None)),
            Ok(None) => true,
            Err(_) => false,
        }
    }

    /// Starts a login. An earlier one still open can no longer finish.
    pub fn begin_login(&self) -> LoginAttempt {
        let mut inner = self.lock();
        inner.attempt += 1;
        inner.pull_target = None;
        LoginAttempt(inner.attempt)
    }

    /// Like [`Self::begin_update_login`], for a sign-in that is to be followed by
    /// a pull of the playlist `local`, which [`Self::take_pull_target`] gives.
    pub fn begin_pull_login(&self, local: &str) -> LoginAttempt {
        let attempt = self.begin_update_login();
        self.lock().pull_target = Some(local.to_owned());
        attempt
    }

    /// Makes the login that is open the one for a pull of `local`.
    pub fn retarget_pull_login(&self, local: &str) {
        let mut inner = self.lock();
        inner.update_attempt = Some(inner.attempt);
        inner.pull_target = Some(local.to_owned());
    }

    /// The playlist to pull now that the login is complete, once.
    pub fn take_pull_target(&self) -> Option<String> {
        self.lock().pull_target.take()
    }

    /// Like [`Self::begin_login`], for a sign-in an update asked for.
    pub fn begin_update_login(&self) -> LoginAttempt {
        let attempt = self.begin_login();
        self.lock().update_attempt = Some(attempt.0);
        attempt
    }

    /// Makes the login that is open the one for an update, or for an import:
    /// the latest request says which.
    pub fn retarget_login(&self, update: bool) {
        let mut inner = self.lock();
        inner.update_attempt = update.then_some(inner.attempt);
        inner.pull_target = None;
    }

    /// Whether an update is to run or running.
    pub fn updating(&self) -> bool {
        self.lock().updating
    }

    /// Whether an update needs a new login.
    pub fn needs_login_to_update(&self) -> bool {
        matches!(self.session(), Ok(None))
    }

    /// Stores the captured session and the import it is for. A login after one
    /// expired in a lookup is for the lookups alone: it starts no import. False
    /// when the attempt is no longer the current one.
    pub fn complete_login(
        &self,
        attempt: LoginAttempt,
        session: &Session,
    ) -> Result<bool, ImportError> {
        let mut inner = self.lock();
        if attempt.0 != inner.attempt {
            return Ok(false);
        }
        let for_update = inner.update_attempt == Some(attempt.0);
        let for_lookups = self.stored()?.is_some_and(|session| session.expired)
            && matches!(self.pending(), Ok(None))
            && matches!(self.library.spotify_lookups_pending(), Ok(true));
        self.save(session)?;
        let state = if for_update {
            inner.update = UpdateRun::new(true);
            ImportState::Importing
        } else if for_lookups {
            ImportState::Done
        } else {
            if let Err(error) = self.library.begin_spotify_import() {
                // No work is pending, so no session stays.
                self.forget();
                return Err(error.into());
            }
            inner.update = UpdateRun::default();
            ImportState::Importing
        };
        // Used up only now, so a failure above can still be reported.
        inner.updating = for_update;
        inner.attempt += 1;
        inner.generation += 1;
        self.change(&mut inner, state);
        Ok(true)
    }

    /// Says why the login of `attempt` gave no session, if it is still the
    /// current one, and tells whether it was.
    pub fn fail_login(&self, attempt: LoginAttempt, message: &str) -> bool {
        let mut inner = self.lock();
        let current = attempt.0 == inner.attempt;
        if current {
            if inner.update_attempt == Some(attempt.0) {
                inner.update = UpdateRun::new(true);
            }
            // The pull this sign-in was for is not coming.
            inner.pull_target = None;
            let message = message.to_owned();
            self.change(&mut inner, ImportState::Stopped { message });
        }
        current
    }

    /// Takes up what an earlier run of the app left, and says whether there is
    /// import work to run: [`Self::resume_at_launch`] runs it, and the state
    /// says what it waits for. A session with no work left is forgotten.
    pub fn restore(&self) -> bool {
        let mut inner = self.lock();
        match self.pending() {
            Ok(Some(_)) => {}
            Ok(None) => {
                match self.library.spotify_lookups_pending() {
                    Ok(false) => match self.stored() {
                        Ok(_) => self.forget(),
                        // The next start tries again.
                        Err(error) => tracing::warn!("could not read the Spotify session: {error}"),
                    },
                    // Matching still needs it, or a new one.
                    Ok(true) => {
                        if matches!(self.stored(), Ok(Some(session)) if session.expired) {
                            self.change(&mut inner, ImportState::Expired);
                        }
                    }
                    Err(error) => self.change(&mut inner, unreadable(&error)),
                }
                return false;
            }
            // There may be work left, so the session stays.
            Err(error) => {
                self.change(&mut inner, unreadable(&error));
                return false;
            }
        }
        let (state, usable) = match self.session() {
            Ok(Some(_)) => match self.gate.view() {
                GateView::Ready => {
                    let message = GOES_ON_AFTER_LAUNCH.to_owned();
                    (ImportState::Stopped { message }, true)
                }
                GateView::CoolingDown { until_ms } => (ImportState::CoolingDown { until_ms }, true),
                // Only the user goes on.
                GateView::Paused { .. } => (ImportState::Paused, false),
            },
            Ok(None) => (ImportState::Expired, false),
            Err(error) => (unreadable_session(&error), false),
        };
        self.change(&mut inner, state);
        usable
    }

    /// Whether a sign-in is stored, expired or not.
    pub fn signed_in(&self) -> bool {
        // One that cannot be read now is still there.
        !matches!(self.stored(), Ok(None))
    }

    /// Forgets a sign-in that nothing is left to use for, and says so. Not one
    /// an update is about to use, or using.
    pub fn release_unused(&self) {
        let mut inner = self.lock();
        if !inner.updating && self.release() {
            let state = inner.state.clone();
            self.change(&mut inner, state);
        }
    }

    /// Marks the session expired. Its cookie goes: it is never sent again.
    pub(super) fn expire(&self, generation: u64, session: Session) {
        let mut inner = self.lock();
        if inner.generation != generation {
            return;
        }
        if self.save(&session.into_expired()).is_err() {
            self.forget();
        }
        self.change(&mut inner, ImportState::Expired);
    }

    /// The unfinished import, if there is one.
    pub(super) fn pending(&self) -> Result<Option<SpotifyImport>, LibraryError> {
        let import = self.library.spotify_import()?;
        Ok(import.filter(|import| !import.finished))
    }

    /// The stored session, if it can still be sent.
    pub(super) fn session(&self) -> Result<Option<Session>, SecretError> {
        Ok(self.stored()?.filter(|session| !session.expired))
    }

    /// The stored session, expired or not. Only `Ok(None)` means signed out:
    /// an error says nothing about whether there is one.
    pub(super) fn stored(&self) -> Result<Option<Session>, SecretError> {
        let Some(secret) = self.secrets.load()? else {
            return Ok(None);
        };
        // The serde error is dropped on purpose: it can quote the cookie.
        Ok(serde_json::from_slice(&secret).ok())
    }

    /// Forgets the session if nothing is left to use it for: no page to read and
    /// no song to look up. While the library cannot say, it stays. True when
    /// there was one to forget.
    pub(super) fn release(&self) -> bool {
        let unused = matches!(self.pending(), Ok(None))
            && matches!(self.library.spotify_lookups_pending(), Ok(false));
        if !unused {
            return false;
        }
        // What cannot be read now may be a good session a moment later.
        let Ok(stored) = self.stored() else {
            return false;
        };
        // Also what cannot be read as a session any more.
        self.forget();
        stored.is_some()
    }

    pub(super) fn save(&self, session: &Session) -> Result<(), SecretError> {
        let secret = serde_json::to_vec(session).map_err(|_| SecretError::Store)?;
        self.secrets.save(&secret)
    }

    /// Removes the session. The next start tries again if this fails.
    pub(super) fn forget(&self) {
        if let Err(error) = self.secrets.clear() {
            tracing::warn!("could not forget the Spotify session: {error}");
        }
    }
}
