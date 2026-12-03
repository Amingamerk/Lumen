//! Navigation, search and catalog state. Rust owns it; the UI mirrors it
//! through IPC.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::catalog::{
    Catalog, CollectionDetail, Hit, HitPageView, HitRow, Library, PageStatus, Results, SearchKind,
    SearchStatus, SearchView, SourceFilter, SourceKind, SourceRef, TopView, Track, TrackRow,
    TrackSlice, Unplayable,
};
use crate::sources::youtube::{GateError, Parsed, ServiceError, search_key};

/// The view shown in the main frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "view", rename_all = "lowercase")]
pub enum Route {
    Home,
    Search,
    Library,
    Playlist {
        id: String,
    },
    /// The page of an album, artist or playlist that a search hit opened.
    Hit {
        id: Uuid,
    },
}

/// Whether the command line asks for the 5,000-track sample playlist.
pub fn wants_list<I>(args: I) -> bool
where
    I: IntoIterator,
    I::Item: AsRef<str>,
{
    args.into_iter().any(|arg| arg.as_ref() == "--list")
}

/// Whether a `--list` run is to open the library the last one left, as
/// `scripts/milestone-check.ps1` does to restart the app on one it has filled.
pub fn wants_kept_list<I>(args: I) -> bool
where
    I: IntoIterator,
    I::Item: AsRef<str>,
{
    args.into_iter().any(|arg| arg.as_ref() == "--keep-list")
}

impl Route {
    /// Picks the opening route from command-line arguments. `--list` opens
    /// the 5,000-track playlist directly so RAM checks need no clicking.
    pub fn from_args<I>(args: I) -> Self
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        if wants_list(args) {
            Self::Playlist {
                id: crate::catalog::LONG_PLAYLIST_ID.to_owned(),
            }
        } else {
            Self::Home
        }
    }
}

/// The current route plus a counter that grows with every change, so the UI can
/// drop a snapshot that arrives after a newer event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NavigationState {
    pub route: Route,
    /// Whether the queue panel is showing.
    pub queue_open: bool,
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

/// A service the live search asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    YouTube,
    SoundCloud,
    /// Asked on the playback account, so only while one is connected.
    Spotify,
}

const SERVICES: [Service; 3] = [Service::YouTube, Service::SoundCloud, Service::Spotify];

impl Service {
    /// Whether a search under these chips has a share from this service.
    /// SoundCloud and Spotify find songs only; under their own chips the type
    /// chips are away.
    fn is_part_of(self, filter: SourceFilter, kind: SearchKind) -> bool {
        let own = match self {
            Self::YouTube => SourceFilter::YouTube,
            Self::SoundCloud => SourceFilter::SoundCloud,
            Self::Spotify => SourceFilter::Spotify,
        };
        let songs = matches!(kind, SearchKind::All | SearchKind::Songs);
        match filter {
            SourceFilter::All => self == Self::YouTube || songs,
            _ => filter == own,
        }
    }

    /// The type chip as this service is asked it.
    fn kind(self, chosen: SearchKind) -> SearchKind {
        match self {
            Self::YouTube => chosen,
            Self::SoundCloud | Self::Spotify => SearchKind::Songs,
        }
    }
}

/// A search that has to be asked of one service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ticket {
    pub service: Service,
    /// Only the service's newest ticket is still wanted.
    pub number: u64,
    pub query: String,
    pub kind: SearchKind,
}

/// What a submit or a chip change leads to.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Submitted {
    /// What to show now, if anything changed.
    pub view: Option<SearchView>,
    /// One for each service that has to be asked.
    pub tickets: Vec<Ticket>,
}

/// What each service's cache holds for the submitted query. An error says why
/// the service may not be asked.
#[derive(Debug)]
pub struct Cached {
    pub youtube: Result<Option<Parsed>, ServiceError>,
    pub soundcloud: Result<Option<Parsed>, ServiceError>,
    pub spotify: Result<Option<Parsed>, ServiceError>,
}

impl Cached {
    fn take(&mut self, service: Service) -> Result<Option<Parsed>, ServiceError> {
        let taken = match service {
            Service::YouTube => &mut self.youtube,
            Service::SoundCloud => &mut self.soundcloud,
            Service::Spotify => &mut self.spotify,
        };
        std::mem::replace(taken, Ok(None))
    }
}

/// One service's share of the live search.
#[derive(Debug, Default)]
struct Share {
    /// The number of the newest search of this service.
    number: u64,
    /// The query in flight, as the cache keys it.
    pending: Option<String>,
    status: SearchStatus,
    /// What was found, kept whole: the services' own ids stay here.
    found: Results,
}

impl Share {
    /// Takes up what the cache says about the query keyed `key`.
    fn show(&mut self, cached: Result<Option<Parsed>, ServiceError>, key: &str) {
        self.found = Results::default();
        self.status = match cached {
            Ok(Some(found)) => self.keep(found),
            Ok(None) if self.pending.as_deref() == Some(key) => SearchStatus::Loading,
            Ok(None) => SearchStatus::Idle,
            Err(ServiceError::SearchPaused) => SearchStatus::Paused,
            Err(_) => SearchStatus::Blocked,
        };
    }

    fn keep(&mut self, found: Parsed) -> SearchStatus {
        match found {
            Parsed::Found(found) => {
                self.found = *found;
                SearchStatus::Results
            }
            Parsed::NoResults => {
                self.found = Results::default();
                SearchStatus::NoResults
            }
        }
    }

    fn rows(&self) -> impl Iterator<Item = TrackRow> {
        self.found.songs.iter().map(|track| TrackRow {
            unplayable: self
                .found
                .unplayable
                .contains(&track.id)
                .then_some(Unplayable::Refused),
            ..TrackRow::from(track)
        })
    }
}

/// What was last submitted and chosen on the Search view, and what the live
/// search found.
#[derive(Debug, Default)]
struct SearchState {
    query: String,
    filter: SourceFilter,
    /// The type chip.
    kind: SearchKind,
    revision: u64,
    /// The number of the newest live search of any service.
    newest: u64,
    youtube: Share,
    soundcloud: Share,
    spotify: Share,
    /// Whether the playback account is connected.
    spotify_connected: bool,
}

impl SearchState {
    fn share(&self, service: Service) -> &Share {
        match service {
            Service::YouTube => &self.youtube,
            Service::SoundCloud => &self.soundcloud,
            Service::Spotify => &self.spotify,
        }
    }

    fn share_mut(&mut self, service: Service) -> &mut Share {
        match service {
            Service::YouTube => &mut self.youtube,
            Service::SoundCloud => &mut self.soundcloud,
            Service::Spotify => &mut self.spotify,
        }
    }

    /// Whether the search as the chips stand has a share from this service.
    fn includes(&self, service: Service) -> bool {
        let usable = service != Service::Spotify || self.spotify_connected;
        usable && service.is_part_of(self.filter, self.kind)
    }

    /// The share the chips show, if the service is part of them.
    fn shown(&self, service: Service) -> Option<&Share> {
        self.includes(service).then(|| self.share(service))
    }

    /// The submitted query as this service's cache keys it.
    fn key(&self, service: Service) -> String {
        search_key(&self.query, service.kind(self.kind))
    }

    /// Drops what the service found or is being asked: its tickets count no
    /// more.
    fn reset(&mut self, service: Service) {
        self.newest += 1;
        let number = self.newest;
        *self.share_mut(service) = Share {
            number,
            ..Share::default()
        };
    }

    /// Marks the service's share as in flight and gives the ticket for it.
    fn ask(&mut self, service: Service) -> Ticket {
        let key = self.key(service);
        let share = self.share_mut(service);
        share.pending = Some(key);
        share.status = SearchStatus::Loading;
        Ticket {
            service,
            number: share.number,
            query: self.query.clone(),
            kind: service.kind(self.kind),
        }
    }
}

/// The one status of a search: songs from any service count at once, then
/// whatever is still on its way, then an answer of nothing, then the first
/// service's reason.
fn combined(shares: [Option<SearchStatus>; 3]) -> SearchStatus {
    let shown: Vec<SearchStatus> = shares.into_iter().flatten().collect();
    [
        SearchStatus::Results,
        SearchStatus::Loading,
        SearchStatus::NoResults,
    ]
    .into_iter()
    .find(|status| shown.contains(status))
    .or_else(|| {
        shown
            .into_iter()
            .find(|status| *status != SearchStatus::Idle)
    })
    .unwrap_or_default()
}

/// The lists taken in turns, so every service shows from the top.
fn in_turns<I: Iterator<Item = TrackRow>>(mut lists: Vec<I>) -> Vec<TrackRow> {
    let mut rows = Vec::new();
    loop {
        let before = rows.len();
        for list in &mut lists {
            rows.extend(list.next());
        }
        if rows.len() == before {
            return rows;
        }
    }
}

/// The page a hit opened: the hit, and the songs its service listed.
#[derive(Debug)]
struct OpenedPage {
    hit: Hit,
    status: PageStatus,
    /// What the service listed, kept whole: the services' own ids stay here.
    tracks: Vec<Track>,
}

impl OpenedPage {
    fn view(&self) -> HitPageView {
        HitPageView {
            hit: HitRow::from(&self.hit),
            status: self.status,
            tracks: self.tracks.iter().map(TrackRow::from).collect(),
        }
    }
}

/// How many failed pages are remembered.
const FAILURES: usize = 8;

/// What opening a page has to do.
#[derive(Debug, PartialEq, Eq)]
pub enum PageAsk {
    /// The page is held already: nothing is sent.
    Done(HitPageView),
    /// The service has to be asked for the songs of this hit.
    Ask(Hit),
}

#[derive(Debug)]
pub struct AppState {
    navigation: NavigationState,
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
                revision: 0,
            },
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
        if let Route::Hit { id } = &route {
            self.open_hit(*id)?;
        }
        Ok(self.navigate_known(route))
    }

    /// Switches to a route that is already known to exist, such as a local
    /// playlist the library holds. `None` when it is already showing.
    pub fn navigate_known(&mut self, route: Route) -> Option<NavigationState> {
        if route == self.navigation.route {
            return None;
        }
        self.navigation = NavigationState {
            route,
            queue_open: self.navigation.queue_open,
            revision: self.navigation.revision + 1,
        };
        Some(self.navigation.clone())
    }

    /// Moves to the Library if the playlist `id` is showing, as it has just
    /// been removed.
    pub fn leave_playlist(&mut self, id: &str) -> Option<NavigationState> {
        match &self.navigation.route {
            Route::Playlist { id: showing } if showing == id => self.navigate_known(Route::Library),
            _ => None,
        }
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
    /// live results.
    pub fn search_pick(&self, track_id: Uuid) -> Result<(SourceRef, TrackRow), StateError> {
        let missing = StateError::NotInSearch { id: track_id };
        let track = self.found_track(track_id).ok_or(missing)?;
        let source = track.playable_source().ok_or(StateError::NothingToPlay)?;
        Ok((source.clone(), TrackRow::from(track)))
    }

    fn found_track(&self, id: Uuid) -> Option<&Track> {
        let search = &self.search;
        let listed = self.opened.iter().flat_map(|page| &page.tracks);
        SERVICES
            .iter()
            .find_map(|&service| search.share(service).found.track(id))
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
        let status = self
            .failures
            .iter()
            .find(|(failed, _)| *failed == id)
            .map_or(PageStatus::Loading, |(_, status)| *status);
        self.opened = Some(OpenedPage {
            hit,
            status,
            tracks: Vec::new(),
        });
        Ok(())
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
        let held = match page.status {
            PageStatus::Ready | PageStatus::Empty => true,
            PageStatus::Offline | PageStatus::Unexpected | PageStatus::Blocked => !again,
            PageStatus::Loading => false,
        };
        if held {
            return Ok(PageAsk::Done(page.view()));
        }
        page.status = PageStatus::Loading;
        Ok(PageAsk::Ask(page.hit.clone()))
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
            Err(ServiceError::Unexpected | ServiceError::NoClientId | ServiceError::Unsaved) => {
                PageStatus::Unexpected
            }
            Err(ServiceError::Gate(GateError::Superseded)) => PageStatus::Loading,
            Err(
                ServiceError::Disconnected
                | ServiceError::Expired
                | ServiceError::Gate(GateError::CoolingDown | GateError::Paused)
                | ServiceError::Rejected
                | ServiceError::RateLimited
                | ServiceError::Blocked
                | ServiceError::SearchPaused,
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
        let track = self.found_track(id)?;
        let on_spotify = track
            .sources
            .iter()
            .any(|source| source.kind == SourceKind::Spotify);
        (on_spotify && track.playable_source().is_none()).then(|| track.clone())
    }

    /// Whether the playback account can be searched on. A search under way
    /// takes it up with the next change of the view.
    pub fn set_spotify_connected(&mut self, connected: bool) {
        self.search.spotify_connected = connected;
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
        SERVICES
            .iter()
            .find_map(|&service| self.search.share(service).found.artwork(id))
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
            Err(ServiceError::Unexpected | ServiceError::NoClientId | ServiceError::Unsaved) => {
                SearchStatus::Unexpected
            }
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
        };
        Some(self.next_search_view())
    }

    /// The type chip.
    pub fn search_kind(&self) -> SearchKind {
        self.search.kind
    }

    /// The query a chip change shows.
    pub fn submitted_query(&self) -> String {
        self.search.query.clone()
    }

    /// Switches the source chip. `cached` is what the caches hold for `query`;
    /// nothing is ever sent.
    pub fn set_search_filter(
        &mut self,
        filter: SourceFilter,
        query: &str,
        mut cached: Cached,
    ) -> SearchView {
        let search = &mut self.search;
        search.filter = filter;
        // Another search may have been submitted since the caches were read.
        let current = query == search.query;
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
                .map(TopView::from),
            tracks: in_turns(
                shares
                    .map(|share| share.into_iter().flat_map(Share::rows))
                    .into(),
            ),
            albums: hits(|found| &found.albums),
            artists: hits(|found| &found.artists),
            playlists: hits(|found| &found.playlists),
        }
    }

    fn next_search_view(&mut self) -> SearchView {
        self.search.revision += 1;
        self.search_view()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::catalog::{LONG_PLAYLIST_ID, SourceKind, SourceRef};

    fn playlist_route(id: &str) -> Route {
        Route::Playlist { id: id.to_owned() }
    }

    #[test]
    fn starts_on_home_at_revision_zero() {
        let navigation = AppState::default().snapshot().navigation;

        assert_eq!(navigation.route, Route::Home);
        assert_eq!(navigation.revision, 0);
    }

    #[test]
    fn route_defaults_to_home_without_list_flag() {
        assert_eq!(Route::from_args(std::iter::empty::<&str>()), Route::Home);
        assert_eq!(Route::from_args(["lumen.exe"]), Route::Home);
        assert_eq!(Route::from_args(["lumen.exe", "--listing"]), Route::Home);
    }

    #[test]
    fn list_flag_selects_the_long_playlist_route() {
        let expected = playlist_route(LONG_PLAYLIST_ID);
        assert_eq!(Route::from_args(["--list"]), expected);
        assert_eq!(Route::from_args(["lumen.exe", "--list"]), expected);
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
                revision: 1
            })
        );
        assert_eq!(
            second,
            Some(NavigationState {
                route: Route::Library,
                queue_open: false,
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
    fn starts_with_a_blank_search_of_every_source() {
        let view = AppState::default().search_view();

        assert_eq!(view.query, "");
        assert_eq!(view.filter, SourceFilter::All);
        assert_eq!(view.status, SearchStatus::Idle);
        assert!(view.tracks.is_empty());
    }

    #[test]
    fn remembers_the_last_search() {
        let mut state = AppState::default();

        let submitted = state.submit_search("night", SourceFilter::SoundCloud);

        assert_eq!(Some(state.search_view()), submitted.view);
        assert_eq!(state.search_view().query, "night");
    }

    #[test]
    fn searching_does_not_navigate() {
        let mut state = AppState::default();

        state.submit_search("night", SourceFilter::All);

        assert_eq!(state.snapshot().navigation.revision, 0);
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
    fn a_track_outside_the_search_is_rejected() {
        let mut state = AppState::default();
        state.submit_search("night", SourceFilter::All);
        let id = Uuid::from_u128(999_999);

        assert_eq!(state.search_pick(id), Err(StateError::NotInSearch { id }));
    }

    fn song_from(kind: SourceKind, n: u128, title: &str) -> Track {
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

    fn song(title: &str) -> Track {
        song_from(SourceKind::YouTube, 7, title)
    }

    fn cloud(n: u128, title: &str) -> Track {
        song_from(SourceKind::SoundCloud, n, title)
    }

    fn songs(title: &str) -> Result<Parsed, ServiceError> {
        Ok(Parsed::Found(Box::new(Results::of_songs(vec![song(
            title,
        )]))))
    }

    /// SoundCloud songs with the ids 100, 101 and so on.
    fn clouds(titles: &[&str]) -> Result<Parsed, ServiceError> {
        let songs = (100..).zip(titles).map(|(n, title)| cloud(n, title));
        Ok(Parsed::Found(Box::new(Results::of_songs(songs.collect()))))
    }

    fn nothing_cached() -> Cached {
        cached_youtube(Ok(None))
    }

    fn cached_youtube(youtube: Result<Option<Parsed>, ServiceError>) -> Cached {
        Cached {
            youtube,
            soundcloud: Ok(None),
            spotify: Ok(None),
        }
    }

    /// A song only Spotify knows, with the id `n`.
    fn spotify_song(n: u128, title: &str) -> Track {
        Track {
            sources: vec![SourceRef {
                kind: SourceKind::Spotify,
                id: format!("{n:022}"),
            }],
            ..cloud(n, title)
        }
    }

    /// Spotify songs with the ids 200, 201 and so on.
    fn spots(titles: &[&str]) -> Result<Parsed, ServiceError> {
        let songs = (200..).zip(titles).map(|(n, title)| spotify_song(n, title));
        Ok(Parsed::Found(Box::new(Results::of_songs(songs.collect()))))
    }

    /// A state whose playback account is connected.
    fn with_spotify() -> AppState {
        let mut state = AppState::default();
        state.set_spotify_connected(true);
        state
    }

    #[test]
    fn a_connected_spotify_is_asked_under_all_songs_and_its_own_chip() {
        use Service::{SoundCloud, Spotify, YouTube};

        for (filter, asked) in [
            (SourceFilter::All, vec![YouTube, SoundCloud, Spotify]),
            (SourceFilter::YouTube, vec![YouTube]),
            (SourceFilter::SoundCloud, vec![SoundCloud]),
            (SourceFilter::Spotify, vec![Spotify]),
        ] {
            let tickets = with_spotify().submit_search("paper", filter).tickets;

            let services: Vec<Service> = tickets.iter().map(|t| t.service).collect();
            assert_eq!(services, asked, "{filter:?}");
        }
        for (kind, asked) in [
            (SearchKind::Songs, true),
            (SearchKind::Albums, false),
            (SearchKind::Artists, false),
            (SearchKind::Playlists, false),
        ] {
            let mut state = with_spotify();
            state.set_search_kind(kind, "", nothing_cached());

            let tickets = state.submit_search("paper", SourceFilter::All).tickets;

            let spotify = tickets.iter().any(|t| t.service == Spotify);
            assert_eq!(spotify, asked, "{kind:?}");
            // Its own chip hides the type chips, so songs it is.
            let own = state.submit_search("other", SourceFilter::Spotify);
            assert_eq!(only(own.tickets).kind, SearchKind::Songs);
        }
    }

    #[test]
    fn a_paused_spotify_search_says_so_when_asked_and_from_its_cache() {
        let mut state = with_spotify();
        let ticket = only(state.submit_search("paper", SourceFilter::Spotify).tickets);

        let view = state
            .finish_search(&ticket, Err(ServiceError::SearchPaused))
            .unwrap();

        assert_eq!(view.spotify, SearchStatus::Paused);
        assert_eq!(view.status, SearchStatus::Paused);

        let cached = Cached {
            spotify: Err(ServiceError::SearchPaused),
            ..nothing_cached()
        };
        let view = state.set_search_filter(SourceFilter::Spotify, "paper", cached);

        assert_eq!(view.spotify, SearchStatus::Paused);
    }

    #[test]
    fn an_unconnected_spotify_is_never_asked_and_shows_nothing() {
        let mut state = AppState::default();

        let all = state.submit_search("paper", SourceFilter::All);
        assert_eq!(all.tickets.len(), 2);
        let own = state.submit_search("paper", SourceFilter::Spotify);

        assert_eq!(own.tickets, []);
        let view = own.view.unwrap();
        assert_eq!(shown(&view), (SearchStatus::Idle, vec![]));
        assert_eq!(view.spotify, SearchStatus::Idle);
    }

    #[test]
    fn a_type_chip_asks_nothing_under_the_spotify_chip() {
        let mut state = with_spotify();
        let ticket = only(state.submit_search("paper", SourceFilter::Spotify).tickets);
        state.finish_search(&ticket, spots(&["Tide"])).unwrap();

        let chosen = state.set_search_kind(SearchKind::Albums, "paper", nothing_cached());

        assert_eq!(chosen.tickets, []);
        let view = chosen.view.unwrap();
        assert_eq!(shown(&view), (SearchStatus::Results, vec!["Tide"]));
    }

    #[test]
    fn songs_of_all_three_services_take_turns() {
        let mut state = with_spotify();
        let tickets = state.submit_search("paper", SourceFilter::All).tickets;
        let answers = [
            songs("Tube"),
            clouds(&["Rain", "Snow"]),
            spots(&["Tide", "Reef"]),
        ];

        let mut view = None;
        for (ticket, answer) in tickets.iter().zip(answers) {
            view = state.finish_search(ticket, answer);
        }

        let view = view.unwrap();
        assert_eq!(shown(&view).1, ["Tube", "Rain", "Tide", "Snow", "Reef"]);
        assert_eq!(view.spotify, SearchStatus::Results);
    }

    #[test]
    fn a_spotify_hit_is_known_pictured_and_picked_for_the_web_player() {
        let mut state = with_spotify();
        let tickets = state.submit_search("paper", SourceFilter::All).tickets;
        state.finish_search(&tickets[0], songs("Live")).unwrap();
        state.finish_search(&tickets[2], spots(&["Tide"])).unwrap();
        let hit = spotify_song(200, "Tide");

        assert_eq!(state.known_track(hit.id), Some(hit.clone()));
        assert_eq!(state.result_artwork(hit.id), hit.artwork_url);
        assert_eq!(state.web_pick(hit.id), Some(hit));
        // A song with a stream of its own is not the web player's.
        assert_eq!(state.web_pick(song("Live").id), None);
        assert_eq!(state.web_pick(Uuid::from_u128(999)), None);
    }

    #[test]
    fn a_cached_spotify_answer_shows_under_its_chip_and_a_lost_account_drops_it() {
        let mut state = with_spotify();
        let cached = Cached {
            spotify: spots(&["Tide"]).map(Some),
            ..nothing_cached()
        };
        state.submit_search("", SourceFilter::All);

        let view = state.set_search_filter(SourceFilter::Spotify, "", cached);
        assert_eq!(shown(&view), (SearchStatus::Results, vec!["Tide"]));

        state.set_spotify_connected(false);
        let gone = state.forget_live_search(Service::Spotify);
        assert_eq!(shown(&gone), (SearchStatus::Idle, vec![]));
        assert_eq!(state.web_pick(Uuid::from_u128(200)), None);
    }

    fn only(mut tickets: Vec<Ticket>) -> Ticket {
        assert_eq!(tickets.len(), 1, "{tickets:?}");
        tickets.remove(0)
    }

    /// The ticket of a search that only YouTube Music is asked.
    fn submit(state: &mut AppState, query: &str) -> Ticket {
        only(state.submit_search(query, SourceFilter::YouTube).tickets)
    }

    /// The two tickets of a search of both services.
    fn submit_both(state: &mut AppState, query: &str) -> (Ticket, Ticket) {
        let tickets = state.submit_search(query, SourceFilter::All).tickets;
        match <[Ticket; 2]>::try_from(tickets) {
            Ok([youtube, soundcloud]) => (youtube, soundcloud),
            Err(tickets) => panic!("expected two tickets, got {tickets:?}"),
        }
    }

    fn shown(view: &SearchView) -> (SearchStatus, Vec<&str>) {
        let titles = view.tracks.iter().map(|t| t.title.as_str()).collect();
        (view.status, titles)
    }

    #[test]
    fn a_live_result_or_a_catalog_track_is_known_by_its_id() {
        let mut state = AppState::default();
        let (youtube, soundcloud) = submit_both(&mut state, "paper");
        state.finish_search(&youtube, songs("Live")).unwrap();
        state.finish_search(&soundcloud, clouds(&["Rain"])).unwrap();
        let sample = state.catalog().recommendable()[0].clone();

        assert_eq!(state.known_track(song("Live").id), Some(song("Live")));
        assert_eq!(
            state.known_track(cloud(100, "Rain").id),
            Some(cloud(100, "Rain"))
        );
        assert_eq!(state.known_track(sample.id), Some(sample));
        assert_eq!(state.known_track(Uuid::from_u128(999_999)), None);
    }

    #[test]
    fn the_all_chip_asks_both_services_and_each_chip_its_own() {
        use Service::{SoundCloud, YouTube};

        for (filter, asked) in [
            (SourceFilter::All, vec![YouTube, SoundCloud]),
            (SourceFilter::YouTube, vec![YouTube]),
            (SourceFilter::SoundCloud, vec![SoundCloud]),
        ] {
            let mut state = AppState::default();

            let tickets = state.submit_search("paper", filter).tickets;

            let services: Vec<Service> = tickets.iter().map(|t| t.service).collect();
            assert_eq!(services, asked, "{filter:?}");
        }
    }

    #[test]
    fn soundcloud_is_asked_for_songs_only() {
        let mut state = AppState::default();
        state.set_search_kind(SearchKind::Albums, "", nothing_cached());

        let all = state.submit_search("paper", SourceFilter::All).tickets;
        assert_eq!(only(all).service, Service::YouTube);

        // Its own chip hides the type chips, so songs it is.
        let own = state.submit_search("other", SourceFilter::SoundCloud);
        let own = only(own.tickets);
        assert_eq!(
            (own.service, own.kind),
            (Service::SoundCloud, SearchKind::Songs)
        );
    }

    #[test]
    fn songs_of_both_services_take_turns_in_either_order_of_arrival() {
        for youtube_first in [true, false] {
            let mut state = AppState::default();
            let (youtube, soundcloud) = submit_both(&mut state, "paper");
            let mut answers = [
                (youtube, songs("Tube")),
                (soundcloud, clouds(&["Rain", "Snow"])),
            ];
            if !youtube_first {
                answers.reverse();
            }

            let [first, second] = answers;
            let half = state.finish_search(&first.0, first.1).unwrap();
            let done = state.finish_search(&second.0, second.1).unwrap();

            // What has arrived shows at once.
            assert_eq!(half.status, SearchStatus::Results);
            assert_eq!(
                shown(&done),
                (SearchStatus::Results, vec!["Tube", "Rain", "Snow"])
            );
        }
    }

    #[test]
    fn one_service_failing_still_shows_the_others_results() {
        let mut state = AppState::default();
        let (youtube, soundcloud) = submit_both(&mut state, "paper");
        state.finish_search(&youtube, songs("Tube")).unwrap();

        let view = state
            .finish_search(&soundcloud, Err(ServiceError::Offline))
            .unwrap();

        assert_eq!(shown(&view), (SearchStatus::Results, vec!["Tube"]));
        assert_eq!(view.youtube, SearchStatus::Results);
        assert_eq!(view.soundcloud, SearchStatus::Offline);

        let (youtube, soundcloud) = submit_both(&mut state, "rain");
        state.finish_search(&soundcloud, clouds(&["Rain"])).unwrap();
        let view = state
            .finish_search(&youtube, Err(ServiceError::Disconnected))
            .unwrap();
        assert_eq!(shown(&view), (SearchStatus::Results, vec!["Rain"]));
        assert_eq!(view.youtube, SearchStatus::Blocked);
    }

    #[test]
    fn two_shares_make_one_status() {
        use SearchStatus::{Blocked, Loading, NoResults, Offline, Unexpected};
        use ServiceError as E;
        let none = || Ok(Parsed::NoResults);
        let superseded = || Err(E::Gate(GateError::Superseded));

        for (youtube, soundcloud, status) in [
            (Some(none()), None, Loading),
            (Some(Err(E::Offline)), None, Loading),
            (Some(none()), Some(Err(E::Offline)), NoResults),
            (Some(Err(E::Disconnected)), Some(none()), NoResults),
            (Some(Err(E::Offline)), Some(Err(E::Unexpected)), Offline),
            (Some(Err(E::Disconnected)), Some(Err(E::Offline)), Blocked),
            (Some(superseded()), Some(Err(E::Unexpected)), Unexpected),
        ] {
            let mut state = AppState::default();
            let (first, second) = submit_both(&mut state, "paper");
            if let Some(outcome) = youtube {
                state.finish_search(&first, outcome).unwrap();
            }
            if let Some(outcome) = soundcloud {
                state.finish_search(&second, outcome).unwrap();
            }

            assert_eq!(state.search_view().status, status);
        }
    }

    #[test]
    fn songs_that_cannot_be_played_are_marked() {
        let mut state = AppState::default();
        let submitted = state.submit_search("rain", SourceFilter::SoundCloud);
        let ticket = only(submitted.tickets);
        let found = Results {
            songs: vec![cloud(100, "Rain"), cloud(101, "Preview")],
            unplayable: vec![cloud(101, "Preview").id],
            ..Results::default()
        };

        let view = state
            .finish_search(&ticket, Ok(Parsed::Found(Box::new(found))))
            .unwrap();

        let marks: Vec<_> = view.tracks.iter().map(|t| t.unplayable).collect();
        assert_eq!(marks, [None, Some(Unplayable::Refused)]);
        let wire = serde_json::to_value(&view.tracks).unwrap();
        assert_eq!(wire[0].get("unplayable"), None);
        assert_eq!(wire[1]["unplayable"], json!("refused"));
    }

    #[test]
    fn a_live_search_loads_and_then_shows_its_songs_with_a_rising_revision() {
        let mut state = AppState::default();
        assert_eq!(shown(&state.search_view()), (SearchStatus::Idle, vec![]));

        let submitted = state.submit_search(" Paper ", SourceFilter::YouTube);

        let loading = submitted.view.expect("a view");
        assert_eq!(shown(&loading), (SearchStatus::Loading, vec![]));
        assert_eq!(loading.query, " Paper ");
        let ticket = only(submitted.tickets);
        assert_eq!(ticket.query, " Paper ");
        assert!(state.is_newest_search(&ticket));

        let done = state.finish_search(&ticket, songs("Lanterns")).unwrap();

        assert_eq!(shown(&done), (SearchStatus::Results, vec!["Lanterns"]));
        assert!(done.revision > loading.revision);
        assert_eq!(state.search_view(), done);
    }

    #[test]
    fn a_blank_submit_is_idle_asks_nothing_and_supersedes() {
        let mut state = AppState::default();
        let (youtube, soundcloud) = submit_both(&mut state, "paper");

        let blank = state.submit_search("  ", SourceFilter::All);

        assert_eq!(blank.tickets, []);
        assert_eq!(blank.view.unwrap().status, SearchStatus::Idle);
        for ticket in [youtube, soundcloud] {
            assert!(!state.is_newest_search(&ticket));
            assert_eq!(state.finish_search(&ticket, songs("Late")), None);
        }
        assert_eq!(shown(&state.search_view()), (SearchStatus::Idle, vec![]));
    }

    #[test]
    fn the_query_already_pending_is_not_asked_again() {
        let mut state = AppState::default();
        let (youtube, soundcloud) = submit_both(&mut state, "paper");
        state.finish_search(&youtube, songs("Live")).unwrap();

        // One answer is still on its way.
        let again = state.submit_search(" PAPER ", SourceFilter::All);

        assert_eq!(again, Submitted::default());
        assert!(state.is_newest_search(&soundcloud));
        // Once both are answered, Enter asks again.
        state.finish_search(&soundcloud, Err(ServiceError::Offline));
        submit_both(&mut state, "paper");
    }

    #[test]
    fn another_source_chip_with_the_same_query_keeps_what_is_on_its_way() {
        let mut state = AppState::default();
        let youtube = submit(&mut state, "paper");

        let all = state.submit_search("paper", SourceFilter::All);

        assert_eq!(only(all.tickets).service, Service::SoundCloud);
        assert!(state.is_newest_search(&youtube));
    }

    #[test]
    fn a_late_answer_or_error_does_not_replace_a_newer_one() {
        for late in [songs("Old"), Err(ServiceError::Offline)] {
            let mut state = AppState::default();
            let old = submit(&mut state, "old");
            let new = submit(&mut state, "new");
            state.finish_search(&new, songs("New")).unwrap();

            assert_eq!(state.finish_search(&old, late), None);

            assert_eq!(
                shown(&state.search_view()),
                (SearchStatus::Results, vec!["New"])
            );
        }
    }

    #[test]
    fn each_outcome_has_its_status() {
        use SearchStatus::{Blocked, Idle, NoResults, Offline, Unexpected};
        use ServiceError as E;

        for (outcome, status) in [
            (Ok(Parsed::NoResults), NoResults),
            (Err(E::Offline), Offline),
            (Err(E::Unexpected), Unexpected),
            (Err(E::Disconnected), Blocked),
            (Err(E::Expired), Blocked),
            (Err(E::Rejected), Blocked),
            (Err(E::RateLimited), Blocked),
            (Err(E::Blocked), Blocked),
            (Err(E::Gate(GateError::Paused)), Blocked),
            (Err(E::Gate(GateError::CoolingDown)), Blocked),
            (Err(E::Gate(GateError::Superseded)), Idle),
        ] {
            let mut state = AppState::default();
            let ticket = submit(&mut state, "paper");

            let view = state.finish_search(&ticket, outcome).unwrap();

            assert_eq!((view.status, view.youtube), (status, status));
            assert_eq!(view.soundcloud, Idle);
        }
    }

    #[test]
    fn a_source_chip_change_shows_only_what_is_cached() {
        let mut state = AppState::default();
        let ticket = submit(&mut state, "night");
        state.finish_search(&ticket, songs("Live")).unwrap();

        let cached = Cached {
            youtube: songs("Kept").map(Some),
            soundcloud: clouds(&["Rain"]).map(Some),
            spotify: Ok(None),
        };
        let sound = state.set_search_filter(SourceFilter::SoundCloud, "night", cached);
        assert_eq!(shown(&sound), (SearchStatus::Results, vec!["Rain"]));

        let kept = cached_youtube(songs("Kept").map(Some));
        let tube = state.set_search_filter(SourceFilter::YouTube, "night", kept);
        assert_eq!(shown(&tube), (SearchStatus::Results, vec!["Kept"]));
        assert!(tube.revision > sound.revision);

        for (found, status) in [
            (Ok(None), SearchStatus::Idle),
            (Err(ServiceError::Expired), SearchStatus::Blocked),
        ] {
            let found = cached_youtube(found);
            let view = state.set_search_filter(SourceFilter::YouTube, "night", found);
            assert_eq!(shown(&view), (status, vec![]));
        }
        // An answer for a query that is no longer the submitted one is ignored.
        let old = cached_youtube(songs("Old").map(Some));
        let stale = state.set_search_filter(SourceFilter::YouTube, "old", old);
        assert_eq!(shown(&stale), (SearchStatus::Idle, vec![]));
    }

    fn found_hits() -> Parsed {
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

    #[test]
    fn a_type_chip_asks_for_its_own_search_once() {
        let mut state = AppState::default();
        let (all, soundcloud) = submit_both(&mut state, "ada");
        state.finish_search(&all, songs("Live")).unwrap();

        let submitted = state.set_search_kind(SearchKind::Albums, "ada", nothing_cached());

        let ticket = only(submitted.tickets);
        assert_eq!(ticket.kind, SearchKind::Albums);
        assert_eq!(ticket.query, "ada");
        let loading = submitted.view.unwrap();
        assert_eq!(shown(&loading), (SearchStatus::Loading, vec![]));
        assert_eq!(loading.kind, SearchKind::Albums);
        // The earlier searches are no longer wanted.
        assert!(!state.is_newest_search(&all));
        assert!(!state.is_newest_search(&soundcloud));

        let done = state.finish_search(&ticket, Ok(found_hits())).unwrap();

        assert_eq!(done.status, SearchStatus::Results);
        assert_eq!(done.albums.len(), 1);
        assert!(done.albums[0].has_art);
        assert!(done.tracks.is_empty());
        let wire = serde_json::to_string(&done).unwrap();
        assert!(!wire.contains("http"), "{wire}");
        assert!(wire.contains(r#""kind":"albums""#), "{wire}");
        // Enter on the same query asks for the chip that is chosen.
        let again = state.submit_search("ada", SourceFilter::All);
        assert_eq!(only(again.tickets).kind, SearchKind::Albums);
    }

    #[test]
    fn the_songs_chip_keeps_soundclouds_search_on_its_way() {
        let mut state = AppState::default();
        let (_, soundcloud) = submit_both(&mut state, "ada");

        let submitted = state.set_search_kind(SearchKind::Songs, "ada", nothing_cached());

        assert_eq!(only(submitted.tickets).service, Service::YouTube);
        assert!(state.is_newest_search(&soundcloud));
        assert_eq!(submitted.view.unwrap().soundcloud, SearchStatus::Loading);
    }

    #[test]
    fn a_type_chip_that_was_answered_shows_it_and_asks_nothing() {
        let mut state = AppState::default();
        submit(&mut state, "ada");

        let found = cached_youtube(Ok(Some(found_hits())));
        let submitted = state.set_search_kind(SearchKind::Albums, "ada", found);

        assert_eq!(submitted.tickets, []);
        assert_eq!(submitted.view.unwrap().albums.len(), 1);
    }

    #[test]
    fn a_type_chip_without_a_query_or_a_way_to_ask_asks_nothing() {
        let mut state = AppState::default();
        state.submit_search("", SourceFilter::YouTube);
        let blank = state.set_search_kind(SearchKind::Artists, "", nothing_cached());
        assert_eq!(blank.tickets, []);
        assert_eq!(blank.view.unwrap().status, SearchStatus::Idle);

        submit(&mut state, "ada");
        let expired = cached_youtube(Err(ServiceError::Expired));
        let blocked = state.set_search_kind(SearchKind::Songs, "ada", expired);
        assert_eq!(blocked.tickets, []);
        assert_eq!(blocked.view.unwrap().status, SearchStatus::Blocked);

        state.submit_search("ada", SourceFilter::SoundCloud);
        let own = state.set_search_kind(SearchKind::Albums, "ada", nothing_cached());
        assert_eq!(own.tickets, []);
    }

    /// A state whose last search found one YouTube Music album, id 42, with a page.
    fn state_with_album() -> AppState {
        let mut state = AppState::default();
        let ticket = submit(&mut state, "ada");
        state.finish_search(&ticket, Ok(found_hits())).unwrap();
        state
    }

    fn album_route() -> Route {
        Route::Hit {
            id: Uuid::from_u128(42),
        }
    }

    fn album_songs() -> Vec<Track> {
        vec![
            song_from(SourceKind::YouTube, 61, "First"),
            song_from(SourceKind::YouTube, 62, "Second"),
        ]
    }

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

        let PageAsk::Ask(hit) = state.page_for(id, false).unwrap() else {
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
                matches!(state.page_for(id, false), Ok(PageAsk::Ask(_))),
                !held,
                "{error:?}"
            );
            assert!(
                matches!(state.page_for(id, true), Ok(PageAsk::Ask(_))),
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
        assert!(matches!(state.page_for(first, true), Ok(PageAsk::Ask(_))));
    }

    #[test]
    fn the_songs_of_a_page_are_picked_queued_and_pictured_like_search_results() {
        let mut state = state_with_album();
        state.navigate(album_route()).unwrap();
        let id = Uuid::from_u128(42);
        state.page_for(id, false).unwrap();
        state.finish_page(id, Ok(album_songs())).unwrap();

        let (source, row) = state.search_pick(Uuid::from_u128(62)).unwrap();
        assert_eq!(source.kind, SourceKind::YouTube);
        assert_eq!(row.title, "Second");
        assert_eq!(
            state.known_track(Uuid::from_u128(61)).unwrap().title,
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
        assert!(state.search_pick(Uuid::from_u128(61)).is_ok());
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
        assert!(state.search_pick(Uuid::from_u128(61)).is_err());
        assert!(state.is_page_wanted(other));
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

    #[test]
    fn a_search_keeps_loading_across_chip_changes() {
        let mut state = AppState::default();
        let ticket = submit(&mut state, "night");

        let away = state.set_search_filter(SourceFilter::SoundCloud, "night", nothing_cached());
        assert_eq!(away.status, SearchStatus::Idle);
        let back = state.set_search_filter(SourceFilter::YouTube, "night", nothing_cached());

        assert_eq!(back.status, SearchStatus::Loading);
        assert!(state.is_newest_search(&ticket));
    }

    #[test]
    fn a_live_result_is_picked_with_its_video() {
        for filter in [SourceFilter::All, SourceFilter::YouTube] {
            let mut state = AppState::default();
            let tickets = state.submit_search("paper", filter).tickets;
            state.finish_search(&tickets[0], songs("Live")).unwrap();

            assert_eq!(
                state.search_pick(song("Live").id),
                Ok((
                    SourceRef::youtube("fakeVideo01"),
                    TrackRow::from(&song("Live"))
                ))
            );
            let id = Uuid::from_u128(999);
            assert_eq!(state.search_pick(id), Err(StateError::NotInSearch { id }));
        }
    }

    #[test]
    fn a_soundcloud_result_is_picked_with_its_track() {
        let mut state = AppState::default();
        let submitted = state.submit_search("rain", SourceFilter::SoundCloud);
        let ticket = only(submitted.tickets);
        state.finish_search(&ticket, clouds(&["Rain"])).unwrap();

        let (source, _) = state.search_pick(Uuid::from_u128(100)).unwrap();
        assert_eq!(source.kind, SourceKind::SoundCloud);
    }

    #[test]
    fn an_account_change_clears_that_services_results_and_supersedes() {
        let mut state = AppState::default();
        let (youtube, soundcloud) = submit_both(&mut state, "paper");
        state.finish_search(&youtube, songs("Live")).unwrap();
        state.finish_search(&soundcloud, clouds(&["Rain"])).unwrap();

        let cleared = state.forget_live_search(Service::YouTube);

        assert_eq!(shown(&cleared), (SearchStatus::Results, vec!["Rain"]));
        assert_eq!(cleared.query, "paper");
        let cleared = state.forget_live_search(Service::SoundCloud);
        assert_eq!(shown(&cleared), (SearchStatus::Idle, vec![]));

        let (youtube, soundcloud) = submit_both(&mut state, "paper");
        state.forget_live_search(Service::YouTube);
        assert_eq!(state.finish_search(&youtube, songs("Late")), None);
        assert!(state.is_newest_search(&soundcloud));
        // The same query may be asked of the new account.
        state.finish_search(&soundcloud, Ok(Parsed::NoResults));
        submit_both(&mut state, "paper");
    }

    #[test]
    fn live_songs_reach_the_ui_without_an_address() {
        let mut state = AppState::default();
        let ticket = submit(&mut state, "paper");
        let view = state.finish_search(&ticket, songs("Live")).unwrap();

        let wire = serde_json::to_string(&view).unwrap();

        assert!(wire.contains(r#""status":"results""#), "{wire}");
        assert!(!wire.contains("http"), "{wire}");
        assert!(!wire.contains("fakeVideo01"), "{wire}");
    }

    #[test]
    fn shares_one_catalog_with_the_player() {
        let state = AppState::default();

        assert!(Arc::ptr_eq(&state.catalog(), &state.catalog()));
    }

    #[test]
    fn routes_serialize_with_a_view_tag() {
        let cases = [
            (Route::Home, json!({ "view": "home" })),
            (Route::Search, json!({ "view": "search" })),
            (Route::Library, json!({ "view": "library" })),
            (
                playlist_route("abc"),
                json!({ "view": "playlist", "id": "abc" }),
            ),
        ];

        for (route, wire) in cases {
            assert_eq!(serde_json::to_value(&route).unwrap(), wire);
            assert_eq!(serde_json::from_value::<Route>(wire).unwrap(), route);
        }
    }

    #[test]
    fn routes_reject_unknown_views_and_missing_ids() {
        for wire in [
            json!({ "view": "settings" }),
            json!({ "view": "playlist" }),
            json!("home"),
        ] {
            assert!(
                serde_json::from_value::<Route>(wire.clone()).is_err(),
                "accepted {wire}"
            );
        }
    }

    #[test]
    fn snapshot_serializes_navigation() {
        let wire = serde_json::to_value(AppState::default().snapshot()).unwrap();

        assert_eq!(
            wire,
            json!({ "navigation": { "route": { "view": "home" }, "queueOpen": false, "revision": 0 } })
        );
    }
}
