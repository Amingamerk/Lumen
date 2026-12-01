//! SoundCloud as a [`Source`].

use super::SoundCloud;
use crate::catalog::{Results, SearchKind, SourceKind, SourceRef, Track};
use crate::secrets::SecretStore;
use crate::sources::youtube::{GateClock, Parsed, Transport};
use crate::sources::{Source, SourceError};

impl<S, T, C> Source for SoundCloud<S, T, C>
where
    S: SecretStore + Send + Sync,
    T: Transport,
    C: GateClock + Clone,
{
    async fn search(
        &self,
        query: &str,
        kind: SearchKind,
        limit: usize,
        wanted: impl Fn() -> bool + Send + Sync,
    ) -> Result<Results, SourceError> {
        // Songs only: the other chips ask SoundCloud nothing.
        if !matches!(kind, SearchKind::All | SearchKind::Songs) {
            return Ok(Results::default());
        }
        let mut found = match self.search_results(query, wanted).await? {
            Parsed::Found(found) => *found,
            Parsed::NoResults => Results::default(),
        };
        found.truncate(limit);
        Ok(found)
    }

    /// The track's related songs on SoundCloud. Other services' refs are not
    /// asked about.
    async fn related(
        &self,
        reference: &SourceRef,
        wanted: impl Fn() -> bool + Send + Sync,
    ) -> Result<Vec<Track>, SourceError> {
        if reference.kind != SourceKind::SoundCloud {
            return Err(SourceError::Unsupported);
        }
        Ok(self.radio(&reference.id, wanted).await?)
    }

    fn kept_related(&self, reference: &SourceRef) -> Option<Vec<Track>> {
        let own = reference.kind == SourceKind::SoundCloud;
        own.then(|| self.kept(&reference.id)).flatten()
    }
}
