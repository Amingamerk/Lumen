//! Navigation and search state. Rust owns it; the UI mirrors it
//! through IPC.

mod history;
mod merge;
mod page;
mod pages;
mod route;
mod search;
#[cfg(test)]
mod search_tests;

pub use history::Step;
pub use page::PageAsk;
pub use route::{Route, wants_kept_list, wants_list};
#[cfg(any(test, feature = "test-support"))]
pub use search::Submitted;
pub use search::{Cached, Service, Ticket};

use serde::Serialize;
use uuid::Uuid;

use crate::catalog::PageStatus;
#[cfg(test)]
use crate::catalog::SourceFilter;

use history::{History, Visit};
use page::OpenedPage;
use search::SearchState;

/// The current route plus a counter that grows with every change, so the UI can
/// drop a snapshot that arrives after a newer event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NavigationState {
    pub route: Route,
    /// Whether the queue panel is showing.
    pub queue_open: bool,
    /// Whether there is an earlier place to go back to.
    pub can_go_back: bool,
    pub can_go_forward: bool,
    /// Names this place in the history. Back and forward bring it again, so the
    /// UI can put the page back as it was left.
    pub entry: u64,
    pub revision: u64,
}

/// Everything the UI needs to draw the shell on start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AppSnapshot {
    pub navigation: NavigationState,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum StateError {
    #[error("no playlist or album has the id “{id}”")]
    UnknownCollection { id: String },
    #[error("the last search did not find the track {id}")]
    NotInSearch { id: Uuid },
    #[error("this song has nothing to play from")]
    NothingToPlay,
    #[error("the result {id} has no page to open")]
    NoPage { id: Uuid },
}

#[derive(Debug)]
pub struct AppState {
    navigation: NavigationState,
    /// Where back and forward lead.
    history: History,
    search: SearchState,
    /// The page of the hit that was opened last.
    opened: Option<OpenedPage>,
    /// How recently opened pages failed, so opening one again shows the failure
    /// without a request until the user asks for a retry.
    failures: Vec<(Uuid, PageStatus)>,
}

impl Default for AppState {
    fn default() -> Self {
        Self::from_args(std::iter::empty::<&str>())
    }
}

impl AppState {
    /// Builds the starting state for the given command-line arguments.
    pub fn from_args<I>(args: I) -> Self
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        Self {
            navigation: NavigationState {
                route: Route::from_args(args),
                queue_open: false,
                can_go_back: false,
                can_go_forward: false,
                entry: 0,
                revision: 0,
            },
            history: History::default(),
            search: SearchState::default(),
            opened: None,
            failures: Vec::new(),
        }
    }

    pub fn snapshot(&self) -> AppSnapshot {
        AppSnapshot {
            navigation: self.navigation.clone(),
        }
    }

    /// Switches the main frame to `route`. Returns the new navigation state, or
    /// `None` when that route is already showing.
    pub fn navigate(&mut self, route: Route) -> Result<Option<NavigationState>, StateError> {
        // Only the library knows its playlists: see `navigate_known`.
        if let Route::Playlist { id } = &route {
            return Err(StateError::UnknownCollection { id: id.clone() });
        }
        // Taken first: opening a hit replaces the page that is on show.
        let leaving = self.visit();
        if let Route::Hit { id } = &route {
            self.open_hit(*id)?;
        }
        Ok(self.leave_for(route, leaving))
    }

    /// Switches to a route that is already known to exist, such as a local
    /// playlist the library holds. `None` when it is already showing.
    pub fn navigate_known(&mut self, route: Route) -> Option<NavigationState> {
        let leaving = self.visit();
        self.leave_for(route, leaving)
    }

    /// The place on show, as the history keeps it.
    fn visit(&self) -> Visit {
        let route = self.navigation.route.clone();
        let hit = match &route {
            Route::Hit { id } => self
                .opened
                .as_ref()
                .filter(|page| page.hit.id == *id)
                .map(|page| page.hit.clone()),
            _ => None,
        };
        let entry = self.navigation.entry;
        Visit { route, hit, entry }
    }

    fn leave_for(&mut self, route: Route, leaving: Visit) -> Option<NavigationState> {
        if route == self.navigation.route {
            return None;
        }
        self.history.record(leaving);
        Some(self.show(route, self.next_entry()))
    }

    /// An entry not used before: the revision of the change that first shows it.
    fn next_entry(&self) -> u64 {
        self.navigation.revision + 1
    }

    fn show(&mut self, route: Route, entry: u64) -> NavigationState {
        self.navigation = NavigationState {
            route,
            queue_open: self.navigation.queue_open,
            can_go_back: self.history.can_go_back(),
            can_go_forward: self.history.can_go_forward(),
            entry,
            revision: self.navigation.revision + 1,
        };
        self.navigation.clone()
    }

    /// Goes one place back or forward. `None` when there is none that way.
    pub fn step(&mut self, way: Step) -> Option<NavigationState> {
        let leaving = self.visit();
        let next = self.history.step(way, leaving)?;
        if let Some(hit) = next.hit {
            self.open_page(hit);
        }
        Some(self.show(next.route, next.entry))
    }

    /// Forgets the playlist `id`, which has just been removed, and moves to the
    /// Library if it is showing. `None` when nothing the UI sees has changed.
    pub fn leave_playlist(&mut self, id: &str) -> Option<NavigationState> {
        let showing = matches!(
            &self.navigation.route,
            Route::Playlist { id: shown } if shown == id
        );
        let route = if showing {
            Route::Library
        } else {
            self.navigation.route.clone()
        };
        self.history.forget_playlist(id, &route);
        let changed = showing
            || self.navigation.can_go_back != self.history.can_go_back()
            || self.navigation.can_go_forward != self.history.can_go_forward();
        let entry = if showing {
            self.next_entry()
        } else {
            self.navigation.entry
        };
        changed.then(|| self.show(route, entry))
    }

    /// Shows or hides the queue panel.
    pub fn toggle_queue(&mut self) -> NavigationState {
        self.navigation.queue_open = !self.navigation.queue_open;
        self.navigation.revision += 1;
        self.navigation.clone()
    }
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_support {
    use uuid::Uuid;

    use crate::catalog::{Results, SourceKind, SourceRef, Track};
    use crate::sources::youtube::{Parsed, ServiceError};

    use super::Route;

    pub fn playlist_route(id: &str) -> Route {
        Route::Playlist { id: id.to_owned() }
    }

    pub fn song_from(kind: SourceKind, n: u128, title: &str) -> Track {
        Track {
            id: Uuid::from_u128(n),
            title: title.to_owned(),
            artists: vec!["Ada Brook".to_owned()],
            album: None,
            duration_ms: 1_000,
            artwork_url: Some(format!("https://art.invalid/{n}.jpg")),
            isrc: None,
            sources: vec![SourceRef {
                kind,
                id: "fakeVideo01".to_owned(),
            }],
        }
    }

    pub fn song(title: &str) -> Track {
        song_from(SourceKind::YouTube, 7, title)
    }

    pub fn cloud(n: u128, title: &str) -> Track {
        song_from(SourceKind::SoundCloud, n, title)
    }

    pub fn songs(title: &str) -> Result<Parsed, ServiceError> {
        Ok(Parsed::Found(Box::new(Results::of_songs(vec![song(
            title,
        )]))))
    }

    /// SoundCloud songs with the ids 100, 101 and so on.
    pub fn clouds(titles: &[&str]) -> Result<Parsed, ServiceError> {
        let songs = (100..).zip(titles).map(|(n, title)| cloud(n, title));
        Ok(Parsed::Found(Box::new(Results::of_songs(songs.collect()))))
    }

    pub fn nothing_cached() -> super::Cached {
        cached_youtube(Ok(None))
    }

    pub fn cached_youtube(youtube: Result<Option<Parsed>, ServiceError>) -> super::Cached {
        super::Cached {
            youtube,
            soundcloud: Ok(None),
            spotify: Ok(None),
        }
    }

    /// A song only Spotify knows, with the id `n`.
    pub fn spotify_song(n: u128, title: &str) -> Track {
        Track {
            sources: vec![SourceRef {
                kind: SourceKind::Spotify,
                id: format!("{n:022}"),
            }],
            ..cloud(n, title)
        }
    }

    /// Spotify songs with the ids 200, 201 and so on.
    pub fn spots(titles: &[&str]) -> Result<Parsed, ServiceError> {
        let songs = (200..).zip(titles).map(|(n, title)| spotify_song(n, title));
        Ok(Parsed::Found(Box::new(Results::of_songs(songs.collect()))))
    }

    /// A state whose playback account is connected.
    pub fn with_spotify() -> super::AppState {
        let mut state = super::AppState::default();
        state.set_spotify_connected(true);
        state
    }

    pub fn only(mut tickets: Vec<super::Ticket>) -> super::Ticket {
        assert_eq!(tickets.len(), 1, "{tickets:?}");
        tickets.remove(0)
    }

    /// The ticket of a search that only YouTube Music is asked.
    pub fn submit(state: &mut super::AppState, query: &str) -> super::Ticket {
        only(
            state
                .submit_search(query, crate::catalog::SourceFilter::YouTube)
                .tickets,
        )
    }

    /// The two tickets of a search of both services.
    pub fn submit_both(state: &mut super::AppState, query: &str) -> (super::Ticket, super::Ticket) {
        let tickets = state
            .submit_search(query, crate::catalog::SourceFilter::All)
            .tickets;
        match <[super::Ticket; 2]>::try_from(tickets) {
            Ok([youtube, soundcloud]) => (youtube, soundcloud),
            Err(tickets) => panic!("expected two tickets, got {tickets:?}"),
        }
    }

    pub fn shown(view: &crate::catalog::SearchView) -> (crate::catalog::SearchStatus, Vec<&str>) {
        let titles = view.tracks.iter().map(|t| t.title.as_str()).collect();
        (view.status, titles)
    }

    pub fn found_hits() -> Parsed {
        let hit = |title: &str| crate::catalog::Hit {
            id: Uuid::from_u128(42),
            kind: crate::catalog::HitKind::Album,
            title: title.to_owned(),
            by: vec!["Ada Brook".to_owned()],
            detail: Some("2021".to_owned()),
            artwork_url: Some("https://art.invalid/a.jpg".to_owned()),
            page: Some(SourceRef::youtube("MPREfakeAlbum")),
        };
        Parsed::Found(Box::new(Results {
            albums: vec![hit("Night Market")],
            ..Results::default()
        }))
    }

    /// A state whose last search found one YouTube Music album, id 42, with a page.
    pub fn state_with_album() -> super::AppState {
        let mut state = super::AppState::default();
        let ticket = submit(&mut state, "ada");
        state.finish_search(&ticket, Ok(found_hits())).unwrap();
        state
    }

    pub fn album_route() -> Route {
        Route::Hit {
            id: Uuid::from_u128(42),
        }
    }

    pub fn album_songs() -> Vec<Track> {
        vec![
            song_from(SourceKind::YouTube, 61, "First"),
            song_from(SourceKind::YouTube, 62, "Second"),
        ]
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::catalog::LONG_PLAYLIST_ID;
    use crate::state::test_support::playlist_route;

    #[test]
    fn starts_on_home_at_revision_zero() {
        let navigation = AppState::default().snapshot().navigation;

        assert_eq!(navigation.route, Route::Home);
        assert_eq!(navigation.revision, 0);
    }

    #[test]
    fn app_state_from_args_with_list_starts_on_long_playlist_at_revision_zero() {
        let state = AppState::from_args(["--list"]);
        let navigation = state.snapshot().navigation;

        assert_eq!(navigation.route, playlist_route(LONG_PLAYLIST_ID));
        assert_eq!(navigation.revision, 0);
        assert!(!navigation.queue_open);
    }

    #[test]
    fn navigating_switches_the_route_and_bumps_the_revision() {
        let mut state = AppState::default();

        let first = state.navigate(Route::Search).unwrap();
        let second = state.navigate(Route::Library).unwrap();

        assert_eq!(
            first,
            Some(NavigationState {
                route: Route::Search,
                queue_open: false,
                can_go_back: true,
                can_go_forward: false,
                entry: 1,
                revision: 1
            })
        );
        assert_eq!(
            second,
            Some(NavigationState {
                route: Route::Library,
                queue_open: false,
                can_go_back: true,
                can_go_forward: false,
                entry: 2,
                revision: 2
            })
        );
        assert_eq!(state.snapshot().navigation, second.unwrap());
    }

    #[test]
    fn navigating_to_the_current_route_changes_nothing() {
        let mut state = AppState::default();

        assert_eq!(state.navigate(Route::Home), Ok(None));
        assert_eq!(state.snapshot().navigation.revision, 0);
    }

    #[test]
    fn a_playlist_the_library_vouches_for_can_be_opened() {
        let mut state = AppState::default();
        let route = playlist_route("7d444840-9dc0-4c2b-86da-0e2c0c0a6a11");

        assert!(state.navigate(route.clone()).is_err());
        let changed = state.navigate_known(route.clone());

        assert_eq!(changed.map(|n| n.route), Some(route));
    }

    #[test]
    fn leaving_a_playlist_that_is_gone_goes_to_the_library() {
        let mut state = AppState::default();
        state.navigate_known(playlist_route("mine"));

        assert_eq!(state.leave_playlist("other"), None);
        let left = state.leave_playlist("mine").unwrap();

        assert_eq!(left.route, Route::Library);
        assert_eq!(state.snapshot().navigation, left);
    }

    #[test]
    fn searching_does_not_navigate() {
        let mut state = AppState::default();

        state.submit_search("night", SourceFilter::All);

        assert_eq!(state.snapshot().navigation.revision, 0);
    }

    #[test]
    fn navigates_to_settings_and_back() {
        let mut state = AppState::default();

        let settings = state.navigate(Route::Settings).unwrap().unwrap();
        let home = state.navigate(Route::Home).unwrap().unwrap();

        assert_eq!(settings.route, Route::Settings);
        assert_eq!(home.route, Route::Home);
        assert_eq!(home.revision, settings.revision + 1);
    }

    #[test]
    fn rejects_an_unknown_playlist_and_stays_put() {
        let mut state = AppState::default();
        state.navigate(Route::Library).unwrap();

        let result = state.navigate(playlist_route("nope"));

        assert_eq!(
            result,
            Err(StateError::UnknownCollection {
                id: "nope".to_owned()
            })
        );
        assert_eq!(state.snapshot().navigation.route, Route::Library);
        assert_eq!(state.snapshot().navigation.revision, 1);
    }

    #[test]
    fn toggling_the_queue_flips_it_and_bumps_the_revision() {
        let mut state = AppState::default();

        let opened = state.toggle_queue();
        let closed = state.toggle_queue();

        assert_eq!((opened.queue_open, opened.revision), (true, 1));
        assert_eq!((closed.queue_open, closed.revision), (false, 2));
        assert_eq!(state.snapshot().navigation, closed);
    }

    #[test]
    fn navigating_keeps_the_queue_open() {
        let mut state = AppState::default();
        state.toggle_queue();

        let changed = state.navigate(Route::Library).unwrap();

        assert_eq!(changed.map(|n| n.queue_open), Some(true));
    }

    #[test]
    fn snapshot_serializes_navigation() {
        let wire = serde_json::to_value(AppState::default().snapshot()).unwrap();

        assert_eq!(
            wire,
            json!({ "navigation": {
                "route": { "view": "home" },
                "queueOpen": false,
                "canGoBack": false,
                "canGoForward": false,
                "entry": 0,
                "revision": 0
            } })
        );
    }
}
