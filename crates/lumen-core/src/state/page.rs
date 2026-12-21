use tokio::sync::watch;

use crate::catalog::{Hit, HitPageView, HitRow, PageStatus, Track, TrackRow};

/// The page a hit opened: the hit, and the songs its service listed.
#[derive(Debug)]
pub(super) struct OpenedPage {
    pub(super) hit: Hit,
    pub(super) status: PageStatus,
    /// What the service listed, kept whole: the services' own ids stay here.
    pub(super) tracks: Vec<Track>,
    /// The request for the songs, while one is out.
    pub(super) out: Option<Landing>,
}

/// Held by the one request for a page's songs for as long as it is out.
/// Dropping it, answered or not, lets go of whoever waits for that.
#[derive(Debug)]
pub struct Asking(#[allow(dead_code)] watch::Sender<()>);

/// Another's request for the same songs, to wait for.
#[derive(Debug, Clone)]
pub struct Landing(watch::Receiver<()>);

impl Asking {
    pub(super) fn new() -> (Self, Landing) {
        let (sender, receiver) = watch::channel(());
        (Self(sender), Landing(receiver))
    }
}

impl Landing {
    /// Whether the request is still out: one that was dropped is not.
    pub(super) fn is_out(&self) -> bool {
        self.0.has_changed().is_ok()
    }

    /// Returns once the request is over.
    pub async fn over(mut self) {
        // Nothing is ever sent: this ends when the sender is dropped.
        while self.0.changed().await.is_ok() {}
    }
}

impl OpenedPage {
    pub(super) fn view(&self) -> HitPageView {
        HitPageView {
            hit: HitRow::from(&self.hit),
            status: self.status,
            tracks: self.tracks.iter().map(TrackRow::from).collect(),
        }
    }
}

/// How many failed pages are remembered.
pub(super) const FAILURES: usize = 8;

/// What opening a page has to do.
#[derive(Debug)]
pub enum PageAsk {
    /// The page is held already: nothing is sent.
    Done(HitPageView),
    /// The service has to be asked for the songs of this hit.
    Ask(Hit, Asking),
    /// The service is being asked already: nothing is sent, and the page is
    /// looked at again once that request is over.
    Wait(Landing),
}

#[cfg(any(test, feature = "test-support"))]
impl PartialEq for PageAsk {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Done(a), Self::Done(b)) => a == b,
            (Self::Ask(a, _), Self::Ask(b, _)) => a == b,
            _ => false,
        }
    }
}

#[cfg(test)]
mod page_tests {
    use uuid::Uuid;

    use crate::catalog::{PageStatus, Results, SourceFilter, SourceKind, SourceRef};
    use crate::sources::youtube::{GateError, Parsed, ServiceError};
    use crate::state::test_support::{
        album_route, album_songs, clouds, found_hits, song, state_with_album, submit, submit_both,
    };
    use crate::state::{AppState, PageAsk, Route, StateError};

    #[test]
    fn a_hit_with_a_page_can_be_opened() {
        let mut state = state_with_album();

        let navigation = state.navigate(album_route()).unwrap().unwrap();

        assert_eq!(navigation.route, album_route());
        assert_eq!(navigation.revision, 1);
    }

    #[test]
    fn a_hit_that_has_no_page_or_is_not_found_cannot_be_opened() {
        let mut state = AppState::default();
        let ticket = submit(&mut state, "ada");
        let mut found = Results::of_songs(vec![song("Live")]);
        let mut pageless = match found_hits() {
            Parsed::Found(f) => f.albums[0].clone(),
            Parsed::NoResults => unreachable!(),
        };
        pageless.id = Uuid::from_u128(43);
        pageless.page = None;
        found.albums = vec![pageless];
        state
            .finish_search(&ticket, Ok(Parsed::Found(Box::new(found))))
            .unwrap();

        // A song is no page, a hit with no page has none to open, and nothing
        // else was found.
        for id in [7, 43, 99] {
            let route = Route::Hit {
                id: Uuid::from_u128(id),
            };
            let id = Uuid::from_u128(id);
            assert_eq!(state.navigate(route), Err(StateError::NoPage { id }));
        }
        assert_eq!(state.snapshot().navigation.route, Route::Home);
        let rows = state.search_view().albums;
        assert!(!rows[0].openable);
    }

    #[test]
    fn found_hits_say_which_ones_open() {
        let state = state_with_album();

        assert!(state.search_view().albums[0].openable);
    }

    #[test]
    fn a_page_is_asked_for_once_and_then_held() {
        let mut state = state_with_album();
        state.navigate(album_route()).unwrap();
        let id = Uuid::from_u128(42);

        let PageAsk::Ask(hit, _) = state.page_for(id, false).unwrap() else {
            panic!("nothing was asked yet");
        };
        assert_eq!(hit.page, Some(SourceRef::youtube("MPREfakeAlbum")));
        assert!(state.is_page_wanted(id));
        let view = state.finish_page(id, Ok(album_songs())).unwrap();

        assert_eq!(view.status, PageStatus::Ready);
        assert_eq!(view.hit.title, "Night Market");
        let titles: Vec<&str> = view.tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["First", "Second"]);
        assert_eq!(state.page_for(id, false), Ok(PageAsk::Done(view)));
    }

    #[test]
    fn a_page_that_is_being_asked_for_is_not_asked_for_again() {
        let mut state = state_with_album();
        state.navigate(album_route()).unwrap();
        let id = Uuid::from_u128(42);
        let first = state.page_for(id, false).unwrap();
        assert!(matches!(first, PageAsk::Ask(..)));

        for again in [false, true] {
            assert!(matches!(state.page_for(id, again), Ok(PageAsk::Wait(_))));
        }
        state.finish_page(id, Ok(album_songs())).unwrap();
        assert!(matches!(state.page_for(id, false), Ok(PageAsk::Done(_))));
    }

    #[test]
    fn a_request_for_a_page_that_was_dropped_unanswered_is_made_again() {
        let mut state = state_with_album();
        state.navigate(album_route()).unwrap();
        let id = Uuid::from_u128(42);
        let first = state.page_for(id, false).unwrap();

        drop(first);

        assert!(matches!(state.page_for(id, false), Ok(PageAsk::Ask(..))));
    }

    #[test]
    fn a_page_with_no_songs_is_empty_and_is_not_asked_again() {
        let mut state = state_with_album();
        state.navigate(album_route()).unwrap();
        let id = Uuid::from_u128(42);
        state.page_for(id, false).unwrap();

        let view = state.finish_page(id, Ok(Vec::new())).unwrap();

        assert_eq!(view.status, PageStatus::Empty);
        assert!(matches!(state.page_for(id, false), Ok(PageAsk::Done(_))));
    }

    #[test]
    fn each_failure_to_load_a_page_has_its_status_and_is_asked_again_only_on_request() {
        for (error, status) in [
            (ServiceError::Offline, PageStatus::Offline),
            (ServiceError::Unexpected, PageStatus::Unexpected),
            (ServiceError::Expired, PageStatus::Blocked),
            (ServiceError::RateLimited, PageStatus::Blocked),
            (
                ServiceError::Gate(GateError::CoolingDown),
                PageStatus::Blocked,
            ),
            (ServiceError::Gate(GateError::Paused), PageStatus::Blocked),
            (
                ServiceError::Gate(GateError::Superseded),
                PageStatus::Loading,
            ),
        ] {
            let mut state = state_with_album();
            state.navigate(album_route()).unwrap();
            let id = Uuid::from_u128(42);
            state.page_for(id, false).unwrap();

            let view = state.finish_page(id, Err(error)).unwrap();

            assert_eq!((view.status, view.tracks.len()), (status, 0), "{error:?}");
            // A failure stays as it is; only a retry, or a page that was never
            // answered, is asked for again.
            let held = status != PageStatus::Loading;
            assert_eq!(
                matches!(state.page_for(id, false), Ok(PageAsk::Ask(..))),
                !held,
                "{error:?}"
            );
            assert!(
                matches!(state.page_for(id, true), Ok(PageAsk::Ask(..))),
                "{error:?}"
            );
        }
    }

    #[test]
    fn a_failed_page_is_not_asked_again_when_it_is_opened_again() {
        let mut state = AppState::default();
        let ticket = submit(&mut state, "ada");
        let mut found = match found_hits() {
            Parsed::Found(f) => *f,
            Parsed::NoResults => unreachable!(),
        };
        let mut second = found.albums[0].clone();
        second.id = Uuid::from_u128(43);
        second.title = "Other".to_owned();
        found.albums.push(second);
        state
            .finish_search(&ticket, Ok(Parsed::Found(Box::new(found))))
            .unwrap();
        let (first, other) = (Uuid::from_u128(42), Uuid::from_u128(43));

        state.navigate(album_route()).unwrap();
        state.page_for(first, false).unwrap();
        state
            .finish_page(first, Err(ServiceError::Offline))
            .unwrap();
        // Another hit is opened, then the failed one again.
        state.navigate(Route::Hit { id: other }).unwrap();
        state.page_for(other, false).unwrap();
        state
            .finish_page(other, Err(ServiceError::Offline))
            .unwrap();
        state.navigate(Route::Hit { id: first }).unwrap();

        let held = state.page_for(first, false).unwrap();
        assert!(
            matches!(held, PageAsk::Done(_)),
            "the failure is shown again"
        );
        assert_eq!(state.page_for(first, false).unwrap(), held);
        assert!(matches!(state.page_for(first, true), Ok(PageAsk::Ask(..))));
    }

    #[test]
    fn the_songs_of_a_page_are_picked_queued_and_pictured_like_search_results() {
        let mut state = state_with_album();
        state.navigate(album_route()).unwrap();
        let id = Uuid::from_u128(42);
        state.page_for(id, false).unwrap();
        state.finish_page(id, Ok(album_songs())).unwrap();

        let (source, row) = state.search_pick(Uuid::from_u128(62), None).unwrap();
        assert_eq!(source.kind, SourceKind::YouTube);
        assert_eq!(row.title, "Second");
        assert_eq!(
            state.result_track(Uuid::from_u128(61)).unwrap().title,
            "First"
        );
        assert_eq!(
            state.result_artwork(Uuid::from_u128(61)).as_deref(),
            Some("https://art.invalid/61.jpg")
        );
        // The page's own picture is the hit's.
        assert_eq!(
            state.result_artwork(id).as_deref(),
            Some("https://art.invalid/a.jpg")
        );
    }

    #[test]
    fn a_page_stays_open_when_the_search_it_came_from_changes() {
        let mut state = state_with_album();
        state.navigate(album_route()).unwrap();
        let id = Uuid::from_u128(42);
        state.page_for(id, false).unwrap();
        state.finish_page(id, Ok(album_songs())).unwrap();

        state.submit_search("something else", SourceFilter::All);

        assert!(matches!(state.page_for(id, false), Ok(PageAsk::Done(_))));
        assert!(state.search_pick(Uuid::from_u128(61), None).is_ok());
    }

    #[test]
    fn opening_another_hit_drops_the_first_and_its_late_answer() {
        let mut state = AppState::default();
        let ticket = submit(&mut state, "ada");
        let mut found = match found_hits() {
            Parsed::Found(f) => *f,
            Parsed::NoResults => unreachable!(),
        };
        let mut second = found.albums[0].clone();
        second.id = Uuid::from_u128(43);
        second.title = "Other".to_owned();
        found.albums.push(second);
        state
            .finish_search(&ticket, Ok(Parsed::Found(Box::new(found))))
            .unwrap();
        let (first, other) = (Uuid::from_u128(42), Uuid::from_u128(43));
        state.navigate(album_route()).unwrap();
        state.page_for(first, false).unwrap();

        state.navigate(Route::Hit { id: other }).unwrap();

        assert!(!state.is_page_wanted(first));
        assert_eq!(
            state.finish_page(first, Ok(album_songs())),
            Err(StateError::NoPage { id: first })
        );
        assert!(state.search_pick(Uuid::from_u128(61), None).is_err());
        assert!(state.is_page_wanted(other));
    }

    /// The album's page, open and answered with `tracks`.
    fn answered(tracks: Vec<crate::catalog::Track>) -> (AppState, Uuid) {
        let mut state = state_with_album();
        state.navigate(album_route()).unwrap();
        let id = Uuid::from_u128(42);
        state.page_for(id, false).unwrap();
        state.finish_page(id, Ok(tracks)).unwrap();
        (state, id)
    }

    #[test]
    fn a_ready_page_gives_all_its_songs_in_order() {
        let (state, id) = answered(album_songs());

        assert_eq!(state.page_tracks(id, None), Ok(album_songs()));
    }

    #[test]
    fn a_page_gives_the_songs_of_one_album_when_asked_for_it() {
        let album = |n, title: &str, name: Option<&str>| {
            let mut track = song(title);
            track.id = Uuid::from_u128(n);
            track.album = name.map(str::to_owned);
            track
        };
        let songs = vec![
            album(1, "First", Some("Dawn")),
            album(2, "Loose", None),
            album(3, "Second", Some("Dusk")),
            album(4, "Third", Some("Dawn")),
        ];
        let (state, id) = answered(songs.clone());

        let dawn = vec![songs[0].clone(), songs[3].clone()];
        assert_eq!(state.page_tracks(id, Some("Dawn")), Ok(dawn));
        assert_eq!(state.page_tracks(id, Some("Noon")), Ok(Vec::new()));
    }

    #[test]
    fn only_the_open_page_that_is_ready_gives_songs() {
        let id = Uuid::from_u128(42);
        let refused = Err(StateError::NoPage { id });

        let mut state = state_with_album();
        assert_eq!(state.page_tracks(id, None), refused, "closed");

        state.navigate(album_route()).unwrap();
        state.page_for(id, false).unwrap();
        assert_eq!(state.page_tracks(id, None), refused, "loading");

        state.finish_page(id, Err(ServiceError::Offline)).unwrap();
        assert_eq!(state.page_tracks(id, None), refused, "failed");

        let (empty, _) = answered(Vec::new());
        assert_eq!(empty.page_tracks(id, None), refused, "empty");

        let (ready, _) = answered(album_songs());
        let other = Uuid::from_u128(43);
        assert_eq!(
            ready.page_tracks(other, None),
            Err(StateError::NoPage { id: other }),
            "another page"
        );
    }

    #[test]
    fn a_hit_and_a_song_of_either_service_have_pictures_by_id() {
        let mut state = AppState::default();
        let (youtube, soundcloud) = submit_both(&mut state, "ada");
        let mut found = Results::of_songs(vec![song("Live")]);
        found.albums = match found_hits() {
            Parsed::Found(f) => f.albums,
            Parsed::NoResults => unreachable!(),
        };
        found.top = Some(crate::catalog::Top {
            best: found.albums[0].clone(),
            songs: vec![],
        });
        state
            .finish_search(&youtube, Ok(Parsed::Found(Box::new(found))))
            .unwrap();
        state.finish_search(&soundcloud, clouds(&["Rain"])).unwrap();

        let picture = |n| state.result_artwork(Uuid::from_u128(n));
        assert_eq!(picture(42).as_deref(), Some("https://art.invalid/a.jpg"));
        assert_eq!(picture(7).as_deref(), Some("https://art.invalid/7.jpg"));
        assert_eq!(picture(100).as_deref(), Some("https://art.invalid/100.jpg"));
        assert_eq!(picture(1), None);
    }
}
