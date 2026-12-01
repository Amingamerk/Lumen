//! The connected account: the stored session, the check that says who is signed
//! in, and the one paced sequence of requests through the SoundCloud gate.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use serde::Serialize;
use tokio::sync::watch;

use super::scrape::{self, Found};
use super::session::Profile;
use super::stream::Stream;
use super::{Session, pages, search, stream, web};
use crate::catalog::{Results, SearchKind, Unplayable};
use crate::library::Library;
use crate::secrets::{ChunkedSecret, SecretError, SecretStore};
use crate::sources::youtube::{
    AccountStatus, Gate, GateClock, GateError, GateView, Kind, Parsed, PauseReason, Request,
    Response, SearchCache, ServiceError, Transport, TransportError, Verdict,
};

mod library;
mod radio;

pub use library::{Got, Want};

/// Waited before each request, on top of the gate's spacing: up to this much, at
/// random.
const JITTER_MS: u64 = 500;
/// Waited before the id is looked for again after a refusal, plus up to a second
/// at random.
const RETRY_PAUSE: Duration = Duration::from_secs(2);
/// Redirects followed for one public page.
const MAX_REDIRECTS: usize = 3;
/// Failed bundles in a row that end a scrape.
const MAX_BROKEN_BUNDLES: usize = 3;

/// Why a song gave no stream. Fixed texts only: the user is shown them.
#[derive(Debug, Clone, Copy, PartialEq, thiserror::Error)]
pub enum StreamFault {
    #[error("this song has no valid SoundCloud id")]
    BadId,
    #[error("not signed in to SoundCloud")]
    Disconnected,
    #[error("the SoundCloud sign-in has expired. Log in again")]
    Expired,
    #[error("SoundCloud asked Lumen to slow down")]
    RateLimited,
    #[error("SoundCloud asked for a check that Lumen cannot pass")]
    BotCheck,
    #[error("requests to SoundCloud are paused")]
    Paused,
    #[error("the request is no longer wanted")]
    Superseded,
    #[error("Lumen could not reach SoundCloud")]
    Offline,
    #[error("SoundCloud did not answer as expected")]
    Unexpected,
    #[error("Lumen could not read SoundCloud's web player, so it may need an update")]
    NoClientId,
    #[error("Lumen could not save the SoundCloud sign-in")]
    Unsaved,
    #[error("the audio was on an unexpected server")]
    UnexpectedHost,
    /// An empty reply to a request for several songs by id: all of them may be
    /// gone, or the reply is wrong.
    #[error("SoundCloud gave none of the songs asked for")]
    NoSongs,
    /// The song, or the playlist asked for, cannot be had.
    #[error("{}", barred(.0))]
    Barred(Unplayable),
}

fn barred(why: &Unplayable) -> &'static str {
    match why {
        Unplayable::Preview => "SoundCloud only lets Lumen play a preview of this song",
        Unplayable::Blocked => "this song is not available here on SoundCloud",
        Unplayable::Refused => "SoundCloud does not let Lumen play this song",
        Unplayable::Gone => "this song is no longer on SoundCloud",
    }
}

impl StreamFault {
    /// Whether asking again for the same song could end better.
    pub fn worth_retrying(self) -> bool {
        matches!(
            self,
            Self::Offline | Self::Unexpected | Self::UnexpectedHost
        )
    }

    /// Whether the song is the problem, so that the next one may do better.
    pub fn is_about_the_song(self) -> bool {
        matches!(
            self,
            Self::BadId | Self::Unexpected | Self::UnexpectedHost | Self::Barred(_)
        )
    }
}

impl From<Failure> for StreamFault {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::RateLimited | Failure::Gate(GateError::CoolingDown) => Self::RateLimited,
            Failure::BotCheck => Self::BotCheck,
            // The second refusal has expired the session.
            Failure::Refused => Self::Expired,
            Failure::Offline => Self::Offline,
            Failure::Unexpected | Failure::PlayerUnexpected => Self::Unexpected,
            Failure::NoClientId => Self::NoClientId,
            Failure::Unsaved => Self::Unsaved,
            Failure::Superseded | Failure::Gate(GateError::Superseded) => Self::Superseded,
            Failure::Gate(GateError::Paused) => Self::Paused,
            Failure::UnexpectedHost => Self::UnexpectedHost,
            Failure::NoSongs => Self::NoSongs,
            Failure::Gone => Self::Barred(Unplayable::Gone),
            Failure::Barred(why) => Self::Barred(why),
        }
    }
}

/// All the UI may know. The wire shape is mirrored in `src/lib/ipc.ts`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// Rises with every change, so an older one can be dropped.
    pub revision: u64,
    pub account: AccountStatus,
    /// Who is signed in, once SoundCloud has said.
    pub name: Option<String>,
    /// Whether the sign-in is being checked.
    pub checking: bool,
    /// Why the latest check or sign-in failed. A fixed text.
    pub problem: Option<String>,
    pub gate: GateView,
}

/// One opening of the login window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoginAttempt(u64);

/// Why a check gave nothing. Fixed texts only: they reach the UI.
#[derive(Debug, Clone, Copy, PartialEq, thiserror::Error)]
enum Failure {
    #[error("SoundCloud asked Lumen to slow down")]
    RateLimited,
    #[error("SoundCloud asked for a check that Lumen cannot pass")]
    BotCheck,
    #[error("SoundCloud refused the sign-in")]
    Refused,
    #[error("Lumen could not reach SoundCloud")]
    Offline,
    #[error("SoundCloud did not answer as expected")]
    Unexpected,
    #[error("Lumen could not read SoundCloud's web player, so it may need an update")]
    NoClientId,
    #[error("Lumen could not save the SoundCloud sign-in")]
    Unsaved,
    /// The web player's pages, read for its id, did not answer as expected.
    #[error("SoundCloud did not answer as expected")]
    PlayerUnexpected,
    /// The session was replaced or removed meanwhile.
    #[error("the SoundCloud sign-in changed")]
    Superseded,
    #[error("{0}")]
    Gate(GateError),
    /// The track or one of its addresses is not there.
    #[error("the song is not on SoundCloud any more")]
    Gone,
    #[error("{}", barred(.0))]
    Barred(Unplayable),
    #[error("the audio was on an unexpected server")]
    UnexpectedHost,
    #[error("SoundCloud gave none of the songs asked for")]
    NoSongs,
}

impl Failure {
    /// What the UI says about it. The gate's notice and the account's state
    /// already tell the rest.
    fn problem(self) -> Option<String> {
        match self {
            Self::Offline
            | Self::Unexpected
            | Self::PlayerUnexpected
            | Self::NoClientId
            | Self::Unsaved => Some(self.to_string()),
            Self::RateLimited
            | Self::BotCheck
            | Self::Refused
            | Self::Superseded
            | Self::Gone
            | Self::Barred(_)
            | Self::UnexpectedHost
            | Self::NoSongs
            | Self::Gate(_) => None,
        }
    }
}

/// Up to `limit_ms` milliseconds, picked by the clock's varying number.
fn random_wait(raw: u64, limit_ms: u64) -> Duration {
    // In microseconds, so that a coarse clock still gives every millisecond.
    Duration::from_millis(raw / 1_000 % limit_ms)
}

/// One sequence of requests: the login it runs for, and whether anyone still
/// wants its answer.
#[derive(Clone, Copy)]
struct Run<'a> {
    generation: u64,
    wanted: &'a (dyn Fn() -> bool + Send + Sync),
    /// Whether it asks about one song, which may be gone.
    song: bool,
    /// Whether it asks for several songs by id, which may all be gone.
    several: bool,
}

fn songs(body: &str) -> Option<Results> {
    search::parse(body, web::SEARCH_PAGE)
}

impl From<Failure> for ServiceError {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::RateLimited => Self::RateLimited,
            Failure::BotCheck => Self::Blocked,
            // The second refusal has expired the session.
            Failure::Refused => Self::Expired,
            Failure::Offline => Self::Offline,
            Failure::Unexpected => Self::Unexpected,
            Failure::PlayerUnexpected | Failure::NoClientId => Self::NoClientId,
            Failure::Unsaved => Self::Unsaved,
            Failure::Superseded => Self::Gate(GateError::Superseded),
            Failure::Gate(refused) => Self::Gate(refused),
            // Only the requests for songs can say these.
            Failure::Gone | Failure::Barred(_) | Failure::UnexpectedHost | Failure::NoSongs => {
                Self::Unexpected
            }
        }
    }
}

/// What a public request gave.
enum Page {
    Body(String),
    Redirect(String),
    /// One bundle that could not be had; another may do.
    Broken,
}

/// Which public page is asked for, which decides what a refusal means.
#[derive(Clone, Copy)]
enum Public {
    /// soundcloud.com itself: a refusal is a block.
    Home,
    Bundle,
}

impl Public {
    fn judge(self, from: &str, reply: Response) -> (Verdict, Result<Page, Failure>) {
        // Neutral when it worked: only the signed-in reply is progress, or a
        // scrape would wipe the backoff between two tries.
        match (self, reply.status) {
            (Self::Home, 200) if scrape::bundle_urls(&reply.body).is_empty() => {
                (Verdict::Failure, Err(Failure::NoClientId))
            }
            (_, 200) => (Verdict::Neutral, Ok(Page::Body(reply.body))),
            (_, 301 | 302 | 303 | 307 | 308) => {
                let location = reply.location.unwrap_or_default();
                match web::redirect_target(from, &location) {
                    Some(target) => (Verdict::Neutral, Ok(Page::Redirect(target))),
                    None => (Verdict::Failure, Err(Failure::Unexpected)),
                }
            }
            // No token went with it, so it says nothing about the login.
            (Self::Home, 401 | 403) => (Verdict::BotCheck, Err(Failure::BotCheck)),
            (Self::Bundle, 401 | 403) | (Self::Home, _) => {
                (Verdict::Failure, Err(Failure::Unexpected))
            }
            (Self::Bundle, _) => (Verdict::Failure, Ok(Page::Broken)),
        }
    }
}

/// Held briefly, and while anything is stored, so a late reply stores nothing.
#[derive(Default)]
struct Inner {
    /// Rises when a login or a disconnect makes a running check stale.
    generation: u64,
    attempts: u64,
    /// The login attempt that may still finish.
    pending: Option<LoginAttempt>,
    revision: u64,
    checking: bool,
    problem: Option<String>,
    /// SoundCloud refused the stored session. Remembered here as well, in case
    /// that cannot be saved.
    rejected: bool,
    /// Whether the stored session may be sent, as of the latest change. `None`
    /// until it has been read.
    signed_in: Option<bool>,
    /// What recent searches found, for the login of one generation.
    searches: SearchCache<u64>,
}

type Announce = Box<dyn Fn(Status) + Send + Sync>;

pub struct SoundCloud<S, T, C> {
    secrets: ChunkedSecret<S>,
    transport: T,
    clock: C,
    gate: Gate<C>,
    /// Held for a whole check, so there is one request sequence.
    turn: tokio::sync::Mutex<()>,
    inner: Mutex<Inner>,
    announce: Announce,
    /// Rises with every change, for whoever waits on one.
    changes: watch::Sender<u64>,
    /// Where radio answers are kept, once the library is open.
    radios: OnceLock<Arc<Library>>,
    /// Held while a radio is written or all are dropped.
    radio_writes: Mutex<()>,
}

impl<S: SecretStore, T: Transport, C: GateClock + Clone> SoundCloud<S, T, C> {
    /// Sends nothing.
    pub fn new(
        secrets: S,
        transport: T,
        clock: C,
        gate_state: PathBuf,
        announce: impl Fn(Status) + Send + Sync + 'static,
    ) -> Self {
        Self {
            secrets: ChunkedSecret::new(secrets),
            transport,
            gate: Gate::new(clock.clone(), gate_state),
            clock,
            turn: Default::default(),
            inner: Default::default(),
            announce: Box::new(announce),
            changes: watch::Sender::new(0),
            radios: OnceLock::new(),
            radio_writes: Mutex::default(),
        }
    }

    /// Told of every change, as when a cool-down ends.
    pub fn watch(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// Names the sign-in: it differs after a login or a disconnect.
    pub fn generation(&self) -> u64 {
        self.lock().generation
    }

    pub fn status(&self) -> Status {
        self.snapshot(&self.lock())
    }

    /// Starts a login. An earlier one still open can no longer finish.
    pub fn begin_login(&self) -> LoginAttempt {
        let mut inner = self.lock();
        inner.attempts += 1;
        let attempt = LoginAttempt(inner.attempts);
        inner.pending = Some(attempt);
        attempt
    }

    /// Stores the captured session. False when the attempt is no longer the
    /// current one.
    pub fn complete_login(
        &self,
        attempt: LoginAttempt,
        session: &Session,
    ) -> Result<bool, SecretError> {
        let mut inner = self.lock();
        if inner.pending != Some(attempt) {
            return Ok(false);
        }
        // The id is public and belongs to the web player, not to a login.
        let client_id = self.stored().and_then(|old| old.client_id);
        self.save(&Session {
            client_id,
            ..session.clone()
        })?;
        self.replaced(&mut inner);
        drop(inner);
        self.forget_radios();
        Ok(true)
    }

    /// Says why the login of `attempt` gave no session, if it is still the
    /// current one, and tells whether it was.
    pub fn fail_login(&self, attempt: LoginAttempt, message: &str) -> bool {
        let mut inner = self.lock();
        let current = inner.pending == Some(attempt);
        if current {
            inner.problem = Some(message.to_owned());
            self.changed(&mut inner);
        }
        current
    }

    /// Forgets the session and cancels a login or a check in progress. A
    /// cool-down or pause stays.
    pub fn disconnect(&self) -> Result<(), SecretError> {
        let mut inner = self.lock();
        let cleared = self.secrets.clear();
        self.replaced(&mut inner);
        drop(inner);
        self.forget_radios();
        cleared
    }

    /// Ends a pause. Sends nothing and keeps a running cool-down.
    pub fn resume(&self) {
        let mut inner = self.lock();
        self.gate.resume();
        self.changed(&mut inner);
    }

    /// Asks SoundCloud who is signed in, which also proves that the session
    /// works. Sends nothing without a usable session.
    pub async fn check(&self) {
        let _turn = self.turn.lock().await;
        let generation = {
            let mut inner = self.lock();
            if self.usable(&inner).is_none() {
                return;
            }
            inner.checking = true;
            inner.problem = None;
            self.changed(&mut inner);
            inner.generation
        };
        let run = Run {
            generation,
            wanted: &|| true,
            song: false,
            several: false,
        };
        let outcome = self.verify(run).await;
        let mut inner = self.lock();
        // A login or a disconnect has said how things stand since.
        if inner.generation != generation {
            return;
        }
        inner.checking = false;
        inner.problem = outcome.err().and_then(Failure::problem);
        self.changed(&mut inner);
    }

    /// Waits for a cool-down to end, if one is running, and says so. Sends
    /// nothing.
    pub async fn watch_cooldown(&self) {
        let mut waited = false;
        while let GateView::CoolingDown { until_ms } = self.gate.view() {
            self.gate.nap_until(until_ms).await;
            waited = true;
        }
        if waited {
            self.changed(&mut self.lock());
        }
    }

    /// Whether a song may be asked for before its turn: signed in, and the gate
    /// open. The stored session is read only after a change, so this is cheap to
    /// ask often.
    pub fn open(&self) -> bool {
        let mut inner = self.lock();
        let signed_in = match inner.signed_in {
            Some(known) => known,
            None => {
                let known = self.usable(&inner).is_some();
                *inner.signed_in.insert(known)
            }
        };
        signed_in && self.gate.view() == GateView::Ready
    }

    /// Announces the end of every cool-down, also one that a song's requests
    /// ran into, for as long as the service lives. Sends nothing.
    pub async fn follow_cooldowns(&self) {
        let mut changes = self.watch();
        loop {
            changes.borrow_and_update();
            if matches!(self.gate.view(), GateView::CoolingDown { .. }) {
                self.watch_cooldown().await;
            } else if changes.changed().await.is_err() {
                return;
            }
        }
    }

    /// What a recent search for `query` found. While nothing may be sent,
    /// nothing is shown either: the error says why.
    pub fn cached_results(&self, query: &str) -> Result<Option<Parsed>, ServiceError> {
        let mut inner = self.lock();
        self.ready(&mut inner)?;
        let now = self.gate.monotonic();
        let generation = inner.generation;
        inner.searches.follow(generation);
        Ok(inner.searches.get(query, SearchKind::Songs, now))
    }

    /// The songs matching `query`. Sends nothing if the query is blank, the
    /// answer is cached or `wanted` says no once it is this search's turn, and
    /// nothing more once it says no.
    pub async fn search_results(
        &self,
        query: &str,
        wanted: impl Fn() -> bool + Send + Sync,
    ) -> Result<Parsed, ServiceError> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Parsed::NoResults);
        }
        if let Some(found) = self.cached_results(query)? {
            return Ok(found);
        }
        let _turn = self.turn.lock().await;
        if !wanted() {
            return Err(GateError::Superseded.into());
        }
        // The same query may have been answered while this one waited.
        if let Some(found) = self.cached_results(query)? {
            return Ok(found);
        }
        let run = Run {
            generation: self.lock().generation,
            wanted: &wanted,
            song: false,
            several: false,
        };
        let outcome = self.find(run, query).await;
        let mut inner = self.lock();
        // An answer that was paid for is kept, wanted or not.
        if let Ok(found) = &outcome {
            let now = self.gate.monotonic();
            inner
                .searches
                .put(run.generation, query, SearchKind::Songs, found.clone(), now);
        }
        // The requests may have changed the gate or ended the session.
        self.changed(&mut inner);
        drop(inner);
        Ok(outcome?)
    }

    /// The login a stream may be asked for with now. Sends nothing.
    pub fn ready_login(&self) -> Result<u64, StreamFault> {
        let inner = self.lock();
        match self.stored() {
            None => Err(StreamFault::Disconnected),
            Some(session) if session.expired || inner.rejected => Err(StreamFault::Expired),
            Some(_) => match self.gate.view() {
                GateView::Ready => Ok(inner.generation),
                GateView::CoolingDown { .. } => Err(StreamFault::RateLimited),
                GateView::Paused { .. } => Err(StreamFault::Paused),
            },
        }
    }

    /// Counts a failure no request showed the gate, as when a stream keeps
    /// failing to play. Sends nothing.
    pub fn count_failure(&self) {
        let mut inner = self.lock();
        self.gate.count_failure();
        self.changed(&mut inner);
    }

    /// The audio of the song `id`. Sends nothing without a usable session, or
    /// if `wanted` says no once it is this request's turn, and nothing more
    /// once it says no.
    pub async fn stream(
        &self,
        id: &str,
        wanted: impl Fn() -> bool + Send + Sync,
    ) -> Result<Stream, StreamFault> {
        let number = Some(id)
            .filter(|id| id.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|id| id.parse::<u64>().ok())
            .ok_or(StreamFault::BadId)?;
        let generation = self.ready_login()?;
        let _turn = self.turn.lock().await;
        if !wanted() {
            return Err(StreamFault::Superseded);
        }
        let run = Run {
            generation,
            wanted: &wanted,
            song: true,
            several: false,
        };
        let outcome = self.audio(run, number).await;
        // The requests may have changed the gate or ended the session.
        self.changed(&mut self.lock());
        Ok(outcome?)
    }

    /// The song's reply names the addresses to ask; the first that is there
    /// gives the audio.
    async fn audio(&self, run: Run<'_>, id: u64) -> Result<Stream, Failure> {
        let mut session = self.session_of(run.generation)?;
        if session.client_id.is_none() {
            self.renew_client_id(run, &mut session).await?;
        }
        let request = |session: &Session, client_id: &str| web::track(session, client_id, id);
        let parse = |body: &str| stream::candidates(body, id);
        let candidates = self.signed(run, &mut session, &request, &parse).await?;
        let candidates = candidates.map_err(Failure::Barred)?;
        for address in candidates {
            let request =
                |session: &Session, client_id: &str| web::media(session, client_id, &address);
            match self.ask(run, &session, &request, &stream::link).await {
                // The sign-in and the id have just worked, so a refusal is
                // about this address: the other form may still be had.
                Err(Failure::Gone | Failure::Refused) => continue,
                Err(other) => return Err(other),
                Ok(link) => {
                    let url = stream::audio_address(&link).ok_or(Failure::UnexpectedHost)?;
                    return Ok(Stream {
                        expires_at: stream::expiry(&url, self.clock.wall_ms()),
                        headers: vec![("user-agent".to_owned(), session.user_agent)],
                        url,
                    });
                }
            }
        }
        Err(Failure::Barred(Unplayable::Refused))
    }

    /// The session, if a search may be sent now.
    fn ready(&self, inner: &mut Inner) -> Result<(), ServiceError> {
        let refused = match self.stored() {
            None => ServiceError::Disconnected,
            Some(session) if session.expired || inner.rejected => ServiceError::Expired,
            Some(_) => {
                return match self.gate.view() {
                    GateView::Ready => Ok(()),
                    GateView::CoolingDown { .. } => Err(GateError::CoolingDown.into()),
                    GateView::Paused { .. } => Err(GateError::Paused.into()),
                };
            }
        };
        inner.searches.clear();
        Err(refused)
    }

    async fn find(&self, run: Run<'_>, query: &str) -> Result<Parsed, Failure> {
        let mut session = self.session_of(run.generation)?;
        if session.client_id.is_none() {
            self.renew_client_id(run, &mut session).await?;
        }
        let request = |session: &Session, id: &str| web::search(session, id, query);
        let found = self.signed(run, &mut session, &request, &songs).await?;
        Ok(if found.is_empty() {
            Parsed::NoResults
        } else {
            Parsed::Found(Box::new(found))
        })
    }

    /// The stored session, if it is still the one of `generation`.
    fn session_of(&self, generation: u64) -> Result<Session, Failure> {
        let inner = self.lock();
        if inner.generation != generation {
            return Err(Failure::Superseded);
        }
        self.usable(&inner).ok_or(Failure::Superseded)
    }

    async fn verify(&self, run: Run<'_>) -> Result<(), Failure> {
        let mut session = self.session_of(run.generation)?;
        if session.client_id.is_none() {
            self.renew_client_id(run, &mut session).await?;
        }
        let profile = self
            .signed(run, &mut session, &web::me, &web::parse_me)
            .await?;
        self.keep_profile(run.generation, profile)
    }

    fn keep_profile(&self, generation: u64, profile: Profile) -> Result<(), Failure> {
        self.update(generation, |session| session.profile = Some(profile))
    }

    /// Looks the web player's id up and keeps it.
    async fn renew_client_id(&self, run: Run<'_>, session: &mut Session) -> Result<(), Failure> {
        let found = self.scrape(run, session).await;
        let found = found.map_err(|failure| match failure {
            Failure::Unexpected => Failure::PlayerUnexpected,
            other => other,
        })?;
        if session.client_id.as_ref() != Some(&found) {
            self.update(run.generation, |stored| {
                stored.client_id = Some(found.clone())
            })?;
            session.client_id = Some(found);
        }
        Ok(())
    }

    /// Reads the home page, then its bundles from last to first until one holds
    /// an id: it usually sits in one of the last.
    async fn scrape(&self, run: Run<'_>, session: &Session) -> Result<String, Failure> {
        let home = self
            .page(run, session, web::HOME_URL, Public::Home)
            .await?
            .ok_or(Failure::Unexpected)?;
        // A query string match can be another service's id.
        let mut fallback = None;
        let mut broken = 0;
        let bundles = scrape::bundle_urls(&home);
        for url in bundles.iter().rev().take(scrape::MAX_BUNDLES) {
            let page = self.page(run, session, url.as_str(), Public::Bundle);
            let Some(script) = page.await? else {
                broken += 1;
                if broken == MAX_BROKEN_BUNDLES {
                    return Err(Failure::Unexpected);
                }
                continue;
            };
            broken = 0;
            match scrape::client_id(&script) {
                Some(Found::Key(id)) => return Ok(id),
                Some(Found::Query(id)) => {
                    fallback.get_or_insert(id);
                }
                None => {}
            }
        }
        fallback.ok_or(Failure::NoClientId)
    }

    /// One public page, following its redirects. `None` for a broken bundle.
    async fn page(
        &self,
        run: Run<'_>,
        session: &Session,
        url: &str,
        kind: Public,
    ) -> Result<Option<String>, Failure> {
        let mut url = url.to_owned();
        for _ in 0..=MAX_REDIRECTS {
            let request = web::page(session, &url);
            let judge = |reply| kind.judge(&url, reply);
            match self.send(run, request, judge).await? {
                Page::Body(body) => return Ok(Some(body)),
                Page::Broken => return Ok(None),
                Page::Redirect(target) => url = target,
            }
        }
        Err(Failure::Unexpected)
    }

    /// One request as the signed-in user. A 401 or 403 looks the id up again and
    /// asks once more; a second refusal expires the session.
    async fn signed<R, F, P>(
        &self,
        run: Run<'_>,
        session: &mut Session,
        request: &F,
        parse: &P,
    ) -> Result<R, Failure>
    where
        F: Fn(&Session, &str) -> Request + Sync,
        P: Fn(&str) -> Option<R> + Sync,
    {
        match self.ask(run, session, request, parse).await {
            Err(Failure::Refused) => {}
            other => return other,
        }
        let jitter = random_wait(self.clock.jitter(), 1_000);
        self.clock.sleep(RETRY_PAUSE + jitter).await;
        self.renew_client_id(run, session).await?;
        let again = self.ask(run, session, request, parse).await;
        if matches!(again, Err(Failure::Refused)) {
            self.expire(run.generation);
        }
        again
    }

    async fn ask<R, F, P>(
        &self,
        run: Run<'_>,
        session: &Session,
        request: &F,
        parse: &P,
    ) -> Result<R, Failure>
    where
        F: Fn(&Session, &str) -> Request + Sync,
        P: Fn(&str) -> Option<R> + Sync,
    {
        let client_id = session.client_id.as_deref().ok_or(Failure::NoClientId)?;
        let judge = |reply: Response| match reply.status {
            200 => match parse(&reply.body) {
                Some(parsed) => (Verdict::Success, Ok(parsed)),
                None if web::names_a_captcha(&reply.body) => {
                    (Verdict::BotCheck, Err(Failure::BotCheck))
                }
                // Neither progress nor a failure: what is asked next tells.
                None if run.several && pages::names_nothing(&reply.body) => {
                    (Verdict::Neutral, Err(Failure::NoSongs))
                }
                None => (Verdict::Failure, Err(Failure::Unexpected)),
            },
            401 | 403 => (Verdict::Rejected, Err(Failure::Refused)),
            // The song is the problem, not SoundCloud.
            404 if run.song => (Verdict::Neutral, Err(Failure::Gone)),
            _ => (Verdict::Failure, Err(Failure::Unexpected)),
        };
        self.send(run, request(session, client_id), judge).await
    }

    /// Sends one request through the gate. A bot check and a 429 are read here;
    /// `judge` reads every other reply.
    async fn send<R>(
        &self,
        run: Run<'_>,
        request: Request,
        judge: impl FnOnce(Response) -> (Verdict, Result<R, Failure>),
    ) -> Result<R, Failure> {
        let current = || {
            // The lock is given up before the caller is asked.
            let same = self.lock().generation == run.generation;
            same && (run.wanted)()
        };
        let work = || async {
            let jitter = random_wait(self.clock.jitter(), JITTER_MS);
            if !jitter.is_zero() {
                self.clock.sleep(jitter).await;
            }
            if !current() {
                return (Verdict::Neutral, Err(Failure::Superseded));
            }
            match self.transport.get(request).await {
                // Nothing reached SoundCloud.
                Err(TransportError::Connect) => (Verdict::Neutral, Err(Failure::Offline)),
                Err(TransportError::Timeout | TransportError::Other) => {
                    (Verdict::Failure, Err(Failure::Offline))
                }
                Ok(reply) if web::is_bot_check(&reply) => {
                    (Verdict::BotCheck, Err(Failure::BotCheck))
                }
                Ok(reply) if reply.status == 429 => {
                    let retry_after = reply.retry_after;
                    let verdict = Verdict::RateLimited { retry_after };
                    (verdict, Err(Failure::RateLimited))
                }
                Ok(reply) => judge(reply),
            }
        };
        match self.gate.run(Kind::Api, current, work).await {
            Ok(sent) => sent,
            Err(GateError::Superseded) => Err(Failure::Superseded),
            Err(refused) => Err(Failure::Gate(refused)),
        }
    }

    /// Marks the session as refused. It is not sent again, even if that cannot
    /// be saved.
    fn expire(&self, generation: u64) {
        let mut inner = self.lock();
        if inner.generation != generation {
            return;
        }
        inner.rejected = true;
        if let Some(session) = self.stored()
            && self.save(&session.into_expired()).is_err()
        {
            self.gate.pause(PauseReason::ExpiryUnsaved);
        }
    }

    /// Changes the stored session, if it is still the one of `generation`.
    fn update(&self, generation: u64, change: impl FnOnce(&mut Session)) -> Result<(), Failure> {
        let inner = self.lock();
        if inner.generation != generation {
            return Err(Failure::Superseded);
        }
        let mut session = self.usable(&inner).ok_or(Failure::Superseded)?;
        change(&mut session);
        self.save(&session).map_err(|_| Failure::Unsaved)
    }

    /// A login or a disconnect: what ran for the earlier session is stale.
    fn replaced(&self, inner: &mut Inner) {
        inner.generation += 1;
        inner.pending = None;
        inner.rejected = false;
        inner.checking = false;
        inner.problem = None;
        self.changed(inner);
    }

    /// Announces how things stand. Called under the lock, so announcements
    /// arrive in the order the changes happened.
    fn changed(&self, inner: &mut Inner) {
        inner.revision += 1;
        let status = self.snapshot(inner);
        inner.signed_in = Some(status.account == AccountStatus::Connected);
        (self.announce)(status);
        self.changes.send_replace(inner.revision);
    }

    fn snapshot(&self, inner: &Inner) -> Status {
        let session = self.stored();
        let account = match &session {
            Some(session) if session.expired || inner.rejected => AccountStatus::Expired,
            Some(_) => AccountStatus::Connected,
            None => AccountStatus::Disconnected,
        };
        let name = session
            .filter(|_| account == AccountStatus::Connected)
            .and_then(|session| session.profile)
            .map(|profile| profile.name);
        Status {
            revision: inner.revision,
            account,
            name,
            checking: inner.checking,
            problem: inner.problem.clone(),
            gate: self.gate.view(),
        }
    }

    /// The stored session, if there is a readable one.
    fn stored(&self) -> Option<Session> {
        let bytes = self.secrets.load().ok()??;
        serde_json::from_slice(&bytes).ok()
    }

    /// The stored session, if it may be sent.
    fn usable(&self, inner: &Inner) -> Option<Session> {
        self.stored()
            .filter(|session| !session.expired && !inner.rejected)
    }

    fn save(&self, session: &Session) -> Result<(), SecretError> {
        // The error is dropped: it could quote the content.
        let bytes = serde_json::to_vec(session).map_err(|_| SecretError::Store)?;
        self.secrets.save(&bytes)
    }

    /// A panic elsewhere must not lock the account for good.
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use tokio::task::yield_now;

    use super::*;
    use crate::catalog::{Results, SearchKind};
    use crate::secrets::fake::MemoryStore;
    use crate::sources::Source;
    use crate::sources::soundcloud::search::fake as found;
    use crate::sources::soundcloud::session::fake::{TOKEN, session};
    use crate::sources::youtube::testing::{FakeClock, FakeTransport, TempDir};

    const NOW: u64 = 1_700_000_000_000;
    // Fake 32 character ids. Real ones never appear in this repository.
    const ID: &str = "FAKEaaaaFAKEaaaaFAKEaaaaFAKE0001";
    const NEW_ID: &str = "FAKEbbbbFAKEbbbbFAKEbbbbFAKE0002";
    const HOME: &str = "https://soundcloud.com/";
    const ME: &str = "https://api-v2.soundcloud.com/me?client_id=";

    type Service = SoundCloud<MemoryStore, FakeTransport, FakeClock>;

    struct Fixture {
        dir: TempDir,
        clock: FakeClock,
        transport: FakeTransport,
        store: MemoryStore,
        seen: Arc<Mutex<Vec<Status>>>,
        service: Arc<Service>,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = TempDir::new();
            let clock = FakeClock::at(NOW);
            let transport = FakeTransport::default();
            let store = MemoryStore::default();
            let seen = Arc::default();
            let service = Arc::new(Self::build(&dir, &clock, &transport, &store, &seen));
            Self {
                dir,
                clock,
                transport,
                store,
                seen,
                service,
            }
        }

        fn build(
            dir: &TempDir,
            clock: &FakeClock,
            transport: &FakeTransport,
            store: &MemoryStore,
            seen: &Arc<Mutex<Vec<Status>>>,
        ) -> Service {
            let seen = Arc::clone(seen);
            SoundCloud::new(
                store.clone(),
                transport.clone(),
                clock.clone(),
                dir.path().join("soundcloud-gate.json"),
                move |status| seen.lock().unwrap().push(status),
            )
        }

        /// The app started again on the same disk and Credential Manager.
        fn restart(&self) -> Service {
            Self::build(
                &self.dir,
                &self.clock,
                &self.transport,
                &self.store,
                &self.seen,
            )
        }

        fn log_in(&self) {
            let attempt = self.service.begin_login();
            let done = self.service.complete_login(attempt, &session(TOKEN));
            assert_eq!(done, Ok(true));
        }

        /// Signed in and checked once, so the id is known. Three requests.
        async fn connected() -> Self {
            let f = Self::new();
            f.log_in();
            f.scrape(ID);
            f.reply(200, ME_BODY);
            f.service.check().await;
            assert_eq!(f.transport.sent(), 3);
            f
        }

        fn answer(&self, response: Response) {
            self.transport.answer(Ok(response));
        }

        fn reply(&self, status: u16, body: &str) {
            self.answer(Response {
                status,
                body: body.to_owned(),
                ..Response::default()
            });
        }

        fn redirect(&self, location: &str) {
            self.answer(Response {
                status: 302,
                location: Some(location.to_owned()),
                ..Response::default()
            });
        }

        fn too_many(&self, retry_after: &str) {
            self.answer(Response {
                status: 429,
                retry_after: Some(retry_after.to_owned()),
                ..Response::default()
            });
        }

        /// A home page with one bundle, which holds `id`.
        fn scrape(&self, id: &str) {
            self.reply(200, &home(1));
            self.reply(200, &keyed(id));
        }

        fn stored(&self) -> Option<Session> {
            let bytes = ChunkedSecret::new(self.store.clone()).load().unwrap()?;
            Some(serde_json::from_slice(&bytes).unwrap())
        }

        /// The addresses sent after the first `skip`.
        fn urls_after(&self, skip: usize) -> Vec<String> {
            self.transport.urls().split_off(skip)
        }

        /// Whether each request carried the token.
        fn signed(&self) -> Vec<bool> {
            let headers = self.transport.headers();
            headers
                .iter()
                .map(|headers| headers.iter().any(|(name, _)| *name == "authorization"))
                .collect()
        }
    }

    const ME_BODY: &str = r#"{"id": 42, "username": "Test Listener"}"#;

    fn bundle(nth: usize) -> String {
        format!("https://a-v2.sndcdn.com/assets/{nth}-fake.js")
    }

    /// A home page that lists this many bundles.
    fn home(bundles: usize) -> String {
        (0..bundles)
            .map(|nth| format!(r#"<script crossorigin src="{}"></script>"#, bundle(nth)))
            .collect()
    }

    fn keyed(id: &str) -> String {
        format!(r#"e={{client_id:"{id}"}}"#)
    }

    fn paused(reason: PauseReason) -> GateView {
        GateView::Paused { reason }
    }

    #[test]
    fn the_random_wait_varies_although_windows_counts_in_steps_of_100_ns() {
        // The system clock's number: nanoseconds, always a multiple of 100.
        let waits: std::collections::BTreeSet<_> = (0..10_000)
            .map(|tick| random_wait(tick * 100, 500))
            .collect();

        assert!(waits.len() > 400, "only {}", waits.len());
        assert!(waits.iter().all(|wait| *wait < Duration::from_millis(500)));
    }

    #[test]
    fn nobody_is_connected_at_first() {
        let f = Fixture::new();

        let status = f.service.status();

        assert_eq!(status.account, AccountStatus::Disconnected);
        assert_eq!(
            (status.name, status.checking, status.problem),
            (None, false, None)
        );
        assert_eq!(status.gate, GateView::Ready);
        assert_eq!(f.transport.sent(), 0);
    }

    #[tokio::test]
    async fn a_check_finds_the_id_in_the_last_bundle_and_says_who_is_signed_in() {
        let f = Fixture::new();
        f.log_in();
        f.reply(200, &home(3));
        f.reply(200, &keyed(ID));
        f.reply(200, ME_BODY);

        f.service.check().await;

        assert_eq!(
            f.transport.urls(),
            [HOME.to_owned(), bundle(2), format!("{ME}{ID}")]
        );
        assert_eq!(f.transport.methods(), ["GET", "GET", "GET"]);
        assert_eq!(f.signed(), [false, false, true]);
        let status = f.service.status();
        assert_eq!(status.account, AccountStatus::Connected);
        assert_eq!(status.name.as_deref(), Some("Test Listener"));
        assert_eq!((status.checking, status.problem), (false, None));
        let stored = f.stored().unwrap();
        assert_eq!(stored.client_id.as_deref(), Some(ID));
        let profile = Profile {
            id: 42,
            name: "Test Listener".to_owned(),
        };
        assert_eq!(stored.profile, Some(profile));
        // Said while checking, and again at the end, in order.
        let seen = f.seen.lock().unwrap();
        assert!(seen.iter().any(|status| status.checking));
        assert_eq!(seen.last(), Some(&f.service.status()));
        assert!(seen.is_sorted_by(|a, b| a.revision < b.revision));
    }

    #[tokio::test]
    async fn requests_are_spaced_apart() {
        let f = Fixture::connected().await;

        assert_eq!(f.clock.slept(), [Duration::from_secs(1); 2]);
    }

    #[tokio::test]
    async fn the_connection_survives_a_restart_without_a_request() {
        let f = Fixture::connected().await;

        let status = f.restart().status();

        assert_eq!(status.account, AccountStatus::Connected);
        assert_eq!(status.name.as_deref(), Some("Test Listener"));
        assert_eq!(f.transport.sent(), 3);
    }

    #[tokio::test]
    async fn a_found_id_is_not_scraped_again_not_even_after_a_new_login() {
        let f = Fixture::connected().await;
        f.log_in();
        assert_eq!(f.service.status().name, None);
        f.reply(200, ME_BODY);

        f.service.check().await;

        assert_eq!(f.urls_after(3), [format!("{ME}{ID}")]);
    }

    #[tokio::test]
    async fn a_401_rescrapes_once_then_expires_the_session() {
        let f = Fixture::connected().await;
        f.reply(401, "");
        f.scrape(NEW_ID);
        f.reply(401, "");

        f.service.check().await;

        assert_eq!(
            f.urls_after(3),
            [
                format!("{ME}{ID}"),
                HOME.to_owned(),
                bundle(0),
                format!("{ME}{NEW_ID}")
            ]
        );
        let status = f.service.status();
        assert_eq!(status.account, AccountStatus::Expired);
        assert_eq!((status.name, status.problem), (None, None));
        assert_eq!(status.gate, GateView::Ready);
        let stored = f.stored().unwrap();
        assert!(stored.expired);
        assert_eq!(stored.oauth_token, "");

        // Nothing more is sent, also after a restart.
        f.service.check().await;
        let restarted = f.restart();
        restarted.check().await;
        assert_eq!(restarted.status().account, AccountStatus::Expired);
        assert_eq!(f.transport.sent(), 7);
    }

    #[tokio::test]
    async fn a_new_id_that_works_keeps_the_session() {
        for refusal in [401, 403] {
            let f = Fixture::connected().await;
            f.reply(refusal, "");
            f.scrape(NEW_ID);
            f.reply(200, ME_BODY);

            f.service.check().await;

            assert_eq!(f.service.status().account, AccountStatus::Connected);
            assert_eq!(f.stored().unwrap().client_id.as_deref(), Some(NEW_ID));
            assert_eq!(f.transport.sent(), 7);
            // A pause before the one retry.
            assert!(f.clock.slept().contains(&Duration::from_secs(2)));
        }
    }

    #[tokio::test]
    async fn a_failed_rescrape_keeps_the_session_and_says_why() {
        let f = Fixture::connected().await;
        f.reply(401, "");
        f.transport.answer(Err(TransportError::Connect));

        f.service.check().await;

        let status = f.service.status();
        assert_eq!(status.account, AccountStatus::Connected);
        assert_eq!(
            status.problem.as_deref(),
            Some("Lumen could not reach SoundCloud")
        );
        assert_eq!(f.transport.sent(), 5);
    }

    #[tokio::test]
    async fn a_429_cool_down_is_still_in_force_after_a_reload() {
        let f = Fixture::connected().await;
        f.too_many("600");

        f.service.check().await;

        let now = f.service.gate.now_ms();
        let cooling = GateView::CoolingDown {
            until_ms: now + 600_000,
        };
        let status = f.service.status();
        assert_eq!(status.gate, cooling);
        assert_eq!(status.account, AccountStatus::Connected);
        assert_eq!(status.problem, None);

        let restarted = f.restart();
        assert_eq!(restarted.status().gate, cooling);
        restarted.check().await;
        assert_eq!(f.transport.sent(), 4);
    }

    #[tokio::test]
    async fn a_service_is_open_while_signed_in_and_not_cooling_down() {
        let f = Fixture::new();
        assert!(!f.service.open());
        f.log_in();
        assert!(f.service.open());
        f.scrape(ID);
        f.too_many("90");
        f.service.check().await;
        assert!(!f.service.open());
        f.service.watch_cooldown().await;
        assert!(f.service.open());
        f.service.disconnect().unwrap();
        assert!(!f.service.open());
    }

    #[tokio::test]
    async fn the_end_of_a_later_cool_down_is_announced_too() {
        let f = Fixture::connected().await;
        let service = Arc::clone(&f.service);
        let watching = tokio::spawn(async move { service.follow_cooldowns().await });
        yield_now().await;
        f.too_many("90");

        f.service.check().await;
        for _ in 0..20 {
            yield_now().await;
        }

        let last = f.seen.lock().unwrap().last().unwrap().gate;
        assert_eq!(last, GateView::Ready);
        watching.abort();
    }

    #[tokio::test]
    async fn the_end_of_a_cool_down_is_announced() {
        let f = Fixture::connected().await;
        f.too_many("90");
        f.service.check().await;

        f.service.watch_cooldown().await;

        let seen = f.seen.lock().unwrap();
        assert_eq!(seen.last().unwrap().gate, GateView::Ready);
        // Waited out, and nothing sent.
        assert_eq!(f.transport.sent(), 4);
    }

    #[tokio::test]
    async fn a_bot_check_stops_everything_and_keeps_the_session() {
        let f = Fixture::connected().await;
        f.reply(
            403,
            r#"{"url":"https://geo.captcha-delivery.com/captcha/"}"#,
        );

        f.service.check().await;

        assert_eq!(f.service.status().gate, paused(PauseReason::BotCheck));
        assert_eq!(f.service.status().account, AccountStatus::Connected);
        f.service.check().await;
        let restarted = f.restart();
        restarted.check().await;
        assert_eq!(restarted.status().gate, paused(PauseReason::BotCheck));
        assert_eq!(f.transport.sent(), 4);

        restarted.resume();

        assert!(matches!(
            restarted.status().gate,
            GateView::CoolingDown { .. }
        ));
        assert_eq!(f.transport.sent(), 4);
    }

    #[tokio::test]
    async fn a_refused_public_page_is_a_block_that_says_nothing_about_the_login() {
        let f = Fixture::new();
        f.log_in();
        f.reply(403, "");

        f.service.check().await;

        assert_eq!(f.service.status().gate, paused(PauseReason::BotCheck));
        assert_eq!(f.service.status().account, AccountStatus::Connected);
        assert_eq!(f.transport.sent(), 1);
    }

    #[tokio::test]
    async fn a_public_redirect_is_followed_within_soundcloud_without_the_token() {
        let f = Fixture::new();
        f.log_in();
        f.redirect("https://www.soundcloud.com/");
        f.scrape(ID);
        f.reply(200, ME_BODY);

        f.service.check().await;

        assert_eq!(f.transport.urls()[1], "https://www.soundcloud.com/");
        assert_eq!(f.signed(), [false, false, false, true]);
        assert_eq!(f.service.status().problem, None);
    }

    #[tokio::test]
    async fn no_redirect_leads_away_and_none_takes_the_token_along() {
        let away = Fixture::new();
        away.log_in();
        away.redirect("https://evil.test/");
        away.service.check().await;
        assert_eq!(away.transport.sent(), 1);
        assert!(away.service.status().problem.is_some());

        let api = Fixture::connected().await;
        api.redirect("https://api-v2.soundcloud.com/elsewhere");
        api.service.check().await;
        assert_eq!(api.transport.sent(), 4);
        assert!(api.service.status().problem.is_some());
    }

    #[tokio::test]
    async fn endless_redirects_are_given_up() {
        let f = Fixture::new();
        f.log_in();
        for _ in 0..4 {
            f.redirect(HOME);
        }

        f.service.check().await;

        assert_eq!(f.transport.sent(), 4);
        assert!(f.service.status().problem.is_some());
    }

    #[tokio::test]
    async fn a_query_form_id_counts_only_when_no_bundle_has_the_key_form() {
        let f = Fixture::new();
        f.log_in();
        f.reply(200, &home(2));
        f.reply(200, &format!(r#"u="/x?client_id={NEW_ID}""#));
        f.reply(200, "console.log(1)");
        f.reply(200, ME_BODY);

        f.service.check().await;

        assert_eq!(f.urls_after(3), [format!("{ME}{NEW_ID}")]);
    }

    #[tokio::test]
    async fn at_most_twenty_bundles_are_fetched() {
        let f = Fixture::new();
        f.log_in();
        f.reply(200, &home(25));
        for _ in 0..20 {
            f.reply(200, "console.log(1)");
        }

        f.service.check().await;

        assert_eq!(f.transport.sent(), 21);
        let problem = f.service.status().problem.unwrap();
        assert!(problem.contains("web player"), "{problem}");
        assert_eq!(f.service.status().account, AccountStatus::Connected);
    }

    #[tokio::test]
    async fn three_failed_bundles_in_a_row_pause_the_service() {
        let f = Fixture::new();
        f.log_in();
        f.reply(200, &home(5));
        for status in [500, 404, 502] {
            f.reply(status, "");
        }

        f.service.check().await;

        assert_eq!(f.transport.sent(), 4);
        assert_eq!(
            f.service.status().gate,
            paused(PauseReason::RepeatedFailures)
        );
    }

    #[tokio::test]
    async fn disconnecting_forgets_the_session_and_a_late_reply_stores_nothing() {
        let f = Fixture::connected().await;
        let held = f.transport.hold();
        let service = Arc::clone(&f.service);
        let check = tokio::spawn(async move { service.check().await });
        while f.transport.sent() < 4 {
            yield_now().await;
        }

        f.service.disconnect().unwrap();
        held.send(Ok(Response {
            status: 200,
            body: ME_BODY.to_owned(),
            ..Response::default()
        }))
        .ok();
        check.await.unwrap();

        assert!(f.store.keys().is_empty());
        let status = f.service.status();
        assert_eq!(status.account, AccountStatus::Disconnected);
        assert_eq!((status.name.as_deref(), status.checking), (None, false));
        assert_eq!(f.seen.lock().unwrap().last(), Some(&status));
    }

    #[tokio::test]
    async fn only_the_latest_login_attempt_stores_a_session() {
        let f = Fixture::new();
        let first = f.service.begin_login();
        let second = f.service.begin_login();

        assert_eq!(f.service.complete_login(first, &session(TOKEN)), Ok(false));
        assert!(!f.service.fail_login(first, "no"));
        assert!(f.store.keys().is_empty());

        assert_eq!(f.service.complete_login(second, &session(TOKEN)), Ok(true));
        assert_eq!(f.service.complete_login(second, &session(TOKEN)), Ok(false));

        let cancelled = f.service.begin_login();
        f.service.disconnect().unwrap();
        assert_eq!(
            f.service.complete_login(cancelled, &session(TOKEN)),
            Ok(false)
        );
        assert!(f.store.keys().is_empty());
    }

    #[test]
    fn a_failed_login_says_why() {
        let f = Fixture::new();
        let attempt = f.service.begin_login();

        assert!(f.service.fail_login(attempt, "took too long"));

        assert_eq!(f.service.status().problem.as_deref(), Some("took too long"));
    }

    #[tokio::test]
    async fn an_expiry_that_cannot_be_saved_pauses_and_the_token_stays_unsent() {
        let f = Fixture::connected().await;
        f.reply(401, "");
        // The same id again, so nothing is saved before the expiry.
        f.scrape(ID);
        f.reply(401, "");
        *f.store.changes_left.lock().unwrap() = Some(0);

        f.service.check().await;

        assert_eq!(f.service.status().account, AccountStatus::Expired);
        assert_eq!(f.service.status().gate, paused(PauseReason::ExpiryUnsaved));
        f.service.resume();
        f.service.check().await;
        assert_eq!(f.transport.sent(), 7);
    }

    #[tokio::test]
    async fn the_status_holds_no_token_and_no_id() {
        let f = Fixture::connected().await;

        let seen = f.seen.lock().unwrap();
        let shown = serde_json::to_string(&*seen).unwrap();

        assert!(!shown.contains(TOKEN) && !shown.contains(ID), "{shown}");
        assert!(!shown.contains("FakeAgent"), "{shown}");
    }

    const SEARCH: &str = "https://api-v2.soundcloud.com/search/tracks?q=paper+lanterns&client_id=";

    /// Connected, with an answer of one song queued. Three requests so far.
    async fn searchable() -> Fixture {
        let f = Fixture::connected().await;
        f.reply(200, &one_song());
        f
    }

    fn one_song() -> String {
        found::reply(vec![found::track(1, "Paper Lanterns")])
    }

    async fn search(f: &Fixture, query: &str) -> Result<Parsed, ServiceError> {
        f.service.search_results(query, || true).await
    }

    fn titles(found: Result<Parsed, ServiceError>) -> Vec<String> {
        match found {
            Ok(Parsed::Found(found)) => found.songs.into_iter().map(|t| t.title).collect(),
            other => panic!("expected songs, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_search_is_one_signed_request_for_tracks() {
        let f = searchable().await;

        assert_eq!(
            titles(search(&f, " paper lanterns ").await),
            ["Paper Lanterns"]
        );

        let rest = "&limit=50&offset=0&linked_partitioning=1";
        assert_eq!(f.urls_after(3), [format!("{SEARCH}{ID}{rest}")]);
        assert_eq!(f.signed().last(), Some(&true));
        assert_eq!(f.transport.methods().last(), Some(&"GET"));
    }

    #[tokio::test]
    async fn a_repeated_search_sends_nothing() {
        let f = searchable().await;
        f.reply(200, &found::reply(vec![]));
        search(&f, "paper lanterns").await.unwrap();
        assert_eq!(search(&f, "zzz").await, Ok(Parsed::NoResults));

        assert_eq!(titles(search(&f, " PAPER Lanterns ").await).len(), 1);
        assert_eq!(search(&f, "zzz").await, Ok(Parsed::NoResults));
        assert!(matches!(f.service.cached_results("zzz"), Ok(Some(_))));
        assert_eq!(f.service.cached_results("unseen"), Ok(None));

        assert_eq!(f.transport.sent(), 5);
    }

    #[tokio::test]
    async fn a_first_search_looks_the_id_up_before_it_asks() {
        let f = Fixture::new();
        f.log_in();
        f.scrape(ID);
        f.reply(200, &one_song());

        assert_eq!(titles(search(&f, "paper lanterns").await).len(), 1);

        assert_eq!(f.transport.sent(), 3);
        assert_eq!(f.stored().unwrap().client_id.as_deref(), Some(ID));
    }

    #[tokio::test]
    async fn a_blank_or_unwanted_search_sends_nothing() {
        let f = searchable().await;

        assert_eq!(search(&f, "  ").await, Ok(Parsed::NoResults));
        let unwanted = f.service.search_results("paper", || false).await;

        assert_eq!(unwanted, Err(GateError::Superseded.into()));
        assert_eq!(f.transport.sent(), 3);
    }

    #[tokio::test]
    async fn a_search_replaced_during_the_id_lookup_goes_no_further() {
        let f = Fixture::new();
        f.log_in();
        f.scrape(ID);
        let transport = f.transport.clone();

        let outcome = f
            .service
            .search_results("paper", move || transport.sent() == 0)
            .await;

        assert_eq!(outcome, Err(GateError::Superseded.into()));
        assert_eq!(f.transport.sent(), 1);
    }

    #[tokio::test]
    async fn without_a_usable_session_nothing_is_asked_or_shown() {
        let f = Fixture::new();
        assert_eq!(search(&f, "paper").await, Err(ServiceError::Disconnected));
        assert_eq!(
            f.service.cached_results("paper"),
            Err(ServiceError::Disconnected)
        );
        assert_eq!(f.transport.sent(), 0);
    }

    #[tokio::test]
    async fn a_second_refusal_expires_the_session_and_hides_what_was_found() {
        let f = searchable().await;
        search(&f, "paper lanterns").await.unwrap();
        f.reply(401, "");
        f.scrape(NEW_ID);
        f.reply(401, "");

        assert_eq!(search(&f, "other").await, Err(ServiceError::Expired));

        assert_eq!(f.transport.sent(), 8);
        assert_eq!(
            f.service.cached_results("paper lanterns"),
            Err(ServiceError::Expired)
        );
        assert_eq!(
            f.seen.lock().unwrap().last().unwrap().account,
            AccountStatus::Expired
        );
    }

    #[tokio::test]
    async fn a_429_cools_down_announces_it_and_shows_nothing_kept() {
        let f = searchable().await;
        search(&f, "paper lanterns").await.unwrap();
        f.too_many("120");

        assert_eq!(search(&f, "other").await, Err(ServiceError::RateLimited));

        let cooling = f.seen.lock().unwrap().last().unwrap().gate;
        assert!(
            matches!(cooling, GateView::CoolingDown { .. }),
            "{cooling:?}"
        );
        let blocked = Err(GateError::CoolingDown.into());
        assert_eq!(f.service.cached_results("paper lanterns"), blocked);
        assert_eq!(
            search(&f, "third").await,
            Err(GateError::CoolingDown.into())
        );
        assert_eq!(f.transport.sent(), 5);
    }

    #[tokio::test]
    async fn each_failed_search_says_why_and_is_asked_again_next_time() {
        for (status, body, error) in [
            (500, "", ServiceError::Unexpected),
            (200, "<html></html>", ServiceError::Unexpected),
            (200, "<html>captcha</html>", ServiceError::Blocked),
            (403, "datadome", ServiceError::Blocked),
        ] {
            let f = Fixture::connected().await;
            f.reply(status, body);

            assert_eq!(search(&f, "paper").await, Err(error), "{status} {body}");

            assert_ne!(
                f.service.cached_results("paper"),
                Ok(Some(Parsed::NoResults))
            );
        }
        let f = Fixture::connected().await;
        f.transport.answer(Err(TransportError::Connect));
        assert_eq!(search(&f, "paper").await, Err(ServiceError::Offline));
    }

    #[tokio::test]
    async fn a_new_login_forgets_what_the_old_one_found() {
        let f = searchable().await;
        search(&f, "paper lanterns").await.unwrap();

        f.log_in();

        assert_eq!(f.service.cached_results("paper lanterns"), Ok(None));
    }

    #[tokio::test]
    async fn only_song_searches_are_asked_of_soundcloud() {
        let f = searchable().await;

        for kind in [
            SearchKind::Albums,
            SearchKind::Artists,
            SearchKind::Playlists,
        ] {
            let found = f.service.search("paper lanterns", kind, 50, || true).await;
            assert_eq!(found, Ok(Results::default()), "{kind:?}");
        }
        assert_eq!(f.transport.sent(), 3);
        let found = f
            .service
            .search("paper lanterns", SearchKind::All, 50, || true)
            .await;
        assert_eq!(found.unwrap().songs.len(), 1);
    }
}
