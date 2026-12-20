//! The connected account: the stored session, the check that says who is signed
//! in, and the one paced sequence of requests through the SoundCloud gate.

use std::sync::{Arc, PoisonError};
use std::time::Duration;

use super::scrape;
use super::stream::Stream;
use super::{Session, pages, search, stream, web};
use crate::catalog::{Results, SearchKind, Unplayable};
use crate::library::Library;
use crate::secrets::SecretStore;
use crate::sources::youtube::{
    GateClock, GateError, GateView, Kind, Link, Parsed, PauseReason, Request, Response,
    SearchCache, ServiceError, Transport, TransportError, Verdict,
};

mod account;
mod faults;
mod library;
mod radio;
mod requests;
mod searching;
mod status;
mod streaming;
mod turn;

pub use account::SoundCloud;
use faults::Failure;
pub use faults::StreamFault;
pub use library::{Got, Want};
pub use status::{LoginAttempt, Status};
use turn::Turn;

/// Waited before each request, on top of the gate's spacing: up to this much, at
/// random.
pub(super) const JITTER_MS: u64 = 500;
/// Waited before the id is looked for again after a refusal, plus up to a second
/// at random.
pub(super) const RETRY_PAUSE: Duration = Duration::from_secs(2);
/// Redirects followed for one public page.
pub(super) const MAX_REDIRECTS: usize = 3;
/// Failed bundles in a row that end a scrape.
pub(super) const MAX_BROKEN_BUNDLES: usize = 3;

/// Up to `limit_ms` milliseconds, picked by the clock's varying number.
pub(super) fn random_wait(raw: u64, limit_ms: u64) -> Duration {
    // In microseconds, so that a coarse clock still gives every millisecond.
    Duration::from_millis(raw / 1_000 % limit_ms)
}

/// One sequence of requests: the login it runs for, and whether anyone still
/// wants its answer.
#[derive(Clone, Copy)]
pub(super) struct Run<'a> {
    pub(super) generation: u64,
    pub(super) wanted: &'a (dyn Fn() -> bool + Send + Sync),
    /// Whether it asks about one song, which may be gone.
    pub(super) song: bool,
    /// Whether it asks for several songs by id, which may all be gone.
    pub(super) several: bool,
    /// Its place among requests sent one right after the other, if any.
    pub(super) link: Option<Link>,
}

pub(super) fn songs(body: &str) -> Option<Results> {
    search::parse(body, web::SEARCH_PAGE)
}

/// How a request is sent.
#[derive(Clone, Copy)]
pub(super) enum Method {
    Get,
    Post,
}

/// What a public request gave.
pub(super) enum Page {
    Body(String),
    Redirect(String),
    /// One bundle that could not be had; another may do.
    Broken,
}

/// Which public page is asked for, which decides what a refusal means.
#[derive(Clone, Copy)]
pub(super) enum Public {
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
pub(super) struct Inner {
    /// Rises when a login or a disconnect makes a running check stale.
    pub(super) generation: u64,
    pub(super) attempts: u64,
    /// The login attempt that may still finish.
    pub(super) pending: Option<LoginAttempt>,
    pub(super) revision: u64,
    pub(super) checking: bool,
    pub(super) problem: Option<String>,
    /// SoundCloud refused the stored session. Remembered here as well, in case
    /// that cannot be saved.
    pub(super) rejected: bool,
    /// Whether the stored session may be sent, as of the latest change. `None`
    /// until it has been read.
    pub(super) signed_in: Option<bool>,
    /// What recent searches found, for the login of one generation.
    pub(super) searches: SearchCache<u64>,
}

pub(super) type Announce = Box<dyn Fn(Status) + Send + Sync>;

#[cfg(test)]
mod tests;
