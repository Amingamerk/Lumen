//! The import of the liked songs and the playlists: one paced pass over the
//! pages through the Spotify gate, stored as it goes, and a session that is
//! forgotten when no work is left: neither a page to read nor a song to look up
//! for matching (`lookup.rs`).

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::Serialize;

use super::web::token_flow::Tokens;
use crate::catalog::SourceKind;
use crate::library::{Library, LibraryError};
use crate::secrets::{ChunkedSecret, SecretError, SecretStore};
use crate::sources::import::{
    BUSY, Mode, NOT_IMPORTED_HERE, PullRefused, UNFINISHED_IMPORT, UpdateRun, pullable,
};
use crate::sources::launch::LAUNCH_WAIT;
use crate::sources::youtube::{Gate, GateClock, GateView, Transport};

mod import;
mod lookup;
mod session;
mod transport;
mod update;

pub use lookup::LookupError;

/// Said when Credential Manager does not answer. That is not the same as being
/// signed out: the session is left where it is.
const UNREADABLE_SESSION: &str = "Lumen could not read the Spotify sign-in";
/// Said when a pull needs a sign-in and there is none.
const SIGN_IN_NEEDED: &str = "Spotify needs a new sign-in";
const COOLING_DOWN: &str = "Spotify asked Lumen to slow down; try again later";
/// Why a run stops at its [`UNATTENDED_COOL_DOWNS`](crate::sources::youtube::UNATTENDED_COOL_DOWNS)th
/// cool-down.
const SLOWED_DOWN: &str = "Spotify asked Lumen to slow down 3 times; try again later";
const LIBRARY_UNREADABLE: &str = "Lumen could not read its library";
/// Said of an unfinished import while the launch's start of it waits.
const GOES_ON_AFTER_LAUNCH: &str = "Lumen goes on with it a minute after it starts";

/// Where the import stands. The wire shape is mirrored in `src/lib/ipc.ts`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ImportState {
    Idle,
    Importing,
    /// Spotify asked Lumen to slow down; the import goes on afterwards.
    CoolingDown {
        until_ms: u64,
    },
    /// The gate is paused: only the user resumes it.
    Paused,
    /// A request failed, or Spotify asked too often to slow down. Nothing is
    /// retried until the user asks, or the app is started again. Also the
    /// unfinished import of a start that still waits out [`LAUNCH_WAIT`].
    Stopped {
        message: String,
    },
    /// Spotify refused the session: only a new login goes on.
    Expired,
    Done,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportStatus {
    /// Rises with every change, so an older one can be dropped.
    pub revision: u64,
    #[serde(flatten)]
    pub state: ImportState,
    /// How many songs the imported list holds.
    pub imported: usize,
    /// How far down Spotify's list the latest import has read.
    pub read: usize,
    /// How many Spotify says its list holds, once it has said.
    pub total: Option<usize>,
    /// How far the playlists have come, once all of them are known.
    pub playlists: Option<PlaylistProgress>,
    /// A sign-in is stored with no import left to use it: matching may still
    /// look songs up with it.
    pub sign_in_kept: bool,
    /// The run shown is an update, not an import.
    pub update: bool,
    /// See [`crate::sources::ImportStatus::updatable`].
    pub updatable: bool,
    /// What the update changed, once it is done.
    pub changes: Option<crate::sources::import::UpdateChanges>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct PlaylistProgress {
    pub done: usize,
    pub total: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error(transparent)]
    Secret(#[from] SecretError),
    #[error(transparent)]
    Library(#[from] LibraryError),
}

/// Whose turn it is to use Spotify, with the tokens of the login in use.
#[derive(Default)]
struct Turn {
    /// The generation the tokens belong to.
    generation: u64,
    tokens: Tokens,
}

impl Turn {
    /// The tokens for `generation`: none are carried over from another login.
    fn tokens(&mut self, generation: u64) -> &mut Tokens {
        if self.generation != generation {
            *self = Self {
                generation,
                tokens: Tokens::default(),
            };
        }
        &mut self.tokens
    }
}

/// One opening of the login window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoginAttempt(u64);

/// Held briefly, and while anything is stored, so a cancelled run stores nothing.
struct Inner {
    /// Rises when a login or a cancel makes a running import stale.
    generation: u64,
    /// The login attempt that may still finish.
    attempt: u64,
    /// The attempt that signs in for an update, which starts no import.
    update_attempt: Option<u64>,
    /// From the sign-in of an update, or its start, to its end. The sign-in is
    /// kept meanwhile: an update has nothing queued yet to say it needs it.
    updating: bool,
    update: UpdateRun,
    /// How many cool-downs the run under way has come to.
    cool_downs: u32,
    /// The playlist to pull once the login that is open is complete.
    pull_target: Option<String>,
    /// How many runs have been asked for.
    started: u64,
    /// How many runs have ended, and the generation of the latest one.
    ended: u64,
    ended_generation: u64,
    revision: u64,
    state: ImportState,
}

type Announce = Box<dyn Fn(ImportStatus) + Send + Sync>;

pub struct Spotify<S, T, C> {
    secrets: ChunkedSecret<S>,
    transport: T,
    clock: C,
    gate: Gate<C>,
    library: Arc<Library>,
    /// Held for a whole run, and for each lookup, so there is one request
    /// sequence and one session in use.
    turn: tokio::sync::Mutex<Turn>,
    inner: Mutex<Inner>,
    announce: Announce,
    /// Told the local id of each playlist the import has written.
    wrote_playlist: Box<dyn Fn(&str) + Send + Sync>,
}

impl<S: SecretStore, T: Transport, C: GateClock + Clone> Spotify<S, T, C> {
    /// Sends nothing.
    pub fn new(
        secrets: S,
        transport: T,
        clock: C,
        library: Arc<Library>,
        gate_state: PathBuf,
        announce: impl Fn(ImportStatus) + Send + Sync + 'static,
    ) -> Self {
        Self {
            secrets: ChunkedSecret::new(secrets),
            transport,
            gate: Gate::new(clock.clone(), gate_state),
            clock,
            library,
            turn: Default::default(),
            inner: Mutex::new(Inner {
                generation: 0,
                attempt: 0,
                update_attempt: None,
                updating: false,
                update: UpdateRun::default(),
                cool_downs: 0,
                pull_target: None,
                started: 0,
                ended: 0,
                ended_generation: 0,
                revision: 0,
                state: ImportState::Idle,
            }),
            announce: Box::new(announce),
            wrote_playlist: Box::new(|_| {}),
        }
    }

    /// Also tells `told` the local id of each playlist the import writes.
    pub fn on_playlist(mut self, told: impl Fn(&str) + Send + Sync + 'static) -> Self {
        self.wrote_playlist = Box::new(told);
        self
    }

    pub fn status(&self) -> ImportStatus {
        self.snapshot(&self.lock())
    }

    /// Whether an update may start by itself: something is imported, nothing
    /// runs, and a stored sign-in that works is not cooling down or paused.
    /// Spotify forgets its sign-in when no work is left, so this is mostly false.
    pub fn can_update_quietly(&self) -> bool {
        self.status().updatable
            && matches!(self.session(), Ok(Some(_)))
            && matches!(self.gate.view(), GateView::Ready)
    }

    /// Ends a pause. Sends nothing and keeps a running cool-down.
    pub fn resume(&self) {
        self.gate.resume();
    }

    /// Whether the gate is paused, so only the user goes on.
    pub fn paused(&self) -> bool {
        matches!(self.gate.view(), GateView::Paused { .. })
    }

    /// Gives up on the import and forgets the session.
    pub fn cancel(&self) -> Result<(), ImportError> {
        let mut inner = self.lock();
        inner.generation += 1;
        inner.attempt += 1;
        inner.updating = false;
        // Both are tried: neither may keep the other from happening.
        let forgotten = self.secrets.clear();
        let ended = self.library.end_spotify_import();
        self.change(&mut inner, ImportState::Idle);
        forgotten?;
        Ok(ended?)
    }

    /// Imports the pages still missing. Returns when the list is complete, or
    /// when going on needs the user. A call made while a run of the same login
    /// was going ends with it: how that run ended is the user's to answer.
    pub async fn run(&self) {
        self.go(Mode::Import).await;
    }

    /// The launch's own start of an import an earlier run left unfinished: it
    /// waits out [`LAUNCH_WAIT`], and stays away if the user has started,
    /// cancelled or signed in meanwhile.
    pub async fn resume_at_launch(&self) {
        let before = self.asked();
        if !self.restore() {
            return;
        }
        tokio::time::sleep(LAUNCH_WAIT).await;
        if self.asked() == before {
            self.run().await;
        }
    }

    /// Moves with every run, sign-in and cancel.
    fn asked(&self) -> (u64, u64) {
        let inner = self.lock();
        (inner.generation, inner.started)
    }

    /// Brings the library in step with what has changed since the last import,
    /// if it is the same account's, and goes on as [`Self::run`] does.
    pub async fn update(&self) {
        self.go(Mode::Update).await;
    }

    /// Reads the playlist `local` that was imported from Spotify again, with the
    /// stored sign-in and the same paced requests as an update, and adds the
    /// songs it does not hold. Nothing is ever taken out. The error is the text
    /// to show; where there is no sign-in it says so, and the caller can ask for
    /// one with [`Self::begin_pull_login`].
    pub async fn pull_playlist(&self, local: &str) -> Result<(), String> {
        self.pull(local, false).await
    }

    /// Like [`Self::pull_playlist`], for the pull a sign-in was opened for:
    /// completing that login has already put the service in the importing state
    /// on this pull's behalf, which is not another run in the way.
    pub async fn pull_playlist_after_login(&self, local: &str) -> Result<(), String> {
        self.pull(local, true).await
    }

    async fn pull(&self, local: &str, after_login: bool) -> Result<(), String> {
        let playlist =
            pullable(&self.library, SourceKind::Spotify, local).map_err(
                |refused| match refused {
                    PullRefused::NotImported => NOT_IMPORTED_HERE.to_owned(),
                    PullRefused::Library(error) => {
                        tracing::warn!("could not read the Spotify import: {error}");
                        LIBRARY_UNREADABLE.to_owned()
                    }
                },
            )?;
        match self.pending() {
            Ok(None) => {}
            Ok(Some(_)) => return Err(UNFINISHED_IMPORT.to_owned()),
            Err(_) => return Err(LIBRARY_UNREADABLE.to_owned()),
        }
        match self.session() {
            Ok(Some(_)) => {}
            Ok(None) => return Err(SIGN_IN_NEEDED.to_owned()),
            Err(error) => {
                tracing::warn!("could not read the Spotify session: {error}");
                return Err(UNREADABLE_SESSION.to_owned());
            }
        }
        let under_way = matches!(
            self.lock().state,
            ImportState::Importing | ImportState::CoolingDown { .. }
        );
        if under_way && !after_login {
            return Err(BUSY.to_owned());
        }
        self.go(Mode::Pull(local.to_owned(), playlist)).await;
        match self.lock().state.clone() {
            ImportState::Done => Ok(()),
            ImportState::Stopped { message } => Err(message),
            ImportState::Expired => Err(SIGN_IN_NEEDED.to_owned()),
            ImportState::Paused => Err("Spotify has paused Lumen for now".to_owned()),
            ImportState::CoolingDown { .. } => Err(COOLING_DOWN.to_owned()),
            _ => Err(BUSY.to_owned()),
        }
    }

    async fn go(&self, mode: Mode) {
        let update = mode.is_update();
        let ended_before = {
            let mut inner = self.lock();
            // Before the turn is waited for: matching may look meanwhile.
            inner.updating |= update;
            inner.started += 1;
            inner.ended
        };
        let mut turn = self.turn.lock().await;
        let generation = {
            let mut inner = self.lock();
            if inner.ended != ended_before && inner.ended_generation == inner.generation {
                inner.updating &= !update;
                return;
            }
            // Going on with what an update left unfinished is still that update.
            let unfinished = matches!(self.pending(), Ok(Some(_)));
            if !(inner.update.on && unfinished) {
                inner.update = UpdateRun::new(update);
            }
            inner.cool_downs = 0;
            if update {
                self.change(&mut inner, ImportState::Importing);
            }
            inner.generation
        };
        let tokens = turn.tokens(generation);
        match &mode {
            Mode::Import => self.import(generation, tokens).await,
            Mode::Update => self.bring_up_to_date(generation, tokens).await,
            Mode::Pull(local, playlist) => self.pull_one(generation, tokens, local, playlist).await,
        }
        let mut inner = self.lock();
        // After a run that failed, the next request starts the flow over.
        if inner.state != ImportState::Done {
            *tokens = Tokens::default();
        }
        inner.ended += 1;
        inner.ended_generation = generation;
        // A newer login or a cancel has the say over what follows.
        if !update || inner.generation != generation {
            return;
        }
        inner.updating = false;
        // With nothing left to use it for, the sign-in goes now: the next one
        // may be another account's. An expired one stays, to say so.
        if inner.state != ImportState::Expired && self.release() {
            let state = inner.state.clone();
            self.change(&mut inner, state);
        }
    }

    /// Announces `state` unless the run it comes from has been replaced, and says
    /// whether it still is the current one.
    fn show(&self, generation: u64, state: ImportState) -> bool {
        let mut inner = self.lock();
        let current = inner.generation == generation;
        if current && inner.state != state {
            self.change(&mut inner, state);
        }
        current
    }

    /// Announced under the lock, so events leave in the order of their revisions.
    fn change(&self, inner: &mut Inner, state: ImportState) {
        inner.state = state;
        inner.revision += 1;
        (self.announce)(self.snapshot(inner));
    }

    fn snapshot(&self, inner: &Inner) -> ImportStatus {
        let import = self.library.spotify_import().ok().flatten();
        let under_way = matches!(
            inner.state,
            ImportState::Importing | ImportState::CoolingDown { .. }
        );
        let imported = self.library.spotify_count().unwrap_or(0);
        let finished = import.is_none_or(|import| import.finished);
        let has_data = imported > 0
            || self
                .library
                .has_imported_playlists(SourceKind::Spotify)
                .unwrap_or(false)
            || import.is_some_and(|import| import.liked_done);
        ImportStatus {
            update: inner.update.on,
            updatable: !under_way && finished && has_data,
            changes: (inner.update.on && inner.state == ImportState::Done)
                .then(|| inner.update.changes()),
            sign_in_kept: matches!(self.pending(), Ok(None)) && self.signed_in(),
            revision: inner.revision,
            state: inner.state.clone(),
            imported,
            read: import.map_or(0, |import| import.next_offset),
            total: import.and_then(|import| import.total),
            // An update's own playlists are known once they are queued.
            playlists: import
                .filter(|import| import.list_done && (!inner.update.on || inner.update.queued))
                .map(|import| {
                    let queued = self.library.spotify_queued().unwrap_or(0);
                    PlaylistProgress {
                        done: import.found.saturating_sub(queued),
                        total: import.found,
                    }
                }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The state to show when Credential Manager cannot say who is signed in.
fn unreadable_session(error: &SecretError) -> ImportState {
    tracing::warn!("could not read the Spotify session: {error}");
    let message = UNREADABLE_SESSION.to_owned();
    ImportState::Stopped { message }
}

/// The state to show when the library cannot say how far the import has come.
fn unreadable(error: &LibraryError) -> ImportState {
    tracing::warn!("could not read the Spotify import: {error}");
    let message = "Lumen could not read its library".to_owned();
    ImportState::Stopped { message }
}

#[cfg(test)]
mod tests;

impl<S, T, C> crate::sources::background::Quiet for Spotify<S, T, C>
where
    S: SecretStore + Send + Sync,
    T: Transport,
    C: GateClock + Clone,
{
    fn ready(&self) -> bool {
        self.can_update_quietly()
    }

    fn update(&self) -> impl std::future::Future<Output = ()> + Send {
        crate::sources::youtube::in_background(Self::update(self))
    }
}
