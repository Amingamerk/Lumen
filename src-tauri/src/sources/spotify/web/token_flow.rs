//! The web player's token flow, shared by the import and by search: what has
//! been fetched, what of it is asked for again, what a reply's status means,
//! and the one new try after an access token was refused. How a request gets
//! out is the caller's, through [`GatedSend`].

use std::future::Future;
use std::time::Duration;

use super::{AccessToken, ClientToken, Signed, TokenError};
use crate::sources::spotify::Session;
use crate::sources::youtube::{GateClock, Request};

/// An access token is replaced this long before it expires.
const EXPIRY_MARGIN_MS: u64 = 60_000;
/// The longest a client token is kept before a new one is asked for.
const MAX_CLIENT_TOKEN_SECS: u64 = 86_400;

/// Which request is being sent, which decides what its reply means.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    /// The player page, the server time and the client token: no cookie and no
    /// access token goes with them, so a refusal says nothing about the session.
    Open,
    /// The access token, asked for with the cookie.
    Token,
    /// A page of songs or playlists or a search, asked for with the access token.
    Page,
    /// A page of one playlist's songs, asked for with the access token.
    Playlist,
    /// One song's metadata, asked for with the access token.
    Lookup,
}

/// What a reply's status says about the request of one step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Status {
    Ok,
    BadRequest,
    /// A 401 for the access token: it may only have been ended early.
    StaleToken,
    /// Any other 401 or 403. Without the session in the request it is a block.
    Refused,
    /// A 403 for one playlist: the session itself was accepted.
    Forbidden,
    /// Spotify has no metadata for the song.
    Missing,
    RateLimited,
    Other,
}

impl Status {
    pub fn of(step: Step, status: u16) -> Self {
        match status {
            200..=299 => Self::Ok,
            400 => Self::BadRequest,
            403 if step == Step::Playlist => Self::Forbidden,
            401 if matches!(step, Step::Page | Step::Playlist | Step::Lookup) => Self::StaleToken,
            401 | 403 => Self::Refused,
            404 if step == Step::Lookup => Self::Missing,
            429 => Self::RateLimited,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Method {
    Get,
    Post,
}

/// The caller's way out to the network, with its gate and its failures.
pub trait GatedSend: Sync {
    type Failure: From<TokenError> + Send;

    /// Sends one request, if it may be sent, and reads the body of a 2xx.
    fn send<R: Send>(
        &self,
        step: Step,
        method: Method,
        request: Request,
        read: impl FnOnce(&str) -> Result<R, Self::Failure> + Send,
    ) -> impl Future<Output = Result<R, Self::Failure>> + Send;

    /// The player page holds no client version.
    fn no_version(&self) -> Self::Failure;
    /// A reply of the token flow cannot be read.
    fn unreadable(&self) -> Self::Failure;
    /// Whether `failure` is what a [`Status::StaleToken`] was turned into.
    fn is_stale(failure: &Self::Failure) -> bool;
    /// What a sign-in that is refused with new tokens too comes to.
    fn refused(&self) -> Self::Failure;
}

/// What has been fetched, so it is not asked for again.
#[derive(Default)]
pub struct Tokens {
    version: Option<String>,
    access: Option<AccessToken>,
    /// With the monotonic time it is replaced at.
    client: Option<(ClientToken, Duration)>,
}

impl Tokens {
    /// Drops what a request is signed with, so the next one asks for new ones.
    pub fn invalidate(&mut self) {
        self.access = None;
        self.client = None;
    }

    /// One signed-in request, after whatever of the token flow is missing. A
    /// 401 is answered with new tokens and one more try; only a second one is a
    /// refused sign-in.
    pub async fn request<G: GatedSend, C: GateClock, R: Send>(
        &mut self,
        via: &G,
        clock: &C,
        session: &Session,
        (step, method): (Step, Method),
        build: impl Fn(&Signed<'_>) -> Result<Request, G::Failure> + Send + Sync,
        read: impl Fn(&str) -> Result<R, G::Failure> + Send + Sync,
    ) -> Result<R, G::Failure> {
        let read = &read;
        let request = build(&self.authorize(via, clock, session).await?)?;
        match via
            .send(step, method, request, move |body| read(body))
            .await
        {
            Err(failure) if G::is_stale(&failure) => self.invalidate(),
            other => return other,
        }
        let request = build(&self.authorize(via, clock, session).await?)?;
        match via
            .send(step, method, request, move |body| read(body))
            .await
        {
            Err(failure) if G::is_stale(&failure) => Err(via.refused()),
            other => other,
        }
    }

    /// What a signed-in query carries, after whatever of the token flow is
    /// still missing, in the order the web player asks.
    async fn authorize<'a, G: GatedSend, C: GateClock>(
        &'a mut self,
        via: &G,
        clock: &C,
        session: &'a Session,
    ) -> Result<Signed<'a>, G::Failure> {
        let version = match self.version.take() {
            Some(version) => version,
            None => {
                let request = super::player_page(session);
                via.send(Step::Open, Method::Get, request, |body| {
                    super::client_version(body).ok_or_else(|| via.no_version())
                })
                .await?
            }
        };
        let version = self.version.insert(version);
        let usable_after = clock.wall_ms() + EXPIRY_MARGIN_MS;
        let access = match self.access.take() {
            Some(access) if access.expires_at_ms > usable_after => access,
            _ => {
                let request = super::server_time(session);
                let server_secs = via
                    .send(Step::Open, Method::Get, request, |body| {
                        super::parse_server_time(body).ok_or_else(|| via.unreadable())
                    })
                    .await?;
                let local_secs = clock.wall_ms() / 1_000;
                let request = super::token(session, version, local_secs, server_secs);
                via.send(Step::Token, Method::Get, request, |body| {
                    Ok(super::parse_token(body)?)
                })
                .await?
            }
        };
        let access = self.access.insert(access);
        let now = clock.monotonic();
        let client = match self.client.take() {
            Some(client) if client.1 > now => client,
            _ => {
                let request = super::client_token(session, version);
                let token = via
                    .send(Step::Open, Method::Post, request, |body| {
                        Ok(super::parse_client_token(body)?)
                    })
                    .await?;
                let life = token.refresh_after_secs.min(MAX_CLIENT_TOKEN_SECS);
                (token, now + Duration::from_secs(life))
            }
        };
        let client = &self.client.insert(client).0;
        Ok(Signed {
            session,
            version,
            access,
            client,
        })
    }
}
