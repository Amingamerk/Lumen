//! The music services. Each one stays in its own module, so a break in one does
//! not take down the others.

use std::future::Future;

use crate::catalog::{Hit, Results, SearchKind, SourceRef, Track};

pub mod background;
pub mod headers;
pub mod import;
pub mod launch;
pub mod soundcloud;
pub mod spotify;
pub mod youtube;

pub use import::{ImportState, ImportStatus, PlaylistProgress};

/// Why a source gave no tracks. Fixed texts only.
#[derive(Debug, Clone, Copy, PartialEq, thiserror::Error)]
pub enum SourceError {
    /// This source cannot do that. Nothing was sent.
    #[error("this service cannot do that yet")]
    Unsupported,
    #[error(transparent)]
    Service(#[from] youtube::ServiceError),
}

/// The metadata role of a service: finding Tracks. It never produces audio; that
/// is the resolver's job.
pub trait Source: Send + Sync {
    /// At most `limit` of each type of result matching `query`, narrowed to the
    /// chip's type. Sends nothing for a blank query, or if `wanted` says no once
    /// it is this search's turn.
    fn search(
        &self,
        query: &str,
        kind: SearchKind,
        limit: usize,
        wanted: impl Fn() -> bool + Send + Sync,
    ) -> impl Future<Output = Result<Results, SourceError>> + Send;

    /// Songs like `reference`, for a radio. Sends nothing for an answer it
    /// still has, or if `wanted` says no once it is this request's turn.
    fn related(
        &self,
        reference: &SourceRef,
        wanted: impl Fn() -> bool + Send + Sync,
    ) -> impl Future<Output = Result<Vec<Track>, SourceError>> + Send;

    /// The answer [`Self::related`] would give without sending anything: one it
    /// still has for `reference`.
    fn kept_related(&self, reference: &SourceRef) -> Option<Vec<Track>>;

    /// The songs of the album, artist or playlist `hit` stands for. Sends one
    /// request at most, and none for an answer it still has or if `wanted` says
    /// no once it is this page's turn. A service whose hits have no page says
    /// [`SourceError::Unsupported`] and sends nothing.
    fn page(
        &self,
        hit: &Hit,
        wanted: impl Fn() -> bool + Send + Sync,
    ) -> impl Future<Output = Result<Vec<Track>, SourceError>> + Send {
        let _ = (hit, wanted);
        async { Err(SourceError::Unsupported) }
    }
}

/// A stand-in for a service, for the tests of the modules that use sources.
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use std::sync::Mutex;

    use uuid::Uuid;

    use super::*;

    /// Answers every search the same way and remembers what was asked.
    pub struct FakeSource {
        answer: Result<Results, SourceError>,
        page: Result<Vec<Track>, SourceError>,
        searched: Mutex<Vec<(String, SearchKind)>>,
        paged: Mutex<Vec<Uuid>>,
    }

    impl FakeSource {
        pub fn answering(answer: Result<Results, SourceError>) -> Self {
            Self {
                answer,
                page: Err(SourceError::Unsupported),
                searched: Mutex::default(),
                paged: Mutex::default(),
            }
        }

        /// What it lists for any page it is asked for.
        pub fn listing(mut self, page: Result<Vec<Track>, SourceError>) -> Self {
            self.page = page;
            self
        }

        /// The hits whose pages it was asked for, in order.
        pub fn paged(&self) -> Vec<Uuid> {
            self.paged.lock().unwrap().clone()
        }

        /// The queries it was asked, with their chips, in order.
        pub fn searched(&self) -> Vec<(String, SearchKind)> {
            self.searched.lock().unwrap().clone()
        }
    }

    impl Source for FakeSource {
        async fn search(
            &self,
            query: &str,
            kind: SearchKind,
            limit: usize,
            wanted: impl Fn() -> bool + Send + Sync,
        ) -> Result<Results, SourceError> {
            self.searched.lock().unwrap().push((query.to_owned(), kind));
            if !wanted() {
                return Err(youtube::ServiceError::Gate(youtube::GateError::Superseded).into());
            }
            let mut found = self.answer.clone()?;
            found.truncate(limit);
            Ok(found)
        }

        async fn related(
            &self,
            _reference: &SourceRef,
            _wanted: impl Fn() -> bool + Send + Sync,
        ) -> Result<Vec<Track>, SourceError> {
            Err(SourceError::Unsupported)
        }

        fn kept_related(&self, _reference: &SourceRef) -> Option<Vec<Track>> {
            None
        }

        async fn page(
            &self,
            hit: &Hit,
            wanted: impl Fn() -> bool + Send + Sync,
        ) -> Result<Vec<Track>, SourceError> {
            self.paged.lock().unwrap().push(hit.id);
            if !wanted() {
                return Err(youtube::ServiceError::Gate(youtube::GateError::Superseded).into());
            }
            self.page.clone()
        }
    }
}
