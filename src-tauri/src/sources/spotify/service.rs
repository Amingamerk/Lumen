//! The liked songs import: one paced pass over the pages through the Spotify
//! gate, stored as it goes, and a session that is forgotten when no work is left.

use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::Serialize;

use super::Session;
use super::page::{self, LikedPage, PageError};
use super::web::{self, AccessToken, ClientToken, PAGE_SIZE, TokenError};
use crate::library::{Library, LibraryError, SpotifyImport};
use crate::secrets::{ChunkedSecret, SecretError, SecretStore};
use crate::sources::youtube::{
    Gate, GateClock, GateError, GateView, Kind, Request, Response, Transport, TransportError,
    Verdict,
};

/// Waited between two pages, on top of the gate's spacing, plus up to as much
/// again at random.
const PAGE_PAUSE: Duration = Duration::from_secs(1);
/// An access token is replaced this long before it expires.
const EXPIRY_MARGIN_MS: u64 = 60_000;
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
    #[error("Lumen could not reach Spotify")]
    Offline,
    #[error("Spotify did not answer as expected")]
    Unexpected,
    #[error("Spotify changed how its web player works, so Lumen needs an update")]
    Changed,
    #[error("Spotify asked for a check that Lumen cannot pass")]
    Challenge,
    #[error("{0}")]
    Gate(GateError),
}

impl Failure {
    fn verdict(self) -> Verdict {
        match self {
            Self::Refused => Verdict::Rejected,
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
    /// A page of songs, asked for with the access token.
    Page,
}

impl Step {
    /// What a request that got its answer counts as. Only a page is progress: if
    /// the token flow counted, it would wipe the failures and the backoff of the
    /// pages between two tries.
    fn success(self) -> Verdict {
        match self {
            Self::Page => Verdict::Success,
            Self::Open | Self::Token => Verdict::Neutral,
        }
    }

    /// A 401 or 403. Without the session in the request it is a block.
    fn refusal(self) -> Failure {
        match self {
            Self::Open => Failure::Challenge,
            Self::Token | Self::Page => Failure::Refused,
        }
    }
}

/// What one run has fetched, so it is not asked for again.
#[derive(Default)]
struct Tokens {
    version: Option<String>,
    access: Option<AccessToken>,
    /// With the monotonic time it is replaced at.
    client: Option<(ClientToken, Duration)>,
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
    /// Held for a whole run, so there is one import and one session in use.
    turn: tokio::sync::Mutex<()>,
    inner: Mutex<Inner>,
    announce: Announce,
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
                ended: 0,
                ended_generation: 0,
                revision: 0,
                state: ImportState::Idle,
            }),
            announce: Box::new(announce),
        }
    }

    pub fn status(&self) -> ImportStatus {
        self.snapshot(&self.lock())
    }

    /// Whether going on needs a new login. Not while the library cannot say:
    /// a run then tells why.
    pub fn needs_login(&self) -> bool {
        match self.pending() {
            Ok(Some(_)) => self.session().is_none(),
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

    /// Stores the captured session and the import it is for. False when the
    /// attempt is no longer the current one.
    pub fn complete_login(
        &self,
        attempt: LoginAttempt,
        session: &Session,
    ) -> Result<bool, ImportError> {
        let mut inner = self.lock();
        if attempt.0 != inner.attempt {
            return Ok(false);
        }
        self.save(session)?;
        if let Err(error) = self.library.begin_spotify_import() {
            // No work is pending, so no session stays.
            self.forget();
            return Err(error.into());
        }
        // Used up only now, so a failure above can still be reported.
        inner.attempt += 1;
        inner.generation += 1;
        self.change(&mut inner, ImportState::Importing);
        Ok(true)
    }

    /// Says why the login of `attempt` gave no session, if it is still the
    /// current one, and tells whether it was.
    pub fn fail_login(&self, attempt: LoginAttempt, message: &str) -> bool {
        let mut inner = self.lock();
        let current = attempt.0 == inner.attempt;
        if current {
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
                self.forget();
                return false;
            }
            // There may be work left, so the session stays.
            Err(error) => {
                self.change(&mut inner, unreadable(&error));
                return false;
            }
        }
        let usable = self.session().is_some();
        let state = if usable {
            ImportState::Importing
        } else {
            ImportState::Expired
        };
        self.change(&mut inner, state);
        usable
    }

    /// Ends a pause. Sends nothing and keeps a running cool-down.
    pub fn resume(&self) {
        self.gate.resume();
    }

    /// Gives up on the import and forgets the session.
    pub fn cancel(&self) -> Result<(), ImportError> {
        let mut inner = self.lock();
        inner.generation += 1;
        inner.attempt += 1;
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
        let ended_before = self.lock().ended;
        let _turn = self.turn.lock().await;
        let generation = {
            let inner = self.lock();
            if inner.ended != ended_before && inner.ended_generation == inner.generation {
                return;
            }
            inner.generation
        };
        self.import(generation).await;
        let mut inner = self.lock();
        inner.ended += 1;
        inner.ended_generation = generation;
    }

    async fn import(&self, generation: u64) {
        let mut tokens = Tokens::default();
        loop {
            let import = match self.pending() {
                Ok(Some(import)) => import,
                Ok(None) => return,
                Err(error) => {
                    self.show(generation, unreadable(&error));
                    return;
                }
            };
            let Some(session) = self.session() else {
                self.show(generation, ImportState::Expired);
                return;
            };
            if !self.show(generation, ImportState::Importing) {
                return;
            }
            let page = self.next_page(generation, &mut tokens, &session, import.next_offset);
            match page.await {
                Ok(page) => {
                    if !self.keep(generation, import, page) {
                        return;
                    }
                    let jitter = self.clock.jitter() % 1_000;
                    self.clock
                        .sleep(PAGE_PAUSE + Duration::from_millis(jitter))
                        .await;
                }
                Err(Failure::RateLimited | Failure::Gate(GateError::CoolingDown)) => {
                    if !self.wait_out_cooldown(generation).await {
                        return;
                    }
                }
                Err(Failure::Gate(GateError::Superseded)) => return,
                Err(Failure::Refused) => return self.expire(generation, session),
                Err(failure) => return self.stop(generation, failure),
            }
        }
    }

    /// Stores a page and the progress after it. False when the run is over:
    /// replaced, failed or complete.
    fn keep(&self, generation: u64, import: SpotifyImport, page: LikedPage) -> bool {
        let mut inner = self.lock();
        if inner.generation != generation {
            return false;
        }
        // Spotify pages by offset, newest like first. Songs liked or unliked
        // while the import runs shift the later pages: a like repeats a song,
        // which is stored once, and an unlike can make one be skipped until the
        // next import.
        let next_offset = import.next_offset + page.returned;
        let total = page.total.or(import.total);
        let finished = page.returned == 0
            || total.map_or(page.returned < PAGE_SIZE, |total| next_offset >= total);
        let songs: Vec<_> = page
            .songs
            .into_iter()
            .map(|(place, song)| (import.next_offset + place, song))
            .collect();
        let after = SpotifyImport {
            next_offset,
            total,
            finished,
            ..import
        };
        if let Err(error) = self.library.store_spotify_page(&songs, after) {
            eprintln!("lumen: could not store imported songs: {error}");
            let message = "Lumen could not save the songs in its library".to_owned();
            self.change(&mut inner, ImportState::Stopped { message });
            return false;
        }
        if finished {
            // Nothing is pending any more. Later import work, such as the ISRC
            // lookups of matching, has to keep the session until it is done.
            self.forget();
            self.change(&mut inner, ImportState::Done);
        } else {
            self.change(&mut inner, ImportState::Importing);
        }
        !finished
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
        let state = if matches!(self.gate.view(), GateView::Paused { .. }) {
            ImportState::Paused
        } else {
            let message = failure.to_string();
            ImportState::Stopped { message }
        };
        self.show(generation, state);
    }

    /// The page at `offset`, after whatever of the token flow is still missing,
    /// in the order the web player asks.
    async fn next_page(
        &self,
        generation: u64,
        tokens: &mut Tokens,
        session: &Session,
        offset: usize,
    ) -> Result<LikedPage, Failure> {
        let version = match &tokens.version {
            Some(version) => version.clone(),
            None => {
                let request = web::player_page(session);
                let version = self
                    .get(generation, Step::Open, request, |body| {
                        web::client_version(body).ok_or(Failure::Changed)
                    })
                    .await?;
                tokens.version.insert(version).clone()
            }
        };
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
                let request = web::token(session, &version, local_secs, server_secs);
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
                let request = web::client_token(session, &version);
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
        let request = web::liked_songs(session, &version, access, client, offset);
        self.post(generation, Step::Page, request, |body| {
            Ok(page::parse(body)?)
        })
        .await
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
                    401 | 403 => {
                        let failure = step.refusal();
                        (failure.verdict(), Err(failure))
                    }
                    429 => {
                        let retry_after = reply.retry_after;
                        let verdict = Verdict::RateLimited { retry_after };
                        (verdict, Err(Failure::RateLimited))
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
    fn session(&self) -> Option<Session> {
        let secret = self.secrets.load().ok().flatten()?;
        // The serde error is dropped on purpose: it can quote the cookie.
        let session: Session = serde_json::from_slice(&secret).ok()?;
        (!session.expired).then_some(session)
    }

    fn save(&self, session: &Session) -> Result<(), SecretError> {
        let secret = serde_json::to_vec(session).map_err(|_| SecretError::Store)?;
        self.secrets.save(&secret)
    }

    /// Removes the session. The next start tries again if this fails.
    fn forget(&self) {
        if let Err(error) = self.secrets.clear() {
            eprintln!("lumen: could not forget the Spotify session: {error}");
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
        ImportStatus {
            revision: inner.revision,
            state: inner.state.clone(),
            imported: self.library.spotify_count().unwrap_or(0),
            read: import.map_or(0, |import| import.next_offset),
            total: import.and_then(|import| import.total),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The state to show when the library cannot say how far the import has come.
fn unreadable(error: &LibraryError) -> ImportState {
    eprintln!("lumen: could not read the Spotify import: {error}");
    let message = "Lumen could not read its library".to_owned();
    ImportState::Stopped { message }
}

#[cfg(test)]
mod tests;
