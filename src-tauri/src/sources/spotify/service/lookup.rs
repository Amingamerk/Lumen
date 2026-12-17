//! One song's track metadata, looked up when matching gets to it: the same gate,
//! tokens and session as the import's pages.

use super::*;
use crate::library::SpotifyMeta;

/// Why a lookup gave nothing.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum LookupError {
    #[error("Spotify asked Lumen to slow down")]
    CoolingDown { until_ms: u64 },
    #[error("requests to Spotify are paused")]
    Paused,
    /// Only a new login goes on.
    #[error("the Spotify sign-in expired")]
    Expired,
    /// A login or a cancel came in between: ask again.
    #[error("the lookup is no longer wanted")]
    Superseded,
    /// The request for this song got no usable answer. Fixed texts only.
    #[error("{0}")]
    Unanswered(String),
    /// Fixed texts only.
    #[error("{0}")]
    Failed(String),
}

impl<S: SecretStore, T: Transport, C: GateClock + Clone> Spotify<S, T, C> {
    /// What Spotify's track metadata says of the song `id`, asked at most once.
    /// `None` when there is no session to ask with. While an import runs, this
    /// waits for it.
    pub async fn look_up(&self, id: &str) -> Result<Option<SpotifyMeta>, LookupError> {
        if let Some(known) = self.library.spotify_meta(id).map_err(broken)? {
            return Ok(Some(known));
        }
        let mut turn = self.turn.lock().await;
        let generation = self.lock().generation;
        let session = match self.stored() {
            Ok(Some(session)) => session,
            Ok(None) => return Ok(None),
            Err(error) => {
                tracing::warn!("could not read the Spotify session: {error}");
                return Err(LookupError::Failed(UNREADABLE_SESSION.to_owned()));
            }
        };
        if session.expired {
            return Err(LookupError::Expired);
        }
        let tokens = turn.tokens(generation);
        let meta = match self.metadata(generation, tokens, &session, id).await {
            Ok(meta) => meta,
            // Remembered too, so it is not asked for again.
            Err(Failure::Missing) => SpotifyMeta::default(),
            Err(Failure::RateLimited | Failure::Gate(GateError::CoolingDown)) => {
                return Err(match self.gate.view() {
                    GateView::CoolingDown { until_ms } => LookupError::CoolingDown { until_ms },
                    GateView::Paused { .. } => LookupError::Paused,
                    GateView::Ready => LookupError::Superseded,
                });
            }
            Err(Failure::Gate(GateError::Superseded)) => return Err(LookupError::Superseded),
            Err(Failure::Refused) => {
                self.expire(generation, session);
                return Err(LookupError::Expired);
            }
            Err(failure) => {
                *tokens = Tokens::default();
                // Said also when this failure has just paused the gate.
                if failure == Failure::BadSong {
                    return Err(LookupError::Unanswered(failure.to_string()));
                }
                return Err(match self.gate.view() {
                    GateView::Paused { .. } if failure != Failure::Changed => LookupError::Paused,
                    _ => LookupError::Failed(failure.to_string()),
                });
            }
        };
        {
            let inner = self.lock();
            // A cancelled or replaced login stores nothing.
            if inner.generation != generation {
                return Err(LookupError::Superseded);
            }
            self.library.keep_spotify_meta(id, &meta).map_err(broken)?;
        }
        self.release_unused();
        Ok(Some(meta))
    }

    /// As a page: a 401 is answered with new tokens and one more try.
    async fn metadata(
        &self,
        generation: u64,
        tokens: &mut Tokens,
        session: &Session,
        id: &str,
    ) -> Result<SpotifyMeta, Failure> {
        match self.metadata_once(generation, tokens, session, id).await {
            Err(Failure::StaleToken) => tokens.invalidate(),
            other => return other,
        }
        match self.metadata_once(generation, tokens, session, id).await {
            Err(Failure::StaleToken) => Err(Failure::Refused),
            other => other,
        }
    }

    async fn metadata_once(
        &self,
        generation: u64,
        tokens: &mut Tokens,
        session: &Session,
        id: &str,
    ) -> Result<SpotifyMeta, Failure> {
        let signed = self.authorize(generation, tokens, session).await?;
        let request = isrc::metadata(&signed, id).ok_or(Failure::Missing)?;
        self.get(generation, Step::Lookup, request, |body| {
            isrc::parse(body).ok_or(Failure::Unexpected)
        })
        .await
        // The song's own request: a failure of the token flow says nothing
        // about it.
        .map_err(|failure| match failure {
            Failure::Unexpected => Failure::BadSong,
            other => other,
        })
    }
}

fn broken(error: LibraryError) -> LookupError {
    tracing::warn!("could not use the library for a Spotify lookup: {error}");
    LookupError::Failed("Lumen could not use its library".to_owned())
}
