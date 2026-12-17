//! The import of the liked songs and the playlists: one paced pass over the
//! pages through the Spotify gate, stored as it goes, and a session that is
//! forgotten when no work is left: neither a page to read nor a song to look up
//! for matching (`lookup.rs`).

use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::Serialize;

use super::page::{self, LikedPage, PageError};
use super::playlists::{self, Contents, ListPage};
use super::web::{self, AccessToken, ClientToken, PAGE_SIZE, Signed, TokenError};
use super::{Session, isrc};
use crate::catalog::SourceKind;
use crate::library::{Library, LibraryError, QueuedPlaylist, SpotifyImport};
use crate::secrets::{ChunkedSecret, SecretError, SecretStore};
use crate::sources::import::UpdateRun;
use crate::sources::youtube::{
    Gate, GateClock, GateError, GateView, Kind, Request, Response, ServiceError, Transport,
    TransportError, Verdict,
};

/// Waited between two pages, on top of the gate's spacing, plus up to as much
/// again at random.
const PAGE_PAUSE: Duration = Duration::from_secs(1);
/// An access token is replaced this long before it expires.
const EXPIRY_MARGIN_MS: u64 = 60_000;
/// Said when Credential Manager does not answer. That is not the same as being
/// signed out: the session is left where it is.
const UNREADABLE_SESSION: &str = "Lumen could not read the Spotify sign-in";
/// A playlist whose page has failed this often is passed over.
const MAX_PLAYLIST_TRIES: usize = 3;
/// The longest a client token is kept before a new one is asked for.
const MAX_CLIENT_TOKEN_SECS: u64 = 86_400;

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
    /// A request failed. Nothing is retried until the user asks.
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

/// The page to ask for next.
enum Want {
    Liked(usize),
    List(usize),
    Entries(QueuedPlaylist),
}

/// The page that arrived.
enum Got {
    Liked(LikedPage),
    List(ListPage),
    Entries(QueuedPlaylist, Contents),
}

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error(transparent)]
    Secret(#[from] SecretError),
    #[error(transparent)]
    Library(#[from] LibraryError),
}

/// Why a page did not arrive. Fixed texts only: they reach the UI.
#[derive(Debug, Clone, Copy, PartialEq, thiserror::Error)]
enum Failure {
    #[error("Spotify asked Lumen to slow down")]
    RateLimited,
    #[error("Spotify refused the sign-in")]
    Refused,
    /// A 401 for the access token: it may only have been ended early. Asked
    /// again with new tokens before it says anything about the sign-in.
    #[error("Spotify refused the sign-in")]
    StaleToken,
    #[error("Lumen could not reach Spotify")]
    Offline,
    #[error("Spotify did not answer as expected")]
    Unexpected,
    /// Of one playlist: the session itself was accepted.
    #[error("Spotify would not show a playlist")]
    Forbidden,
    /// One playlist's own page failed; the requests before it did not.
    #[error("Spotify did not answer as expected")]
    BadPlaylist,
    /// One song's own lookup failed; the requests before it did not.
    #[error("Spotify did not answer as expected")]
    BadSong,
    #[error("{}", ServiceError::Changed)]
    Changed,
    #[error("Spotify asked for a check that Lumen cannot pass")]
    Challenge,
    /// Spotify has no metadata for the song.
    #[error("Spotify does not know the song")]
    Missing,
    #[error("{0}")]
    Gate(GateError),
}

impl Failure {
    fn verdict(self) -> Verdict {
        match self {
            Self::Refused | Self::StaleToken => Verdict::Rejected,
            Self::Challenge => Verdict::BotCheck,
            _ => Verdict::Failure,
        }
    }
}

impl From<TokenError> for Failure {
    fn from(error: TokenError) -> Self {
        match error {
            TokenError::Unreadable => Self::Unexpected,
            TokenError::Anonymous => Self::Refused,
            TokenError::Challenge => Self::Challenge,
            TokenError::Rotated => Self::Changed,
        }
    }
}

impl From<PageError> for Failure {
    fn from(error: PageError) -> Self {
        match error {
            PageError::Unreadable => Self::Unexpected,
            PageError::QueryRotated => Self::Changed,
        }
    }
}

/// Which request is being sent, which decides what its reply means to the gate.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    /// The player page, the server time and the client token: no cookie and no
    /// access token goes with them, so a refusal says nothing about the session.
    Open,
    /// The access token, asked for with the cookie.
    Token,
    /// A page of songs or playlists, asked for with the access token.
    Page,
    /// A page of one playlist's songs, asked for with the access token.
    Playlist,
    /// One song's metadata, asked for with the access token.
    Lookup,
}

impl Step {
    /// What a request that got its answer counts as. Only a page or a looked up
    /// song is progress: if the token flow counted, it would wipe the failures
    /// and the backoff of the requests between two tries.
    fn success(self) -> Verdict {
        match self {
            Self::Page | Self::Playlist | Self::Lookup => Verdict::Success,
            Self::Open | Self::Token => Verdict::Neutral,
        }
    }

    /// A 401 or 403. Without the session in the request it is a block.
    fn refusal(self) -> Failure {
        match self {
            Self::Open => Failure::Challenge,
            Self::Token | Self::Page | Self::Playlist | Self::Lookup => Failure::Refused,
        }
    }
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

/// What has been fetched, so it is not asked for again.
#[derive(Default)]
struct Tokens {
    version: Option<String>,
    access: Option<AccessToken>,
    /// With the monotonic time it is replaced at.
    client: Option<(ClientToken, Duration)>,
}

impl Tokens {
    /// Drops what a request is signed with, so the next one asks for new ones.
    fn invalidate(&mut self) {
        self.access = None;
        self.client = None;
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
        LoginAttempt(inner.attempt)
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
            let message = message.to_owned();
            self.change(&mut inner, ImportState::Stopped { message });
        }
        current
    }

    /// Takes up what an earlier run of the app left, and says whether there is
    /// import work to run. A session with no work left is forgotten.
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
        let state = match self.session() {
            Ok(Some(_)) => ImportState::Importing,
            Ok(None) => ImportState::Expired,
            Err(error) => unreadable_session(&error),
        };
        let usable = state == ImportState::Importing;
        self.change(&mut inner, state);
        usable
    }

    /// Ends a pause. Sends nothing and keeps a running cool-down.
    pub fn resume(&self) {
        self.gate.resume();
    }

    /// Whether the gate is paused, so only the user goes on.
    pub fn paused(&self) -> bool {
        matches!(self.gate.view(), GateView::Paused { .. })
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
        self.go(false).await;
    }

    /// Brings the library in step with what has changed since the last import,
    /// if it is the same account's, and goes on as [`Self::run`] does.
    pub async fn update(&self) {
        self.go(true).await;
    }

    async fn go(&self, update: bool) {
        let ended_before = {
            let mut inner = self.lock();
            // Before the turn is waited for: matching may look meanwhile.
            inner.updating |= update;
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
            if update {
                self.change(&mut inner, ImportState::Importing);
            }
            inner.generation
        };
        let tokens = turn.tokens(generation);
        if update {
            self.bring_up_to_date(generation, tokens).await;
        } else {
            self.import(generation, tokens).await;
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

    async fn import(&self, generation: u64, tokens: &mut Tokens) {
        loop {
            let import = match self.pending() {
                Ok(Some(import)) => import,
                Ok(None) => return,
                Err(error) => {
                    self.show(generation, unreadable(&error));
                    return;
                }
            };
            let session = match self.session() {
                Ok(Some(session)) => session,
                Ok(None) => {
                    self.show(generation, ImportState::Expired);
                    return;
                }
                Err(error) => {
                    self.show(generation, unreadable_session(&error));
                    return;
                }
            };
            let want = match self.want(import) {
                Ok(Some(want)) => want,
                Ok(None) => return self.finish(generation),
                Err(error) => {
                    self.show(generation, unreadable(&error));
                    return;
                }
            };
            if !self.show(generation, ImportState::Importing) {
                return;
            }
            let asked = match &want {
                Want::Entries(queued) => Some(queued.clone()),
                Want::Liked(_) | Want::List(_) => None,
            };
            let page = self.next_page(generation, tokens, &session, want);
            match page.await {
                Ok(page) => {
                    if !self.keep(generation, import, page) {
                        return;
                    }
                    self.pause_between_pages().await;
                }
                Err(Failure::RateLimited | Failure::Gate(GateError::CoolingDown)) => {
                    if !self.wait_out_cooldown(generation).await {
                        return;
                    }
                }
                Err(Failure::Gate(GateError::Superseded)) => return,
                Err(Failure::Refused) => return self.expire(generation, session),
                Err(failure) => {
                    let given_up =
                        asked.filter(|queued| self.gives_up(generation, queued, failure));
                    let Some(queued) = given_up else {
                        return self.stop(generation, failure);
                    };
                    // Its local copy, if it has one, stays as it is.
                    let passed = Got::Entries(queued, Contents::Unavailable);
                    if !self.keep(generation, import, passed) {
                        return;
                    }
                    self.pause_between_pages().await;
                }
            }
        }
    }

    async fn pause_between_pages(&self) {
        let jitter = self.clock.jitter() % 1_000;
        self.clock
            .sleep(PAGE_PAUSE + Duration::from_millis(jitter))
            .await;
    }

    /// Whether a playlist whose page failed like this is passed over, so that
    /// it does not hold up the ones after it. Counts the try.
    fn gives_up(&self, generation: u64, queued: &QueuedPlaylist, failure: Failure) -> bool {
        match failure {
            Failure::Forbidden => true,
            Failure::BadPlaylist => {
                let inner = self.lock();
                inner.generation == generation
                    && self
                        .library
                        .fail_spotify_playlist(&queued.playlist.spotify_id)
                        .is_ok_and(|tries| tries >= MAX_PLAYLIST_TRIES)
            }
            _ => false,
        }
    }

    /// What an import still has to read, if anything.
    fn want(&self, import: SpotifyImport) -> Result<Option<Want>, LibraryError> {
        Ok(if !import.liked_done {
            Some(Want::Liked(import.next_offset))
        } else if !import.list_done {
            Some(Want::List(import.list_offset))
        } else {
            self.library.next_spotify_playlist()?.map(Want::Entries)
        })
    }

    /// Stores a page and the progress after it. False when the run is over:
    /// replaced, failed or complete.
    fn keep(&self, generation: u64, import: SpotifyImport, page: Got) -> bool {
        let mut inner = self.lock();
        if inner.generation != generation {
            return false;
        }
        let finished = match self.store(import, page) {
            Ok((finished, wrote)) => {
                if let Some(id) = wrote {
                    inner.update.wrote(&self.library, &id);
                    (self.wrote_playlist)(&id);
                }
                finished
            }
            Err(error) => {
                tracing::warn!("could not store imported songs: {error}");
                let message = "Lumen could not save the songs in its library".to_owned();
                self.change(&mut inner, ImportState::Stopped { message });
                return false;
            }
        };
        if finished {
            // Matching may still have songs to look up with this session.
            self.release();
            self.change(&mut inner, ImportState::Done);
        } else {
            self.change(&mut inner, ImportState::Importing);
        }
        !finished
    }

    /// Says whether the import is now complete, and which playlist the page
    /// completed.
    ///
    /// Spotify pages by offset, newest like first. A list that changes while it
    /// is read shifts the later pages: an addition repeats an item, and a
    /// removal can make one be skipped until the next import.
    fn store(
        &self,
        import: SpotifyImport,
        page: Got,
    ) -> Result<(bool, Option<String>), LibraryError> {
        match page {
            Got::Liked(page) => {
                let next_offset = import.next_offset + page.returned;
                let total = page.total.or(import.total);
                let songs = placed(import.next_offset, page.songs);
                let after = SpotifyImport {
                    next_offset,
                    total,
                    liked_done: last_page(page.returned, next_offset, total),
                    ..import
                };
                self.library.store_spotify_page(&songs, after)?;
                Ok((false, None))
            }
            Got::List(page) => {
                let list_offset = import.list_offset + page.returned;
                let after = SpotifyImport {
                    list_offset,
                    list_done: last_page(page.returned, list_offset, page.total),
                    ..import
                };
                let found = placed(import.list_offset, page.playlists);
                let stored = self.library.store_spotify_list(&found, after)?;
                Ok((stored.finished, None))
            }
            Got::Entries(queued, Contents::Unavailable) => {
                let id = &queued.playlist.spotify_id;
                let stored = self.library.drop_spotify_playlist(id, import)?;
                Ok((stored.finished, None))
            }
            Got::Entries(
                mut queued,
                Contents::Page {
                    total,
                    returned,
                    songs,
                },
            ) => {
                let songs = placed(queued.next_offset, songs);
                queued.next_offset += returned;
                let complete = last_page(returned, queued.next_offset, Some(total));
                let (stored, wrote) = self
                    .library
                    .store_spotify_entries(&queued, &songs, complete, import)?;
                Ok((stored.finished, wrote))
            }
        }
    }

    /// Closes an import that has nothing left to read.
    fn finish(&self, generation: u64) {
        let mut inner = self.lock();
        if inner.generation != generation {
            return;
        }
        if let Err(error) = self.library.end_spotify_import() {
            self.change(&mut inner, unreadable(&error));
            return;
        }
        self.release();
        self.change(&mut inner, ImportState::Done);
    }

    /// Waits until the gate's cool-down has passed. False when the import cannot
    /// go on.
    async fn wait_out_cooldown(&self, generation: u64) -> bool {
        loop {
            match self.gate.view() {
                GateView::Ready => return self.lock().generation == generation,
                GateView::Paused { .. } => {
                    self.show(generation, ImportState::Paused);
                    return false;
                }
                GateView::CoolingDown { until_ms } => {
                    if !self.show(generation, ImportState::CoolingDown { until_ms }) {
                        return false;
                    }
                    self.gate.nap_until(until_ms).await;
                }
            }
        }
    }

    /// Marks the session expired. Its cookie goes: it is never sent again.
    fn expire(&self, generation: u64, session: Session) {
        let mut inner = self.lock();
        if inner.generation != generation {
            return;
        }
        if self.save(&session.into_expired()).is_err() {
            self.forget();
        }
        self.change(&mut inner, ImportState::Expired);
    }

    fn stop(&self, generation: u64, failure: Failure) {
        // That Spotify changed is said even when this failure paused the gate.
        let paused =
            failure != Failure::Changed && matches!(self.gate.view(), GateView::Paused { .. });
        let state = if paused {
            ImportState::Paused
        } else {
            let message = failure.to_string();
            ImportState::Stopped { message }
        };
        self.show(generation, state);
    }

    /// The wanted page. A 401 is answered with new tokens and one more try;
    /// only a second one is a refused sign-in.
    async fn next_page(
        &self,
        generation: u64,
        tokens: &mut Tokens,
        session: &Session,
        want: Want,
    ) -> Result<Got, Failure> {
        match self.page_once(generation, tokens, session, &want).await {
            Err(Failure::StaleToken) => tokens.invalidate(),
            other => return other,
        }
        match self.page_once(generation, tokens, session, &want).await {
            Err(Failure::StaleToken) => Err(Failure::Refused),
            other => other,
        }
    }

    async fn page_once(
        &self,
        generation: u64,
        tokens: &mut Tokens,
        session: &Session,
        want: &Want,
    ) -> Result<Got, Failure> {
        let signed = self.authorize(generation, tokens, session).await?;
        match *want {
            Want::Liked(offset) => {
                let request = web::liked_songs(&signed, offset);
                self.post(generation, Step::Page, request, |body| {
                    Ok(Got::Liked(page::parse(body)?))
                })
                .await
            }
            Want::List(offset) => {
                let request = web::library_playlists(&signed, offset);
                self.post(generation, Step::Page, request, |body| {
                    Ok(Got::List(playlists::parse_list(body)?))
                })
                .await
            }
            Want::Entries(ref queued) => {
                let id = &queued.playlist.spotify_id;
                let request = web::playlist_contents(&signed, id, queued.next_offset);
                let offset = queued.next_offset;
                let contents = self
                    .post(generation, Step::Playlist, request, |body| {
                        match playlists::parse_contents(body)? {
                            // An empty page before the end would cut the list short.
                            Contents::Page {
                                total, returned: 0, ..
                            } if offset < total => Err(Failure::Unexpected),
                            contents => Ok(contents),
                        }
                    })
                    .await
                    .map_err(|failure| match failure {
                        Failure::Unexpected => Failure::BadPlaylist,
                        other => other,
                    })?;
                Ok(Got::Entries(queued.clone(), contents))
            }
        }
    }

    /// What a signed-in query carries, after whatever of the token flow is
    /// still missing, in the order the web player asks.
    async fn authorize<'a>(
        &self,
        generation: u64,
        tokens: &'a mut Tokens,
        session: &'a Session,
    ) -> Result<Signed<'a>, Failure> {
        let version = match tokens.version.take() {
            Some(version) => version,
            None => {
                let request = web::player_page(session);
                self.get(generation, Step::Open, request, |body| {
                    web::client_version(body).ok_or(Failure::Changed)
                })
                .await?
            }
        };
        let version = tokens.version.insert(version);
        let usable_after = self.clock.wall_ms() + EXPIRY_MARGIN_MS;
        let access = match tokens.access.take() {
            Some(access) if access.expires_at_ms > usable_after => access,
            _ => {
                let server_secs = self
                    .get(generation, Step::Open, web::server_time(session), |body| {
                        web::parse_server_time(body).ok_or(Failure::Unexpected)
                    })
                    .await?;
                let local_secs = self.clock.wall_ms() / 1_000;
                let request = web::token(session, version, local_secs, server_secs);
                self.get(generation, Step::Token, request, |body| {
                    Ok(web::parse_token(body)?)
                })
                .await?
            }
        };
        let access = tokens.access.insert(access);
        let now = self.clock.monotonic();
        let client = match tokens.client.take() {
            Some(client) if client.1 > now => client,
            _ => {
                let request = web::client_token(session, version);
                let token = self
                    .post(generation, Step::Open, request, |body| {
                        Ok(web::parse_client_token(body)?)
                    })
                    .await?;
                let life = token.refresh_after_secs.min(MAX_CLIENT_TOKEN_SECS);
                (token, now + Duration::from_secs(life))
            }
        };
        let client = &tokens.client.insert(client).0;
        Ok(Signed {
            session,
            version,
            access,
            client,
        })
    }

    async fn get<R>(
        &self,
        generation: u64,
        step: Step,
        request: Request,
        read: impl FnOnce(&str) -> Result<R, Failure>,
    ) -> Result<R, Failure> {
        self.pass(generation, step, || self.transport.get(request), read)
            .await
    }

    async fn post<R>(
        &self,
        generation: u64,
        step: Step,
        request: Request,
        read: impl FnOnce(&str) -> Result<R, Failure>,
    ) -> Result<R, Failure> {
        self.pass(generation, step, || self.transport.post(request), read)
            .await
    }

    /// The only way out to the network: one request through the gate, sent once.
    async fn pass<R, Sent>(
        &self,
        generation: u64,
        step: Step,
        send: impl FnOnce() -> Sent,
        read: impl FnOnce(&str) -> Result<R, Failure>,
    ) -> Result<R, Failure>
    where
        Sent: Future<Output = Result<Response, TransportError>>,
    {
        let wanted = || self.lock().generation == generation;
        self.gate
            .run(Kind::Api, wanted, || async {
                let reply = match send().await {
                    Ok(reply) => reply,
                    Err(TransportError::Connect) => {
                        return (Verdict::Neutral, Err(Failure::Offline));
                    }
                    Err(_) => return (Verdict::Failure, Err(Failure::Offline)),
                };
                match reply.status {
                    200..=299 => match read(&reply.body) {
                        Ok(read) => (step.success(), Ok(read)),
                        Err(failure) => (failure.verdict(), Err(failure)),
                    },
                    // The web player's own requests are well formed, so Lumen's
                    // are out of date: a rotated TOTP secret answers this way.
                    400 => (Verdict::Failure, Err(Failure::Changed)),
                    403 if step == Step::Playlist => {
                        let failure = Failure::Forbidden;
                        (failure.verdict(), Err(failure))
                    }
                    401 if matches!(step, Step::Page | Step::Playlist | Step::Lookup) => {
                        let failure = Failure::StaleToken;
                        (failure.verdict(), Err(failure))
                    }
                    401 | 403 => {
                        let failure = step.refusal();
                        (failure.verdict(), Err(failure))
                    }
                    404 if step == Step::Lookup => (Verdict::Neutral, Err(Failure::Missing)),
                    429 => {
                        let retry_after = reply.retry_after;
                        let verdict = Verdict::RateLimited { retry_after };
                        (verdict, Err(Failure::RateLimited))
                    }
                    // An unknown query does not always come as a 200 or a 400.
                    _ if page::query_rotated(&reply.body) => {
                        (Verdict::Failure, Err(Failure::Changed))
                    }
                    _ => (Verdict::Failure, Err(Failure::Unexpected)),
                }
            })
            .await
            .map_err(Failure::Gate)?
    }

    /// The unfinished import, if there is one.
    fn pending(&self) -> Result<Option<SpotifyImport>, LibraryError> {
        let import = self.library.spotify_import()?;
        Ok(import.filter(|import| !import.finished))
    }

    /// The stored session, if it can still be sent.
    fn session(&self) -> Result<Option<Session>, SecretError> {
        Ok(self.stored()?.filter(|session| !session.expired))
    }

    /// The stored session, expired or not. Only `Ok(None)` means signed out:
    /// an error says nothing about whether there is one.
    fn stored(&self) -> Result<Option<Session>, SecretError> {
        let Some(secret) = self.secrets.load()? else {
            return Ok(None);
        };
        // The serde error is dropped on purpose: it can quote the cookie.
        Ok(serde_json::from_slice(&secret).ok())
    }

    /// Forgets the session if nothing is left to use it for: no page to read and
    /// no song to look up. While the library cannot say, it stays. True when
    /// there was one to forget.
    fn release(&self) -> bool {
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

    fn save(&self, session: &Session) -> Result<(), SecretError> {
        let secret = serde_json::to_vec(session).map_err(|_| SecretError::Store)?;
        self.secrets.save(&secret)
    }

    /// Removes the session. The next start tries again if this fails.
    fn forget(&self) {
        if let Err(error) = self.secrets.clear() {
            tracing::warn!("could not forget the Spotify session: {error}");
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

/// Each item with its place in the whole list, not just on its page.
fn placed<T>(offset: usize, items: Vec<(usize, T)>) -> Vec<(usize, T)> {
    items
        .into_iter()
        .map(|(place, item)| (offset + place, item))
        .collect()
}

/// Whether the page that ends at `next_offset` was the last one.
fn last_page(returned: usize, next_offset: usize, total: Option<usize>) -> bool {
    returned == 0 || total.map_or(returned < PAGE_SIZE, |total| next_offset >= total)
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

mod lookup;
mod update;

pub use lookup::LookupError;

#[cfg(test)]
mod tests;
