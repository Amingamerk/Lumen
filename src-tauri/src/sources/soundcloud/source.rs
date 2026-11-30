//! SoundCloud as a [`Source`].

use super::SoundCloud;
use crate::catalog::{Results, SearchKind, SourceRef, Track};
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

    /// SoundCloud's related tracks arrive with recommendations (Milestone 6).
    /// Until then nothing is asked of the account.
    async fn related(
        &self,
        _reference: &SourceRef,
        _wanted: impl Fn() -> bool + Send + Sync,
    ) -> Result<Vec<Track>, SourceError> {
        Err(SourceError::Unsupported)
    }
}
