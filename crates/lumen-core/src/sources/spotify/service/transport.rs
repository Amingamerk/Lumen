//! The import's and the lookups' way out to the network: the Spotify gate, and
//! what a reply to one of their requests means to it.

use super::Spotify;
use super::import::{Got, Want};
use crate::secrets::SecretStore;
use crate::sources::spotify::Session;
use crate::sources::spotify::page::{self, PageError};
use crate::sources::spotify::playlists::{self, Contents};
use crate::sources::spotify::web::token_flow::{GatedSend, Method, Status, Step, Tokens};
use crate::sources::spotify::web::{self, TokenError};
use crate::sources::youtube::{
    GateClock, GateError, Kind, Request, Response, ServiceError, Transport, TransportError, Verdict,
};

/// Why a page did not arrive. Fixed texts only: they reach the UI.
#[derive(Debug, Clone, Copy, PartialEq, thiserror::Error)]
pub(super) enum Failure {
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

/// What a request that got its answer counts as. Only a page or a looked up
/// song is progress: if the token flow counted, it would wipe the failures and
/// the backoff of the requests between two tries.
fn success(step: Step) -> Verdict {
    match step {
        Step::Page | Step::Playlist | Step::Lookup => Verdict::Success,
        Step::Open | Step::Token => Verdict::Neutral,
    }
}

/// The requests of one run, or of one lookup, of the login `generation`.
pub(super) struct Gated<'a, S, T, C> {
    service: &'a Spotify<S, T, C>,
    generation: u64,
}

impl<S: SecretStore, T: Transport, C: GateClock + Clone> GatedSend for Gated<'_, S, T, C> {
    type Failure = Failure;

    /// The only way out to the network: one request through the gate, sent once.
    async fn send<R: Send>(
        &self,
        step: Step,
        method: Method,
        request: Request,
        read: impl FnOnce(&str) -> Result<R, Failure> + Send,
    ) -> Result<R, Failure> {
        let service = self.service;
        let wanted = || service.lock().generation == self.generation;
        let sent = service
            .gate
            .run(Kind::Api, wanted, || async {
                let reply = match method {
                    Method::Get => service.transport.get(request).await,
                    Method::Post => service.transport.post(request).await,
                };
                judge(step, reply, read)
            })
            .await
            .map_err(Failure::Gate)?;
        // An unusable answer for one playlist or one song is that one's own.
        // The token flow's requests are `Open` or `Token`, so theirs is not.
        sent.map_err(|failure| match (step, failure) {
            (Step::Playlist, Failure::Unexpected) => Failure::BadPlaylist,
            (Step::Lookup, Failure::Unexpected) => Failure::BadSong,
            (_, other) => other,
        })
    }

    fn no_version(&self) -> Failure {
        Failure::Changed
    }

    fn unreadable(&self) -> Failure {
        Failure::Unexpected
    }

    fn is_stale(failure: &Failure) -> bool {
        *failure == Failure::StaleToken
    }

    fn refused(&self) -> Failure {
        Failure::Refused
    }
}

fn judge<R>(
    step: Step,
    reply: Result<Response, TransportError>,
    read: impl FnOnce(&str) -> Result<R, Failure>,
) -> (Verdict, Result<R, Failure>) {
    let reply = match reply {
        Ok(reply) => reply,
        Err(TransportError::Connect) => return (Verdict::Neutral, Err(Failure::Offline)),
        Err(_) => return (Verdict::Failure, Err(Failure::Offline)),
    };
    let failure = match Status::of(step, reply.status) {
        Status::Ok => match read(&reply.body) {
            Ok(read) => return (success(step), Ok(read)),
            Err(failure) => failure,
        },
        // The web player's own requests are well formed, so Lumen's are out
        // of date: a rotated TOTP secret answers this way.
        Status::BadRequest => Failure::Changed,
        Status::Forbidden => Failure::Forbidden,
        Status::StaleToken => Failure::StaleToken,
        Status::Refused if step == Step::Open => Failure::Challenge,
        Status::Refused => Failure::Refused,
        Status::Missing => return (Verdict::Neutral, Err(Failure::Missing)),
        Status::RateLimited => {
            let retry_after = reply.retry_after;
            // As long as the playback account waits: both leave from one
            // connection.
            let verdict = Verdict::HourLimited { retry_after };
            return (verdict, Err(Failure::RateLimited));
        }
        // An unknown query does not always come as a 200 or a 400.
        Status::Other if page::query_rotated(&reply.body) => Failure::Changed,
        Status::Other => Failure::Unexpected,
    };
    (failure.verdict(), Err(failure))
}

impl<S: SecretStore, T: Transport, C: GateClock + Clone> Spotify<S, T, C> {
    pub(super) fn gated(&self, generation: u64) -> Gated<'_, S, T, C> {
        Gated {
            service: self,
            generation,
        }
    }

    /// The wanted page.
    pub(super) async fn next_page(
        &self,
        generation: u64,
        tokens: &mut Tokens,
        session: &Session,
        want: Want,
    ) -> Result<Got, Failure> {
        let step = match want {
            Want::Entries(_) => Step::Playlist,
            Want::Liked(_) | Want::List(_) => Step::Page,
        };
        tokens
            .request(
                &self.gated(generation),
                &self.clock,
                session,
                (step, Method::Post),
                |signed| {
                    Ok(match &want {
                        Want::Liked(offset) => web::liked_songs(signed, *offset),
                        Want::List(offset) => web::library_playlists(signed, *offset),
                        Want::Entries(queued) => {
                            let id = &queued.playlist.spotify_id;
                            web::playlist_contents(signed, id, queued.next_offset)
                        }
                    })
                },
                |body| {
                    Ok(match &want {
                        Want::Liked(_) => Got::Liked(page::parse(body)?),
                        Want::List(_) => Got::List(playlists::parse_list(body)?),
                        Want::Entries(queued) => match playlists::parse_contents(body)? {
                            // An empty page before the end would cut the list short.
                            Contents::Page {
                                total, returned: 0, ..
                            } if queued.next_offset < total => return Err(Failure::Unexpected),
                            contents => Got::Entries(queued.clone(), contents),
                        },
                    })
                },
            )
            .await
    }
}
