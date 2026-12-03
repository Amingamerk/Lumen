//! YouTube Music as a [`Source`].

use super::gate::GateClock;
use super::search::Parsed;
use super::service::YouTube;
use super::transport::Transport;
use crate::catalog::{Hit, Results, SearchKind, SourceKind, SourceRef, Track};
use crate::secrets::SecretStore;
use crate::sources::{Source, SourceError};

impl<S: SecretStore + Send + Sync, T: Transport, C: GateClock> Source for YouTube<S, T, C> {
    async fn search(
        &self,
        query: &str,
        kind: SearchKind,
        limit: usize,
        wanted: impl Fn() -> bool + Send + Sync,
    ) -> Result<Results, SourceError> {
        let mut found = match self.search_results(query, kind, wanted).await? {
            Parsed::Found(found) => *found,
            Parsed::NoResults => Results::default(),
        };
        found.truncate(limit);
        Ok(found)
    }

    /// The video's radio on YouTube Music. Other services' refs are not asked
    /// about.
    async fn related(
        &self,
        reference: &SourceRef,
        wanted: impl Fn() -> bool + Send + Sync,
    ) -> Result<Vec<Track>, SourceError> {
        if reference.kind != SourceKind::YouTube {
            return Err(SourceError::Unsupported);
        }
        Ok(self.radio(&reference.id, wanted).await?)
    }

    fn kept_related(&self, reference: &SourceRef) -> Option<Vec<Track>> {
        let own = reference.kind == SourceKind::YouTube;
        own.then(|| self.kept(&reference.id)).flatten()
    }

    async fn page(
        &self,
        hit: &Hit,
        wanted: impl Fn() -> bool + Send + Sync,
    ) -> Result<Vec<Track>, SourceError> {
        Ok(self.page_songs(hit, wanted).await?)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::secrets::fake::MemoryStore;
    use crate::sources::youtube::session::fake::{music_page, signed_in_cookies};
    use crate::sources::youtube::testing::{FakeClock, TempDir};
    use crate::sources::youtube::transport::Response;
    use crate::sources::youtube::transport::fake::FakeTransport;
    use crate::sources::youtube::{Account, Session};

    const SONGS: &str = include_str!("fixtures/songs.json");
    const RADIO: &str = include_str!("fixtures/radio.json");

    type Service = YouTube<MemoryStore, FakeTransport, FakeClock>;

    struct Fixture {
        _dir: TempDir,
        transport: FakeTransport,
        service: Arc<Service>,
    }

    fn signed_in() -> Fixture {
        let dir = TempDir::new();
        let transport = FakeTransport::default();
        let service = Arc::new(Service::new(
            Account::new(MemoryStore::default()),
            transport.clone(),
            FakeClock::at(1_700_000_000_000),
            dir.path().join("youtube-gate.json"),
            |_| {},
        ));
        let session = Session::capture(music_page(), signed_in_cookies()).unwrap();
        let attempt = service.account().begin_login();
        service.complete_login(attempt, &session, |_| {}).unwrap();
        Fixture {
            _dir: dir,
            transport,
            service,
        }
    }

    fn seed() -> SourceRef {
        SourceRef {
            kind: SourceKind::YouTube,
            id: "dQw4w9WgXcQ".to_owned(),
        }
    }

    #[tokio::test]
    async fn the_songs_related_to_a_video_are_its_radio() {
        let f = signed_in();
        f.transport.answer(Ok(Response {
            status: 200,
            body: RADIO.to_owned(),
            ..Response::default()
        }));

        let songs = f.service.related(&seed(), || true).await.unwrap();

        assert_eq!(songs.len(), 4);
        assert_eq!(f.transport.sent(), 1);
    }

    #[tokio::test]
    async fn a_kept_answer_is_read_without_a_request() {
        let f = signed_in();
        let (library, _) = crate::library::testing::memory();
        f.service.keep_radios_in(Arc::new(library));

        assert_eq!(f.service.kept_related(&seed()), None);
        f.transport.answer(Ok(Response {
            status: 200,
            body: RADIO.to_owned(),
            ..Response::default()
        }));
        let songs = f.service.related(&seed(), || true).await.unwrap();

        assert_eq!(f.service.kept_related(&seed()), Some(songs));
        let other = SourceRef {
            kind: SourceKind::SoundCloud,
            ..seed()
        };
        assert_eq!(f.service.kept_related(&other), None);
        assert_eq!(f.transport.sent(), 1);
    }

    #[tokio::test]
    async fn another_services_song_is_unsupported_and_sends_nothing() {
        let f = signed_in();

        for kind in [SourceKind::SoundCloud, SourceKind::Spotify] {
            let seed = SourceRef { kind, ..seed() };
            let outcome = f.service.related(&seed, || true).await;

            assert_eq!(outcome, Err(SourceError::Unsupported));
        }
        assert_eq!(f.transport.sent(), 0);
    }

    #[tokio::test]
    async fn a_search_gives_at_most_the_limit() {
        let f = signed_in();
        f.transport.answer(Ok(Response {
            status: 200,
            body: SONGS.to_owned(),
            ..Response::default()
        }));

        let found = f
            .service
            .search("paper", SearchKind::Songs, 2, || true)
            .await
            .unwrap();

        assert_eq!(found.songs.len(), 2);
        assert_eq!(f.transport.sent(), 1);
    }
}
