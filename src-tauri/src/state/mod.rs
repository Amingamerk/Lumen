//! Navigation, search and catalog state. Rust owns it; the UI mirrors it
//! through IPC.

mod history;
mod merge;
mod page;
mod route;
mod search;

pub use history::Step;
pub use page::PageAsk;
pub use route::{Route, wants_kept_list, wants_list};
pub use search::{Cached, Service, Submitted, Ticket};

use std::collections::HashMap;
use std::sync::Arc;

use serde::Serialize;
use uuid::Uuid;

use crate::catalog::{
    Catalog, CollectionDetail, Hit, HitPageView, HitRow, Library, PageStatus, Results, SearchKind,
    SearchStatus, SearchView, SourceFilter, SourceKind, SourceRef, Track, TrackRow, TrackSlice,
};
use crate::library::{Match, Owner};
use crate::sources::youtube::{GateError, Parsed, ServiceError, search_key};

use history::{History, Visit};
use merge::Row;
use page::{Asking, FAILURES, OpenedPage};
use search::{SERVICES, SearchState, combined};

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

fn unknown_collection(id: &str) -> StateError {
    StateError::UnknownCollection { id: id.to_owned() }
}

#[derive(Debug)]
pub struct AppState {
    navigation: NavigationState,
    /// Where back and forward lead.
    history: History,
    /// Shared with the player, which has a lock of its own.
    catalog: Arc<Catalog>,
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
        Self::with_catalog(args, Arc::default())
    }

    /// The state the app runs with: no sample collections. Playlists are the
    /// user's, kept in the library.
    pub fn without_samples<I>(args: I) -> Self
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        Self::with_catalog(args, Arc::new(Catalog::empty()))
    }

    fn with_catalog<I>(args: I, catalog: Arc<Catalog>) -> Self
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
                revision: 0,
            },
            history: History::default(),
            catalog,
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
        // The playlist route shows albums too.
        if let Route::Playlist { id } = &route
            && self.catalog.collection(id).is_none()
        {
            return Err(unknown_collection(id));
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
        Visit { route, hit }
    }

    fn leave_for(&mut self, route: Route, leaving: Visit) -> Option<NavigationState> {
        if route == self.navigation.route {
            return None;
        }
        self.history.record(leaving);
        Some(self.show(route))
    }

    fn show(&mut self, route: Route) -> NavigationState {
        self.navigation = NavigationState {
            route,
            queue_open: self.navigation.queue_open,
            can_go_back: self.history.can_go_back(),
            can_go_forward: self.history.can_go_forward(),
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
        Some(self.show(next.route))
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
        changed.then(|| self.show(route))
    }

    /// Shows or hides the queue panel.
    pub fn toggle_queue(&mut self) -> NavigationState {
        self.navigation.queue_open = !self.navigation.queue_open;
        self.navigation.revision += 1;
        self.navigation.clone()
    }

    pub fn catalog(&self) -> Arc<Catalog> {
        Arc::clone(&self.catalog)
    }

    pub fn library(&self) -> Library {
        self.catalog.library()
    }

    /// The playlist or album a playlist route points at, with its totals.
    pub fn collection(&self, id: &str) -> Result<CollectionDetail, StateError> {
        self.catalog
            .collection_detail(id)
            .ok_or_else(|| unknown_collection(id))
    }

    /// The rows of that Collection the UI is about to show.
    pub fn track_slice(
        &self,
        playlist_id: &str,
        offset: usize,
        limit: usize,
    ) -> Result<TrackSlice, StateError> {
        self.catalog
            .track_slice(playlist_id, offset, limit)
            .ok_or_else(|| unknown_collection(playlist_id))
    }

    /// What to resolve and the row to show when `track_id` is chosen among the
    /// live results, from the source the user asked for, if any. A Spotify song
    /// is not resolved: [`Self::spotify_pick`] is for that.
    pub fn search_pick(
        &self,
        track_id: Uuid,
        from: Option<SourceKind>,
    ) -> Result<(SourceRef, TrackRow), StateError> {
        let missing = StateError::NotInSearch { id: track_id };
        let track = self.found_track(track_id).ok_or(missing)?;
        let source = match from {
            None => track.playable_source(),
            Some(SourceKind::Spotify) => None,
            Some(kind) => track.sources.iter().find(|source| source.kind == kind),
        };
        let source = source.ok_or(StateError::NothingToPlay)?;
        Ok((source.clone(), TrackRow::from(track)))
    }

    /// The row of the Search that shows `id` or showed it before, or that the
    /// hit `id` went into.
    fn found_row(&self, id: Uuid) -> Option<&Row> {
        let rows = &self.search.rows;
        rows.shown(id)
            .or_else(|| rows.of_hit(id))
            .or_else(|| rows.of_hit(*self.search.former.get(&id)?))
    }

    fn found_track(&self, id: Uuid) -> Option<&Track> {
        let search = &self.search;
        let listed = self.opened.iter().flat_map(|page| &page.tracks);
        self.found_row(id)
            .map(|row| &row.track)
            .or_else(|| {
                SERVICES
                    .iter()
                    .find_map(|&service| search.share(service).found.track(id))
            })
            .or_else(|| listed.into_iter().find(|track| track.id == id))
    }

    /// The album, artist or playlist among the live results, or the page that
    /// is open, if it has a page to open.
    fn openable_hit(&self, id: Uuid) -> Option<&Hit> {
        let search = &self.search;
        let opened = self.opened.iter().map(|page| &page.hit);
        SERVICES
            .iter()
            .find_map(|&service| search.share(service).found.hit(id))
            .or_else(|| opened.into_iter().find(|hit| hit.id == id))
            .filter(|hit| hit.page.is_some())
    }

    /// Makes the hit `id` the page that is open, unless it already is. A page
    /// that failed before keeps its failure, so nothing is sent until the user
    /// asks for a retry.
    fn open_hit(&mut self, id: Uuid) -> Result<(), StateError> {
        if self.opened.as_ref().is_some_and(|page| page.hit.id == id) {
            return Ok(());
        }
        let hit = self
            .openable_hit(id)
            .cloned()
            .ok_or(StateError::NoPage { id })?;
        self.open_page(hit);
        Ok(())
    }

    fn open_page(&mut self, hit: Hit) {
        if self
            .opened
            .as_ref()
            .is_some_and(|page| page.hit.id == hit.id)
        {
            return;
        }
        let status = self
            .failures
            .iter()
            .find(|(failed, _)| *failed == hit.id)
            .map_or(PageStatus::Loading, |(_, status)| *status);
        self.opened = Some(OpenedPage {
            hit,
            status,
            tracks: Vec::new(),
            out: None,
        });
    }

    /// What the page of the hit `id` needs: its songs if they are held, or the
    /// hit to ask the service about. The page has to be the one that is open. A
    /// failure is shown again rather than asked again, unless `again` says the
    /// user asked for a retry.
    pub fn page_for(&mut self, id: Uuid, again: bool) -> Result<PageAsk, StateError> {
        let page = self
            .opened
            .as_mut()
            .filter(|page| page.hit.id == id)
            .ok_or(StateError::NoPage { id })?;
        if page.status == PageStatus::Loading
            && let Some(out) = page.out.as_ref().filter(|out| out.is_out())
        {
            return Ok(PageAsk::Wait(out.clone()));
        }
        let held = match page.status {
            PageStatus::Ready | PageStatus::Empty => true,
            PageStatus::Offline | PageStatus::Unexpected | PageStatus::Blocked => !again,
            PageStatus::Loading => false,
        };
        if held {
            return Ok(PageAsk::Done(page.view()));
        }
        page.status = PageStatus::Loading;
        let (asking, landing) = Asking::new();
        page.out = Some(landing);
        Ok(PageAsk::Ask(page.hit.clone(), asking))
    }

    /// The songs of the open page `id`, in the order it lists them, or those
    /// of one `album` among them. Refused unless that page is the one that is
    /// open and its songs are in.
    pub fn page_tracks(&self, id: Uuid, album: Option<&str>) -> Result<Vec<Track>, StateError> {
        let page = self
            .opened
            .as_ref()
            .filter(|page| page.hit.id == id && page.status == PageStatus::Ready)
            .ok_or(StateError::NoPage { id })?;
        let listed = page.tracks.iter();
        Ok(listed
            .filter(|track| album.is_none_or(|name| track.album.as_deref() == Some(name)))
            .cloned()
            .collect())
    }

    /// Whether the page of `id` is still the one that is open, as a request for
    /// its songs waits its turn.
    pub fn is_page_wanted(&self, id: Uuid) -> bool {
        self.opened.as_ref().is_some_and(|page| page.hit.id == id)
    }

    /// Takes the answer to a request for the songs of the page `id`. An answer
    /// for a page that is no longer open is refused.
    pub fn finish_page(
        &mut self,
        id: Uuid,
        outcome: Result<Vec<Track>, ServiceError>,
    ) -> Result<HitPageView, StateError> {
        let page = self
            .opened
            .as_mut()
            .filter(|page| page.hit.id == id)
            .ok_or(StateError::NoPage { id })?;
        page.out = None;
        page.status = match outcome {
            Ok(tracks) => {
                page.status = if tracks.is_empty() {
                    PageStatus::Empty
                } else {
                    PageStatus::Ready
                };
                page.tracks = tracks;
                page.status
            }
            Err(ServiceError::Offline) => PageStatus::Offline,
            Err(
                ServiceError::Unexpected
                | ServiceError::NoClientId
                | ServiceError::Unsaved
                | ServiceError::Unreadable,
            ) => PageStatus::Unexpected,
            Err(ServiceError::Gate(GateError::Superseded)) => PageStatus::Loading,
            Err(
                ServiceError::Disconnected
                | ServiceError::Expired
                | ServiceError::Gate(GateError::CoolingDown | GateError::Paused)
                | ServiceError::Rejected
                | ServiceError::RateLimited
                | ServiceError::Blocked
                | ServiceError::SearchPaused
                | ServiceError::Changed,
            ) => PageStatus::Blocked,
        };
        let view = page.view();
        self.failures.retain(|(failed, _)| *failed != id);
        if matches!(
            view.status,
            PageStatus::Offline | PageStatus::Unexpected | PageStatus::Blocked
        ) {
            if self.failures.len() >= FAILURES {
                self.failures.remove(0);
            }
            self.failures.push((id, view.status));
        }
        Ok(view)
    }

    /// The live result `id` if only Spotify's web player can play it.
    pub fn web_pick(&self, id: Uuid) -> Option<Track> {
        self.spotify_pick(id)
            .filter(|track| track.playable_source().is_none())
    }

    /// The live result `id` if Spotify has it, for the web player.
    pub fn spotify_pick(&self, id: Uuid) -> Option<Track> {
        let track = self.found_track(id)?;
        let on_spotify = track
            .sources
            .iter()
            .any(|source| source.kind == SourceKind::Spotify);
        on_spotify.then(|| track.clone())
    }

    /// Whether the playback account can be searched on. A search under way
    /// takes it up with the next change of the view.
    pub fn set_spotify_connected(&mut self, connected: bool) {
        self.search.spotify_connected = connected;
        self.search.arrange();
    }

    /// The refs of every song the live search found, for the library to say
    /// which of them it holds.
    pub fn found_refs(&self) -> Vec<SourceRef> {
        SERVICES
            .iter()
            .flat_map(|&service| {
                let found = &self.search.share(service).found;
                let card = found.top.iter().flat_map(|top| &top.songs);
                found.songs.iter().chain(card)
            })
            .flat_map(|track| track.sources.iter().cloned())
            .collect()
    }

    /// The Matches keeping a row would make, with what each stream's hit said,
    /// and the revision of the view they are of.
    pub fn row_matches(&self) -> (u64, Vec<(Match, Track)>) {
        let matches = self.search.rows.matches().collect();
        (self.search.revision, matches)
    }

    /// Takes what the library holds of the refs `asked`: a row goes by the id
    /// its song is kept under. The view, if that changed any row.
    pub fn note_owners(
        &mut self,
        asked: &[SourceRef],
        owners: HashMap<SourceRef, Owner>,
    ) -> Option<SearchView> {
        for reference in asked {
            self.search.owners.remove(reference);
        }
        self.search.owners.extend(owners);
        if !self.search.arrange() {
            return None;
        }
        self.search.revision += 1;
        Some(self.search_view())
    }

    /// The song with this id among the live results or on the open page.
    pub fn result_track(&self, id: Uuid) -> Option<Track> {
        self.found_track(id).cloned()
    }

    /// The song a like, a queue or an add is about, as far as the state knows
    /// it. The live results stand for their ids only where they show: elsewhere
    /// the library's own Track is meant, and the caller asks it.
    pub fn acted_on(&self, id: Uuid) -> Option<Track> {
        match self.navigation.route {
            Route::Search | Route::Hit { .. } => self.known_track(id),
            _ => self.catalog.track(id).cloned(),
        }
    }

    /// The Track with this id, from the live results or the catalog.
    pub fn known_track(&self, id: Uuid) -> Option<Track> {
        let live = self.found_track(id);
        live.or_else(|| self.catalog.track(id)).cloned()
    }

    /// Where the picture of a song or hit among the live results lives.
    pub fn result_artwork(&self, id: Uuid) -> Option<String> {
        let opened = self.opened.iter().flat_map(|page| {
            let hit = (page.hit.id == id).then_some(page.hit.artwork_url.as_deref());
            let track = page.tracks.iter().find(|track| track.id == id);
            hit.flatten()
                .or_else(|| track.and_then(|track| track.artwork_url.as_deref()))
        });
        let row = self.found_row(id);
        row.and_then(|row| row.track.artwork_url.as_deref())
            .or_else(|| {
                SERVICES
                    .iter()
                    .find_map(|&service| self.search.share(service).found.artwork(id))
            })
            .or_else(|| opened.into_iter().next())
            .map(str::to_owned)
    }

    /// Enter on the Search view. A ticket means that service has to be asked.
    pub fn submit_search(&mut self, query: &str, filter: SourceFilter) -> Submitted {
        let search = &mut self.search;
        let kind = search.kind;
        let same_filter = search.filter == filter;
        search.filter = filter;
        let in_flight = |search: &SearchState, service: Service| {
            let key = search_key(query, service.kind(kind));
            search.share(service).pending == Some(key)
        };
        // Enter again on a query in flight changes nothing.
        if same_filter
            && SERVICES
                .iter()
                .any(|&s| search.includes(s) && in_flight(search, s))
        {
            return Submitted::default();
        }
        if search.query != query {
            search.owners.clear();
            search.former.clear();
        }
        search.query = query.to_owned();
        let blank = query.trim().is_empty();
        let mut tickets = Vec::new();
        for service in SERVICES {
            // The same query already on its way is left to arrive.
            if in_flight(search, service) {
                continue;
            }
            search.reset(service);
            if !blank && search.includes(service) {
                tickets.push(search.ask(service));
            }
        }
        Submitted {
            view: Some(self.next_search_view()),
            tickets,
        }
    }

    /// Whether this ticket is still its service's newest.
    pub fn is_newest_search(&self, ticket: &Ticket) -> bool {
        self.search.share(ticket.service).number == ticket.number
    }

    /// Takes the answer to a ticket. Only the newest one counts.
    pub fn finish_search(
        &mut self,
        ticket: &Ticket,
        outcome: Result<Parsed, ServiceError>,
    ) -> Option<SearchView> {
        if !self.is_newest_search(ticket) {
            return None;
        }
        let share = self.search.share_mut(ticket.service);
        share.pending = None;
        share.status = match outcome {
            Ok(found) => share.keep(found),
            Err(ServiceError::Offline) => SearchStatus::Offline,
            Err(
                ServiceError::Unexpected
                | ServiceError::NoClientId
                | ServiceError::Unsaved
                | ServiceError::Unreadable,
            ) => SearchStatus::Unexpected,
            Err(ServiceError::Gate(GateError::Superseded)) => SearchStatus::Idle,
            Err(
                ServiceError::Disconnected
                | ServiceError::Expired
                | ServiceError::Gate(GateError::CoolingDown | GateError::Paused)
                | ServiceError::Rejected
                | ServiceError::RateLimited
                | ServiceError::Blocked,
            ) => SearchStatus::Blocked,
            Err(ServiceError::SearchPaused) => SearchStatus::Paused,
            Err(ServiceError::Changed) => SearchStatus::Changed,
        };
        Some(self.next_search_view())
    }

    /// The type chip.
    #[cfg(test)]
    pub fn search_kind(&self) -> SearchKind {
        self.search.kind
    }

    /// The query and the type chip a chip change shows, read as one.
    pub fn submitted(&self) -> (String, SearchKind) {
        (self.search.query.clone(), self.search.kind)
    }

    /// Switches the source chip. `cached` is what the caches hold for `query`
    /// under the type chip `kind`; nothing is ever sent.
    pub fn set_search_filter(
        &mut self,
        filter: SourceFilter,
        query: &str,
        kind: SearchKind,
        mut cached: Cached,
    ) -> SearchView {
        let search = &mut self.search;
        search.filter = filter;
        // Another search may have been submitted since the caches were read.
        let current = query == search.query && kind == search.kind;
        for service in SERVICES {
            if search.includes(service) {
                let key = search.key(service);
                let found = cached.take(service);
                let found = if current { found } else { Ok(None) };
                search.share_mut(service).show(found, &key);
            }
        }
        self.next_search_view()
    }

    /// The chip's type is the one now asked for. What is cached shows at once;
    /// anything else is searched for, one request to each service the type
    /// concerns, through a ticket. `cached` is what the caches hold for `query`
    /// under this chip. The SoundCloud and Spotify chips keep what they show.
    pub fn set_search_kind(
        &mut self,
        kind: SearchKind,
        query: &str,
        mut cached: Cached,
    ) -> Submitted {
        let search = &mut self.search;
        search.kind = kind;
        let mut tickets = Vec::new();
        let typed = matches!(search.filter, SourceFilter::All | SourceFilter::YouTube);
        if typed {
            // Another search may have been submitted since the caches were read.
            let current = query == search.query;
            let blank = search.query.trim().is_empty();
            for service in SERVICES {
                let found = cached.take(service);
                let found = if current { found } else { Ok(None) };
                if !search.includes(service) {
                    // Whatever this service was being asked is not wanted now.
                    if search.share(service).pending.is_some() {
                        search.reset(service);
                    }
                    continue;
                }
                let key = search.key(service);
                let on_its_way = search.share(service).pending.as_ref() == Some(&key);
                if matches!(found, Ok(None)) && on_its_way {
                    search.share_mut(service).show(found, &key);
                    continue;
                }
                search.reset(service);
                if matches!(found, Ok(None)) && !blank {
                    tickets.push(search.ask(service));
                } else {
                    search.share_mut(service).show(found, &key);
                }
            }
        }
        Submitted {
            view: Some(self.next_search_view()),
            tickets,
        }
    }

    /// The service's account changed, so what its searches found is gone.
    pub fn forget_live_search(&mut self, service: Service) -> SearchView {
        self.search.reset(service);
        self.next_search_view()
    }

    /// The submitted search as the chosen chips show it.
    pub fn search_view(&self) -> SearchView {
        let search = &self.search;
        let youtube = search.shown(Service::YouTube);
        let soundcloud = search.shown(Service::SoundCloud);
        let spotify = search.shown(Service::Spotify);
        let shares = [youtube, soundcloud, spotify];
        let statuses = shares.map(|share| share.map(|share| share.status));
        let found = youtube.map(|share| &share.found);
        let hits = |list: fn(&Results) -> &Vec<Hit>| {
            let hits = found.map(list).into_iter().flatten();
            hits.map(HitRow::from).collect()
        };
        SearchView {
            revision: search.revision,
            query: search.query.clone(),
            filter: search.filter,
            kind: search.kind,
            status: combined(statuses),
            youtube: statuses[0].unwrap_or_default(),
            soundcloud: statuses[1].unwrap_or_default(),
            spotify: statuses[2].unwrap_or_default(),
            top: found
                .and_then(|found| found.top.as_ref())
                .map(|top| search.top_view(top)),
            tracks: search.rows.listed().map(Row::table_row).collect(),
            albums: hits(|found| &found.albums),
            artists: hits(|found| &found.artists),
            playlists: hits(|found| &found.playlists),
        }
    }

    fn next_search_view(&mut self) -> SearchView {
        self.search.revision += 1;
        self.search.arrange();
        self.search_view()
    }
}

#[cfg(test)]
pub(super) mod test_support {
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
    use std::sync::Arc;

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
        assert_eq!(
            state.collection(LONG_PLAYLIST_ID).map(|c| c.track_count),
            Ok(5_000)
        );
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
    fn the_app_starts_without_sample_collections() {
        let state = AppState::without_samples(["lumen.exe"]);

        assert!(state.library().playlists.is_empty());
        assert!(state.library().albums.is_empty());
        assert_eq!(state.snapshot().navigation.route, Route::Home);
    }

    #[test]
    fn a_playlist_the_library_vouches_for_can_be_opened() {
        let mut state = AppState::without_samples(["lumen.exe"]);
        let route = playlist_route("7d444840-9dc0-4c2b-86da-0e2c0c0a6a11");

        assert!(state.navigate(route.clone()).is_err());
        let changed = state.navigate_known(route.clone());

        assert_eq!(changed.map(|n| n.route), Some(route));
    }

    #[test]
    fn leaving_a_playlist_that_is_gone_goes_to_the_library() {
        let mut state = AppState::without_samples(["lumen.exe"]);
        state.navigate_known(playlist_route("mine"));

        assert_eq!(state.leave_playlist("other"), None);
        let left = state.leave_playlist("mine").unwrap();

        assert_eq!(left.route, Route::Library);
        assert_eq!(state.snapshot().navigation, left);
    }

    #[test]
    fn navigates_to_every_collection_in_the_library() {
        let mut state = AppState::default();
        let library = state.library();
        let ids: Vec<String> = library
            .playlists
            .iter()
            .chain(&library.albums)
            .map(|c| c.id.clone())
            .collect();
        assert!(!ids.is_empty());

        for id in ids {
            state.navigate(playlist_route(&id)).unwrap();

            assert_eq!(state.snapshot().navigation.route, playlist_route(&id));
            assert_eq!(state.collection(&id).map(|c| c.summary.id), Ok(id));
        }
    }

    #[test]
    fn navigates_to_an_album() {
        let mut state = AppState::default();
        let albums = state.library().albums;
        let album = &albums.first().expect("the library has an album").id;

        let changed = state.navigate(playlist_route(album)).unwrap();

        assert_eq!(changed.map(|n| n.route), Some(playlist_route(album)));
    }

    #[test]
    fn rejects_an_unknown_collection_lookup() {
        assert_eq!(
            AppState::default().collection("nope"),
            Err(StateError::UnknownCollection {
                id: "nope".to_owned()
            })
        );
    }

    #[test]
    fn slices_the_tracks_of_a_collection() {
        let state = AppState::default();

        let slice = state.track_slice("night-shift", 1, 2).unwrap();

        assert_eq!((slice.total, slice.offset, slice.tracks.len()), (5, 1, 2));
        assert_eq!(
            state.collection("night-shift").map(|c| c.track_count),
            Ok(slice.total)
        );
    }

    #[test]
    fn rejects_a_slice_of_an_unknown_collection() {
        assert_eq!(
            AppState::default().track_slice("nope", 0, 50),
            Err(StateError::UnknownCollection {
                id: "nope".to_owned()
            })
        );
    }

    #[test]
    fn opens_the_long_playlist() {
        let mut state = AppState::default();

        let changed = state.navigate(playlist_route(LONG_PLAYLIST_ID)).unwrap();

        assert!(changed.is_some());
        assert_eq!(
            state.collection(LONG_PLAYLIST_ID).map(|c| c.track_count),
            Ok(5_000)
        );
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
    fn shares_one_catalog_with_the_player() {
        let state = AppState::default();

        assert!(Arc::ptr_eq(&state.catalog(), &state.catalog()));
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
                "revision": 0
            } })
        );
    }
}
