//! What an import asks of YouTube Music: one page at a time, each in its own
//! turn of the gate, so that a search or a song can go in between.

use serde_json::Value;

use super::pages::{self, ListPage, SongPage};
use crate::secrets::SecretStore;
use crate::sources::youtube::account::Generation;
use crate::sources::youtube::client::{self, Continuation, Fault};
use crate::sources::youtube::service::{ServiceError, YouTube};
use crate::sources::youtube::{
    GateClock, GateError, Kind, Request, Response, Session, Transport, TransportError, Verdict,
};

/// The playlist of the liked songs.
pub(super) const LIKED: &str = "LM";

/// One page an import wants.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Want {
    /// Of the songs of the playlist `list`.
    Songs {
        list: String,
        from: Option<Continuation>,
    },
    /// Of the library's playlists.
    Playlists { from: Option<Continuation> },
}

#[derive(Debug)]
pub(super) enum Got {
    Songs(SongPage),
    Playlists(ListPage),
}

impl Want {
    fn browse_id(&self) -> String {
        match self {
            Self::Songs { list, .. } => format!("VL{list}"),
            Self::Playlists { .. } => client::LIBRARY_PLAYLISTS.to_owned(),
        }
    }

    fn continuation(&self) -> Option<&Continuation> {
        match self {
            Self::Songs { from, .. } | Self::Playlists { from } => from.as_ref(),
        }
    }

    fn request(&self, session: &Session, now_ms: u64) -> Option<Request> {
        let page = self.browse_id();
        match self.continuation() {
            Some(from) => client::browse_next(session, &page, from, now_ms),
            None => client::browse_page(session, &page, now_ms),
        }
    }

    /// `Ok(None)` for a playlist that is not there.
    fn judge(
        &self,
        sent: Result<Response, TransportError>,
    ) -> (Verdict, Result<Option<Got>, Fault>) {
        let not_found = matches!(&sent, Ok(reply) if reply.status == 404);
        let playlist = matches!(self, Self::Songs { list, .. } if list != LIKED);
        let continued = self.continuation().is_some();
        let parse = |reply: &Value| match self {
            Self::Songs { list, .. } => {
                pages::songs(reply, continued, list == LIKED).map(Got::Songs)
            }
            Self::Playlists { .. } => pages::playlists(reply, continued).map(Got::Playlists),
        };
        let (verdict, found) = if continued {
            client::classify_continuation(sent, parse)
        } else {
            client::classify(sent, parse)
        };
        match found {
            // The playlist is the problem, not YouTube Music.
            Err(Fault::Unexpected) if not_found && playlist => (Verdict::Neutral, Ok(None)),
            found => (verdict, found.map(Some)),
        }
    }
}

impl<S: SecretStore, T: Transport, C: GateClock> YouTube<S, T, C> {
    /// The wanted page, for the sign-in of `generation`; `None` for a playlist
    /// that is not there. Sends nothing once `wanted` says no.
    pub(super) async fn import_page(
        &self,
        generation: Generation,
        want: &Want,
        wanted: impl Fn() -> bool,
    ) -> Result<Option<Got>, ServiceError> {
        self.through_gate(Kind::Api, wanted, |lease| async move {
            if lease.generation != generation {
                return (Verdict::Neutral, Err(GateError::Superseded.into()));
            }
            let build = |session: &Session, now_ms: u64| want.request(session, now_ms);
            let (verdict, found) = self
                .send_judged("import", lease.session, build, |sent| want.judge(sent))
                .await;
            (verdict, found.map_err(ServiceError::from))
        })
        .await?
    }

    /// Whose account the sign-in of `generation` is, if YouTube Music says.
    pub(super) async fn import_owner(
        &self,
        generation: Generation,
        wanted: impl Fn() -> bool,
    ) -> Result<Option<String>, ServiceError> {
        self.through_gate(Kind::Api, wanted, |lease| async move {
            if lease.generation != generation {
                return (Verdict::Neutral, Err(GateError::Superseded.into()));
            }
            let (verdict, found) = self
                .send("import", lease.session, client::browse, |reply| {
                    client::page(reply).map(|()| pages::owner(reply))
                })
                .await;
            (verdict, found.map_err(ServiceError::from))
        })
        .await?
    }
}
