use std::collections::HashMap;

use uuid::Uuid;

use crate::catalog::{
    Hit, HitKind, HitRow, Results, SearchKind, SearchStatus, SearchView, SourceFilter, SourceKind,
    SourceRef, Top, TopView, Track, TrackRow,
};
use crate::library::{Match, Owner};
use crate::sources::youtube::{GateError, Parsed, ServiceError, search_key};

use super::merge::{self, Owners, Row, Rows};
use super::{AppState, Route, StateError};

/// A service the live search asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    YouTube,
    SoundCloud,
    /// Asked on the playback account, so only while one is connected.
    Spotify,
}

pub(super) const SERVICES: [Service; 3] = [Service::YouTube, Service::SoundCloud, Service::Spotify];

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
    pub(super) fn kind(self, chosen: SearchKind) -> SearchKind {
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
    pub(super) fn take(&mut self, service: Service) -> Result<Option<Parsed>, ServiceError> {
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
pub(super) struct Share {
    /// The number of the newest search of this service.
    pub(super) number: u64,
    /// The query in flight, as the cache keys it.
    pub(super) pending: Option<String>,
    pub(super) status: SearchStatus,
    /// What was found, kept whole: the services' own ids stay here.
    pub(super) found: Results,
}

impl Share {
    /// Takes up what the cache says about the query keyed `key`.
    pub(super) fn show(&mut self, cached: Result<Option<Parsed>, ServiceError>, key: &str) {
        self.found = Results::default();
        self.status = match cached {
            Ok(Some(found)) => self.keep(found),
            Ok(None) if self.pending.as_deref() == Some(key) => SearchStatus::Loading,
            Ok(None) => SearchStatus::Idle,
            Err(ServiceError::SearchPaused) => SearchStatus::Paused,
            Err(ServiceError::Changed) => SearchStatus::Changed,
            Err(_) => SearchStatus::Blocked,
        };
    }

    pub(super) fn keep(&mut self, found: Parsed) -> SearchStatus {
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
}

/// What was last submitted and chosen on the Search view, and what the live
/// search found.
#[derive(Debug, Default)]
pub(super) struct SearchState {
    pub(super) query: String,
    pub(super) filter: SourceFilter,
    /// The type chip.
    pub(super) kind: SearchKind,
    pub(super) revision: u64,
    /// The number of the newest live search of any service.
    pub(super) newest: u64,
    pub(super) youtube: Share,
    pub(super) soundcloud: Share,
    pub(super) spotify: Share,
    /// Whether the playback account is connected.
    pub(super) spotify_connected: bool,
    /// Which Tracks of the library hold the refs found.
    pub(super) owners: Owners,
    /// The songs of the shares the chips show, as [`Self::arrange`] left them.
    pub(super) rows: Rows,
    /// Ids rows went by before, each with a hit of the row that had it.
    pub(super) former: HashMap<Uuid, Uuid>,
}

impl SearchState {
    pub(super) fn share(&self, service: Service) -> &Share {
        match service {
            Service::YouTube => &self.youtube,
            Service::SoundCloud => &self.soundcloud,
            Service::Spotify => &self.spotify,
        }
    }

    pub(super) fn share_mut(&mut self, service: Service) -> &mut Share {
        match service {
            Service::YouTube => &mut self.youtube,
            Service::SoundCloud => &mut self.soundcloud,
            Service::Spotify => &mut self.spotify,
        }
    }

    /// Whether the search as the chips stand has a share from this service.
    pub(super) fn includes(&self, service: Service) -> bool {
        let usable = service != Service::Spotify || self.spotify_connected;
        usable && service.is_part_of(self.filter, self.kind)
    }

    /// The share the chips show, if the service is part of them.
    pub(super) fn shown(&self, service: Service) -> Option<&Share> {
        self.includes(service).then(|| self.share(service))
    }

    /// Makes the rows of what the chips show. Says whether any row changed.
    pub(super) fn arrange(&mut self) -> bool {
        let answers: Vec<&Results> = SERVICES
            .iter()
            .filter_map(|&service| self.shown(service))
            .map(|share| &share.found)
            .collect();
        let rows = merge::rows(&answers, self.filter == SourceFilter::All, &self.owners);
        let changed = rows != self.rows;
        // A row that goes by another id now is still found by the one it had.
        let gone = self
            .rows
            .named()
            .filter(|(id, _)| rows.shown(*id).is_none());
        self.former.extend(gone);
        self.rows = rows;
        changed
    }

    /// The Top Result card, with the songs on it as their rows have them.
    pub(super) fn top_view(&self, top: &Top) -> TopView {
        let mut best = HitRow::from(&top.best);
        let song = (top.best.kind == HitKind::Song).then(|| self.rows.of_hit(best.id));
        if let Some(row) = song.flatten() {
            best.id = row.track.id;
            best.has_art = row.track.artwork_url.is_some();
        }
        let mut songs: Vec<TrackRow> = Vec::new();
        for track in &top.songs {
            let row = self.rows.of_hit(track.id);
            let row = row.map_or_else(|| TrackRow::from(track), Row::table_row);
            if !songs.iter().any(|song| song.id == row.id) {
                songs.push(row);
            }
        }
        TopView { best, songs }
    }

    /// The submitted query as this service's cache keys it.
    pub(super) fn key(&self, service: Service) -> String {
        search_key(&self.query, service.kind(self.kind))
    }

    /// Drops what the service found or is being asked: its tickets count no
    /// more.
    pub(super) fn reset(&mut self, service: Service) {
        self.newest += 1;
        let number = self.newest;
        *self.share_mut(service) = Share {
            number,
            ..Share::default()
        };
    }

    /// Marks the service's share as in flight and gives the ticket for it.
    pub(super) fn ask(&mut self, service: Service) -> Ticket {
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
pub(super) fn combined(shares: [Option<SearchStatus>; 3]) -> SearchStatus {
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

impl AppState {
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
    pub(super) fn found_row(&self, id: Uuid) -> Option<&Row> {
        let rows = &self.search.rows;
        rows.shown(id)
            .or_else(|| rows.of_hit(id))
            .or_else(|| rows.of_hit(*self.search.former.get(&id)?))
    }

    pub(super) fn found_track(&self, id: Uuid) -> Option<&Track> {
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
            Route::Search | Route::Hit { .. } => self.result_track(id),
            _ => None,
        }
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
    #[cfg(any(test, feature = "test-support"))]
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
