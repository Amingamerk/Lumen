//! Live song search on the separate playback account (ADR 0004): one Pathfinder
//! query for each new search, after whatever of the web player's token flow is
//! missing. It shares the stop of the Spotify safety gate with the web player:
//! a 429, a refused sign-in or a challenge ends both. Unexpected answers in a
//! row pause search alone, and a web player that has changed ends it at once.
//! Its only retry is the token flow's one new try after a 401. It is handed the playback account's sign-in and reads
//! nothing of the import's.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use reqwest::Url;

use super::Session;
use super::gate::{Gate, StopReason};
use super::page::{self, PageError};
use super::safety::navigation_stop;
use super::web::token_flow::{GatedSend, Method, Status, Step, Tokens};
use super::web::{self, TokenError};
use crate::catalog::{Results, SearchKind};
use crate::sources::youtube::{
    GateClock, GateError, Parsed, Request, Response, SearchCache, ServiceError, Transport,
    TransportError,
};

/// Waited between the end of one search and the next.
const SPACING: Duration = Duration::from_secs(1);
/// The wait after the first failed search, doubled by each further one.
const FIRST_BACKOFF: Duration = Duration::from_secs(2);
/// The longest wait before a search, failed ones included.
const MAX_BACKOFF: Duration = Duration::from_secs(60);
/// After this many unexpected answers, with no search that worked between them,
/// search is paused until Lumen is started again.
const PAUSE_AFTER: u32 = 3;

/// Who a search is asked as: the playback account's sign-in.
#[derive(Debug, Clone)]
pub struct Login {
    /// Changes with the account, so nothing is carried over from another one.
    pub generation: u64,
    pub session: Session,
}

/// Why a request brought nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Failure {
    /// A 401 for the access token: asked again with new tokens before it says
    /// anything about the sign-in.
    StaleToken,
    /// Nothing reached Spotify.
    Unreached,
    Offline,
    Unexpected,
    /// The TOTP version or the persisted query is no longer known.
    Changed,
    /// Spotify stops: the web player too.
    Stop(StopReason),
    /// It may not be sent: stopped meanwhile, or no longer wanted.
    Unsent(ServiceError),
}

impl From<TokenError> for Failure {
    fn from(error: TokenError) -> Self {
        match error {
            TokenError::Unreadable => Self::Unexpected,
            TokenError::Anonymous => Self::Stop(StopReason::SessionRejected),
            TokenError::Challenge => Self::Stop(StopReason::Challenge),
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

/// What one search leaves to the next.
#[derive(Default)]
struct Turn {
    /// The account the tokens belong to.
    generation: u64,
    tokens: Tokens,
    /// When the last request of a search ended, in monotonic time.
    ended: Option<Duration>,
    /// Searches in a row that failed.
    failures: u32,
}

impl Turn {
    /// How long after `ended` the next search may start.
    fn pause(&self, jitter: u64) -> Duration {
        let Some(doublings) = self.failures.checked_sub(1) else {
            return SPACING;
        };
        let backoff = FIRST_BACKOFF.saturating_mul(1 << doublings.min(16));
        (backoff + Duration::from_millis(jitter % 1_000)).min(MAX_BACKOFF)
    }
}

pub struct SpotifySearch<T, C> {
    transport: T,
    clock: C,
    gate: Arc<Gate>,
    /// Held for a whole search, so there is one request sequence at a time.
    turn: tokio::sync::Mutex<Turn>,
    cache: Mutex<SearchCache<u64>>,
    /// Unexpected answers since the last search that worked, on any account.
    unexpected: AtomicU32,
    /// The web player has changed: only a Lumen update helps, so nothing more
    /// is searched for in this run.
    changed: AtomicBool,
    /// Told that a search has just stopped Spotify, the web player's song too.
    stopped: Box<dyn Fn() + Send + Sync>,
}

impl<T: Transport, C: GateClock> SpotifySearch<T, C> {
    /// Sends nothing.
    pub fn new(
        transport: T,
        clock: C,
        gate: Arc<Gate>,
        stopped: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self {
            transport,
            clock,
            gate,
            turn: Default::default(),
            cache: Default::default(),
            unexpected: AtomicU32::new(0),
            changed: AtomicBool::new(false),
            stopped: Box::new(stopped),
        }
    }

    /// What a recent search for `query` on this account found. While Spotify is
    /// stopped nothing is shown either; while search alone is paused or ended,
    /// only what was found before still is.
    pub fn cached_results(
        &self,
        generation: u64,
        query: &str,
    ) -> Result<Option<Parsed>, ServiceError> {
        self.open()?;
        let now = self.clock.monotonic();
        let mut cache = self.cache();
        cache.follow(generation);
        match cache.get(query, SearchKind::Songs, now) {
            None if self.changed.load(Ordering::Relaxed) => Err(ServiceError::Changed),
            None if self.paused() => Err(ServiceError::SearchPaused),
            found => Ok(found),
        }
    }

    /// The songs matching `query`. Sends nothing if the query is blank, the
    /// answer is cached, search is paused or ended, Spotify is stopped or `wanted` says
    /// no once it is this search's turn, and nothing more once either of the
    /// last two happens.
    pub async fn search_results(
        &self,
        login: &Login,
        query: &str,
        wanted: impl Fn() -> bool + Send + Sync,
    ) -> Result<Parsed, ServiceError> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Parsed::NoResults);
        }
        if let Some(found) = self.cached_results(login.generation, query)? {
            return Ok(found);
        }
        let mut turn = self.turn.lock().await;
        self.may_send(&wanted)?;
        // The same query may have been answered while this one waited.
        if let Some(found) = self.cached_results(login.generation, query)? {
            return Ok(found);
        }
        if turn.generation != login.generation {
            turn.generation = login.generation;
            turn.tokens = Tokens::default();
        }
        if let Some(ended) = turn.ended {
            let until = ended + turn.pause(self.clock.jitter());
            let wait = until.saturating_sub(self.clock.monotonic());
            if !wait.is_zero() {
                self.clock.sleep(wait).await;
                self.may_send(&wanted)?;
            }
        }
        let outcome = self
            .find(&mut turn.tokens, &login.session, query, &wanted)
            .await;
        if !matches!(outcome, Err(Failure::Unsent(_))) {
            turn.ended = Some(self.clock.monotonic());
        }
        match outcome {
            Ok(found) => {
                turn.failures = 0;
                self.unexpected.store(0, Ordering::Relaxed);
                // An answer that was paid for is kept, wanted or not.
                let now = self.clock.monotonic();
                self.cache().put(
                    login.generation,
                    query,
                    SearchKind::Songs,
                    found.clone(),
                    now,
                );
                Ok(found)
            }
            Err(Failure::Unsent(why)) => Err(why),
            // No answer says nothing against the tokens: they are kept.
            Err(Failure::Unreached) => Err(ServiceError::Offline),
            Err(Failure::Offline) => {
                turn.failures += 1;
                Err(ServiceError::Offline)
            }
            Err(Failure::Stop(why)) => {
                turn.tokens = Tokens::default();
                Err(self.stop(why))
            }
            Err(Failure::Changed) => {
                turn.tokens = Tokens::default();
                self.changed.store(true, Ordering::Relaxed);
                Err(ServiceError::Changed)
            }
            // A second 401 comes back as a stop, so a stale token does not get here.
            Err(Failure::Unexpected | Failure::StaleToken) => {
                // The next search starts the token flow over.
                turn.tokens = Tokens::default();
                turn.failures += 1;
                self.unexpected.fetch_add(1, Ordering::Relaxed);
                Err(if self.paused() {
                    ServiceError::SearchPaused
                } else {
                    ServiceError::Unexpected
                })
            }
        }
    }

    /// Whether search has failed closed. The gate it shares with the web player
    /// is not touched: playback goes on.
    fn paused(&self) -> bool {
        self.unexpected.load(Ordering::Relaxed) >= PAUSE_AFTER
    }

    /// Stops the web player along with the search, and says what the search
    /// view is told.
    fn stop(&self, why: StopReason) -> ServiceError {
        self.gate.stop(why);
        self.cache().clear();
        (self.stopped)();
        match why {
            StopReason::RateLimited { .. } => ServiceError::RateLimited,
            StopReason::SessionRejected => ServiceError::Rejected,
            StopReason::Challenge | StopReason::LicenceRefused { .. } => ServiceError::Blocked,
        }
    }

    /// The one search, after the token flow as far as it is missing.
    async fn find(
        &self,
        tokens: &mut Tokens,
        session: &Session,
        query: &str,
        wanted: &(impl Fn() -> bool + Send + Sync),
    ) -> Result<Parsed, Failure> {
        let via = Gated {
            search: self,
            wanted,
        };
        tokens
            .request(
                &via,
                &self.clock,
                session,
                (Step::Page, Method::Post),
                |signed| Ok(web::search_tracks(signed, query)),
                |body| Ok(parse(body)?),
            )
            .await
    }

    /// Whether Spotify is not stopped. A history that cannot be used stops it.
    fn open(&self) -> Result<(), ServiceError> {
        match self.gate.paused() {
            None => Ok(()),
            Some(_) => Err(ServiceError::Blocked),
        }
    }

    /// Asked before every request.
    fn may_send(&self, wanted: &impl Fn() -> bool) -> Result<(), ServiceError> {
        self.open()?;
        wanted().then_some(()).ok_or(GateError::Superseded.into())
    }

    fn cache(&self) -> MutexGuard<'_, SearchCache<u64>> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The requests of one search, each sent only while it may be.
struct Gated<'a, T, C, W> {
    search: &'a SpotifySearch<T, C>,
    wanted: &'a W,
}

impl<T: Transport, C: GateClock, W: Fn() -> bool + Send + Sync> GatedSend for Gated<'_, T, C, W> {
    type Failure = Failure;

    async fn send<R: Send>(
        &self,
        step: Step,
        method: Method,
        request: Request,
        read: impl FnOnce(&str) -> Result<R, Failure> + Send,
    ) -> Result<R, Failure> {
        self.search.may_send(self.wanted).map_err(Failure::Unsent)?;
        let asked = request.url.clone();
        let reply = match method {
            Method::Get => self.search.transport.get(request).await,
            Method::Post => self.search.transport.post(request).await,
        };
        read(&body_of(step, &asked, reply)?)
    }

    fn no_version(&self) -> Failure {
        Failure::Unexpected
    }

    fn unreadable(&self) -> Failure {
        Failure::Unexpected
    }

    fn is_stale(failure: &Failure) -> bool {
        *failure == Failure::StaleToken
    }

    fn refused(&self) -> Failure {
        Failure::Stop(StopReason::SessionRejected)
    }
}

/// The body of a reply that may be read, to the request sent to `asked`.
fn body_of(
    step: Step,
    asked: &str,
    reply: Result<Response, TransportError>,
) -> Result<String, Failure> {
    let reply = match reply {
        Ok(reply) => reply,
        Err(TransportError::Connect) => return Err(Failure::Unreached),
        Err(_) => return Err(Failure::Offline),
    };
    Err(match Status::of(step, reply.status) {
        Status::Ok => return Ok(reply.body),
        Status::RateLimited => Failure::Stop(StopReason::RateLimited {
            retry_after_secs: reply.retry_after.and_then(|secs| secs.trim().parse().ok()),
        }),
        Status::StaleToken => Failure::StaleToken,
        Status::Refused | Status::Forbidden => Failure::Stop(match step {
            Step::Open => StopReason::Challenge,
            _ => StopReason::SessionRejected,
        }),
        Status::BadRequest if step == Step::Token => Failure::Changed,
        // A redirect is never followed, but one to a login or a challenge page
        // says what the web player would be told.
        _ if (300..=399).contains(&reply.status) => reply
            .location
            .and_then(|to| navigation_stop(&Url::parse(asked).ok()?.join(&to).ok()?))
            .map_or(Failure::Unexpected, Failure::Stop),
        _ if page::query_rotated(&reply.body) => Failure::Changed,
        _ => Failure::Unexpected,
    })
}

/// The playable songs of a `searchTracks` reply, each once.
fn parse(body: &str) -> Result<Parsed, PageError> {
    let reply = page::reply(body)?;
    let items = reply["data"]["searchV2"]["tracksV2"]["items"]
        .as_array()
        .ok_or(PageError::Unreadable)?;
    let mut seen = HashSet::new();
    let songs: Vec<_> = items
        .iter()
        .filter_map(|item| {
            let data = &item["item"]["data"];
            if data["__typename"] != "Track" || data["playability"]["playable"] == false {
                return None;
            }
            let uri = data["uri"].as_str()?;
            page::read_track(uri, data, &data["duration"])
        })
        .filter(|track| seen.insert(track.id))
        .collect();
    Ok(if songs.is_empty() {
        Parsed::NoResults
    } else {
        Parsed::Found(Box::new(Results {
            songs,
            ..Results::default()
        }))
    })
}

#[cfg(test)]
#[path = "search_tests.rs"]
mod tests;
