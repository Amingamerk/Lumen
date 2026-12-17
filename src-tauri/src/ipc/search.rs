//! The live search commands and their event. The rules live in `state`.

use std::sync::Arc;

use tauri::{AppHandle, Manager, Runtime, State};
use uuid::Uuid;

use super::account::AccountHandle;
use super::soundcloud::SoundCloudHandle;
use super::{EventSink, IpcError, SharedState, lock, spotify_player, spotify_search};
use crate::catalog::{
    HitPageView, Results, SearchKind, SearchView, SourceFilter, SourceKind, SourceRef,
};
use crate::library::Library;
use crate::sources::youtube::{Parsed, ServiceError};
use crate::sources::{Source, SourceError};
use crate::state::{Cached, PageAsk, Service, Ticket};

/// Sent when the search view changes. Mirrored in `src/lib/ipc.ts`.
pub const SEARCH_CHANGED: &str = "search-changed";

/// How many results of each type one search shows.
const SEARCH_LIMIT: usize = 50;

/// Takes up an Enter on the Search view and announces it.
fn begin(
    state: &SharedState,
    sink: &impl EventSink,
    query: &str,
    filter: SourceFilter,
) -> Result<Vec<Ticket>, IpcError> {
    // The lock is released before the event goes out. The revision keeps order.
    let submitted = lock(state).submit_search(query, filter);
    if let Some(view) = submitted.view {
        sink.search_changed(&view)?;
    }
    Ok(submitted.tickets)
}

/// Enter on the Search view: the only thing besides a type chip that sends a
/// search. The answer to the command is the events.
#[tauri::command]
pub async fn submit_search<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, SharedState>,
    account: State<'_, AccountHandle>,
    soundcloud: State<'_, SoundCloudHandle>,
    query: String,
    filter: SourceFilter,
) -> Result<(), IpcError> {
    spotify_player::note_search(&app, &state);
    let tickets = begin(&state, &app, &query, filter)?;
    answer(&app, &state, &account, &soundcloud, &tickets).await
}

/// Asks each ticket's service, all at once, and announces what each found as it
/// arrives.
async fn answer<R: Runtime>(
    app: &AppHandle<R>,
    state: &SharedState,
    account: &AccountHandle,
    soundcloud: &SoundCloudHandle,
    tickets: &[Ticket],
) -> Result<(), IpcError> {
    let ticket_of = |service| tickets.iter().find(|ticket| ticket.service == service);
    let youtube = async {
        let Some(ticket) = ticket_of(Service::YouTube) else {
            return Ok(());
        };
        let source = Arc::clone(account.youtube());
        let library = super::library::open_shared(app);
        announce(app, search_with(&*source, state, ticket, library).await)
    };
    let cloud = async {
        let Some(ticket) = ticket_of(Service::SoundCloud) else {
            return Ok(());
        };
        let source = Arc::clone(soundcloud.service());
        let library = super::library::open_shared(app);
        let view = search_with(&*source, state, ticket, library).await;
        // A cool-down the search ran into ends with an announcement.
        tauri::async_runtime::spawn(async move { source.watch_cooldown().await });
        announce(app, view)
    };
    let spotify = async {
        let Some(ticket) = ticket_of(Service::Spotify) else {
            return Ok(());
        };
        let wanted = || lock(state).is_newest_search(ticket);
        let outcome = spotify_search::search(app, &ticket.query, wanted).await;
        let library = super::library::open_shared(app);
        let mut noted = None;
        if let (Some(library), Ok(Parsed::Found(results))) = (&library, &outcome) {
            noted = note_owners(state, Arc::clone(library), refs_of(results)).await;
        }
        let view = lock(state).finish_search(ticket, outcome).or(noted);
        if let Some(library) = library {
            offer_matches(state, library).await;
        }
        announce(app, view)
    };
    let (youtube, cloud, spotify) = tokio::join!(youtube, cloud, spotify);
    youtube.and(cloud).and(spotify)
}

fn announce(sink: &impl EventSink, view: Option<SearchView>) -> Result<(), IpcError> {
    match view {
        Some(view) => sink.search_changed(&view),
        None => Ok(()),
    }
}

/// Asks `source` for the ticket's query and chip and takes up the answer.
/// Nothing is shown of a search that a newer one has replaced. The songs it
/// calls playable lose the marks `library` holds on them, and those it holds
/// show under the ids it holds them by.
async fn search_with(
    source: &impl Source,
    state: &SharedState,
    ticket: &Ticket,
    library: Option<Arc<Library>>,
) -> Option<SearchView> {
    let wanted = || lock(state).is_newest_search(ticket);
    let outcome = source
        .search(&ticket.query, ticket.kind, SEARCH_LIMIT, wanted)
        .await;
    let mut noted = None;
    if let (Some(library), Ok(results)) = (&library, &outcome) {
        clear_marks(Arc::clone(library), results).await;
        // Before the view is made, so its rows have their ids at once.
        noted = note_owners(state, Arc::clone(library), refs_of(results)).await;
    }
    // Rows that took new ids are announced even if a newer search has
    // replaced this one meanwhile.
    let view = lock(state).finish_search(ticket, found(outcome)).or(noted);
    // Before the view goes out, so no row is kept ahead of its offer.
    if let Some(library) = library {
        offer_matches(state, library).await;
    }
    view
}

/// Tells the library which Matches the rows would make, for when one is kept. A
/// library that fails costs that and nothing else.
async fn offer_matches(state: &SharedState, library: Arc<Library>) {
    // The three answers may get here out of order: the revision settles it.
    let (revision, offers) = lock(state).row_matches();
    let work = move || library.offer_matches(revision, &offers);
    let _ = tauri::async_runtime::spawn_blocking(work).await;
}

/// The refs of every song of a reply.
fn refs_of(results: &Results) -> Vec<SourceRef> {
    let card = results.top.iter().flat_map(|top| &top.songs);
    let songs = results.songs.iter().chain(card);
    songs
        .flat_map(|track| track.sources.iter().cloned())
        .collect()
}

/// Asks the library which Tracks hold the songs found, and the `incoming` ones,
/// and tells the state. The view, if that changed a row. A library that fails
/// costs that and nothing else.
async fn note_owners(
    state: &SharedState,
    library: Arc<Library>,
    incoming: Vec<SourceRef>,
) -> Option<SearchView> {
    let mut asked = lock(state).found_refs();
    asked.extend(incoming);
    if asked.is_empty() {
        return None;
    }
    let refs = asked.clone();
    let work = move || library.owners(&refs);
    let owners = tauri::async_runtime::spawn_blocking(work)
        .await
        .ok()?
        .ok()?;
    lock(state).note_owners(&asked, owners)
}

/// [`note_owners`] after a chip change, which may show songs that were kept
/// since the library was last asked about them.
async fn renote_owners<R: Runtime>(
    app: &AppHandle<R>,
    state: &SharedState,
) -> Result<(), IpcError> {
    let Some(library) = super::library::open_shared(app) else {
        return Ok(());
    };
    let view = note_owners(state, Arc::clone(&library), Vec::new()).await;
    offer_matches(state, library).await;
    announce(app, view)
}

/// Takes the marks off the SoundCloud songs of a reply that can be played. A
/// library that fails costs that and nothing else.
async fn clear_marks(library: Arc<Library>, results: &Results) {
    let playable: Vec<String> = results
        .songs
        .iter()
        .filter(|track| !results.unplayable.contains(&track.id))
        .flat_map(|track| &track.sources)
        .filter(|source| source.kind == SourceKind::SoundCloud)
        .map(|source| source.id.clone())
        .collect();
    if playable.is_empty() {
        return;
    }
    let work = move || library.clear_soundcloud_marks(&playable);
    let _ = tauri::async_runtime::spawn_blocking(work).await;
}

/// What the search state takes: nothing found is an answer, a source that
/// cannot search is an unexpected one.
fn found(outcome: Result<Results, SourceError>) -> Result<Parsed, ServiceError> {
    match outcome {
        Ok(found) if found.is_empty() => Ok(Parsed::NoResults),
        Ok(found) => Ok(Parsed::Found(Box::new(found))),
        Err(SourceError::Service(error)) => Err(error),
        Err(SourceError::Unsupported) => Err(ServiceError::Unexpected),
    }
}

/// What the caches hold for `query` under this type chip. Read without the
/// app's lock: an account change takes that lock too.
fn cached<R: Runtime>(
    app: &AppHandle<R>,
    account: &AccountHandle,
    soundcloud: &SoundCloudHandle,
    query: &str,
    kind: SearchKind,
) -> Cached {
    Cached {
        youtube: account.youtube().cached_results(query, kind),
        soundcloud: soundcloud.service().cached_results(query),
        spotify: spotify_search::cached(app, query),
    }
}

/// A source chip change. Sends nothing to any service.
#[tauri::command]
pub async fn set_search_filter<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, SharedState>,
    account: State<'_, AccountHandle>,
    soundcloud: State<'_, SoundCloudHandle>,
    filter: SourceFilter,
) -> Result<(), IpcError> {
    let (query, kind) = lock(&state).submitted();
    spotify_player::note_search(&app, &state);
    let cached = cached(&app, &account, &soundcloud, &query, kind);
    let view = lock(&state).set_search_filter(filter, &query, kind, cached);
    app.search_changed(&view)?;
    renote_owners(&app, &state).await
}

/// A type chip change. What the chip already found shows at once; otherwise
/// Rust asks each service the chip concerns once, through its gate. The webview
/// only names the chip.
#[tauri::command]
pub async fn set_search_kind<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, SharedState>,
    account: State<'_, AccountHandle>,
    soundcloud: State<'_, SoundCloudHandle>,
    kind: SearchKind,
) -> Result<(), IpcError> {
    let (query, _) = lock(&state).submitted();
    spotify_player::note_search(&app, &state);
    let cached = cached(&app, &account, &soundcloud, &query, kind);
    let submitted = lock(&state).set_search_kind(kind, &query, cached);
    if let Some(view) = submitted.view {
        app.search_changed(&view)?;
    }
    renote_owners(&app, &state).await?;
    answer(&app, &state, &account, &soundcloud, &submitted.tickets).await
}

/// The page a search hit opened, once the Hit route is showing: the songs
/// Rust holds for it, or one request through the gate of the hit's service. The
/// webview only names the hit; nothing is sent before it is opened, and a page
/// that failed before sends nothing unless `retry` says the user asked again.
#[tauri::command]
pub async fn get_hit_page(
    state: State<'_, SharedState>,
    account: State<'_, AccountHandle>,
    id: Uuid,
    retry: bool,
) -> Result<HitPageView, IpcError> {
    let youtube = Arc::clone(account.youtube());
    page_with(&*youtube, &state, id, retry).await
}

/// Takes the page of the hit `id` from `source`, unless the state holds it.
async fn page_with(
    source: &impl Source,
    state: &SharedState,
    id: Uuid,
    retry: bool,
) -> Result<HitPageView, IpcError> {
    let mut retry = retry;
    let (hit, _asking) = loop {
        let ask = lock(state).page_for(id, retry)?;
        match ask {
            PageAsk::Done(view) => return Ok(view),
            PageAsk::Ask(hit, asking) => break (hit, asking),
            PageAsk::Wait(landing) => {
                landing.over().await;
                // The answer it waited for is the retry's too.
                retry = false;
            }
        }
    };
    let wanted = || lock(state).is_page_wanted(id);
    let outcome = match source.page(&hit, wanted).await {
        Ok(songs) => Ok(songs),
        Err(SourceError::Service(error)) => Err(error),
        Err(SourceError::Unsupported) => Err(ServiceError::Unexpected),
    };
    Ok(lock(state).finish_page(id, outcome)?)
}

/// Drops a service's live results after its account has changed.
pub fn account_changed<R: Runtime>(app: &AppHandle<R>, service: Service) {
    let state = app.state::<SharedState>();
    spotify_player::note_search(app, state.inner());
    let view = lock(state.inner()).forget_live_search(service);
    // A failure means the window is gone: nobody is left to tell.
    let _ = app.search_changed(&view);
}

#[cfg(test)]
mod tests {
    use super::super::tests::RecordingSink;
    use super::*;
    use crate::catalog::{SearchStatus, Track};
    use crate::library::testing::{mark_soundcloud, memory, song};
    use crate::sources::testing::FakeSource;

    /// The ticket of a search that only YouTube Music is asked.
    fn ticket(state: &SharedState, query: &str) -> Ticket {
        let mut submitted = lock(state).submit_search(query, SourceFilter::YouTube);
        submitted.tickets.remove(0)
    }

    #[test]
    fn a_submit_announces_that_it_is_loading() {
        let state = SharedState::default();
        let sink = RecordingSink::default();

        let tickets = begin(&state, &sink, "paper", SourceFilter::All).unwrap();

        assert_eq!(tickets.len(), 2);
        let announced = sink.searches.borrow();
        assert_eq!(announced.len(), 1);
        assert_eq!(announced[0].status, SearchStatus::Loading);
    }

    #[test]
    fn a_repeat_of_the_pending_query_announces_nothing() {
        let state = SharedState::default();
        let sink = RecordingSink::default();
        begin(&state, &sink, "paper", SourceFilter::All).unwrap();

        let again = begin(&state, &sink, "paper", SourceFilter::All).unwrap();

        assert_eq!(again, []);
        assert_eq!(sink.searches.borrow().len(), 1);
    }

    #[tokio::test]
    async fn a_source_that_found_songs_shows_them() {
        let state = SharedState::default();
        let ticket = ticket(&state, "paper");
        let source = FakeSource::answering(Ok(Results::of_songs(vec![song(1), song(2)])));

        let view = search_with(&source, &state, &ticket, None).await.unwrap();

        assert_eq!(view.status, SearchStatus::Results);
        assert_eq!(view.tracks.len(), 2);
        assert_eq!(source.searched(), [("paper".to_owned(), SearchKind::All)]);
    }

    #[tokio::test]
    async fn a_song_the_search_reports_as_whole_loses_its_mark() {
        let library = Arc::new(memory().0);
        let whole = mark_soundcloud(&library, 1);
        let barred = mark_soundcloud(&library, 2);
        let state = SharedState::default();
        let submitted = lock(&state).submit_search("paper", SourceFilter::SoundCloud);
        let source = FakeSource::answering(Ok(Results {
            unplayable: vec![barred.id],
            ..Results::of_songs(vec![whole.clone(), barred.clone()])
        }));

        search_with(
            &source,
            &state,
            &submitted.tickets[0],
            Some(Arc::clone(&library)),
        )
        .await;

        assert_eq!(library.unplayable(&whole).unwrap(), None);
        assert!(library.unplayable(&barred).unwrap().is_some());
    }

    #[tokio::test]
    async fn a_song_the_library_holds_shows_under_the_id_it_is_held_by() {
        let library = Arc::new(memory().0);
        library.keep(&song(1)).unwrap();
        let state = SharedState::default();
        let ticket = ticket(&state, "paper");
        // The same video, under another id.
        let found = Track {
            id: Uuid::from_u128(99),
            ..song(1)
        };
        let source = FakeSource::answering(Ok(Results::of_songs(vec![found])));

        let view = search_with(&source, &state, &ticket, Some(library))
            .await
            .unwrap();

        assert_eq!(view.tracks[0].id, song(1).id);
    }

    #[tokio::test]
    async fn a_source_with_no_songs_says_so() {
        let state = SharedState::default();
        let ticket = ticket(&state, "zzz");
        let source = FakeSource::answering(Ok(Results::default()));

        let view = search_with(&source, &state, &ticket, None).await.unwrap();

        assert_eq!(view.status, SearchStatus::NoResults);
    }

    #[tokio::test]
    async fn a_refusal_blocks_the_search() {
        let state = SharedState::default();
        let ticket = ticket(&state, "paper");
        let source = FakeSource::answering(Err(ServiceError::RateLimited.into()));

        let view = search_with(&source, &state, &ticket, None).await.unwrap();

        assert_eq!(view.status, SearchStatus::Blocked);
    }

    #[tokio::test]
    async fn all_keeps_youtube_results_when_soundcloud_fails() {
        let state = SharedState::default();
        let submitted = lock(&state).submit_search("paper", SourceFilter::All);
        let youtube = FakeSource::answering(Ok(Results::of_songs(vec![song(1)])));
        let soundcloud = FakeSource::answering(Err(ServiceError::Offline.into()));

        search_with(&youtube, &state, &submitted.tickets[0], None).await;
        let view = search_with(&soundcloud, &state, &submitted.tickets[1], None)
            .await
            .unwrap();

        assert_eq!(view.status, SearchStatus::Results);
        assert_eq!(view.tracks.len(), 1);
        assert_eq!(view.soundcloud, SearchStatus::Offline);
        let asked = [("paper".to_owned(), SearchKind::Songs)];
        assert_eq!(soundcloud.searched(), asked);
    }

    #[tokio::test]
    async fn a_replaced_search_shows_nothing() {
        let state = SharedState::default();
        let old = ticket(&state, "old");
        ticket(&state, "new");
        let source = FakeSource::answering(Ok(Results::of_songs(vec![song(1)])));

        assert_eq!(search_with(&source, &state, &old, None).await, None);
    }

    /// A state whose last search found one album, id 42, and that has opened it.
    fn opened_album() -> SharedState {
        let state = SharedState::default();
        let ticket = ticket(&state, "ada");
        let album = crate::catalog::Hit {
            id: Uuid::from_u128(42),
            kind: crate::catalog::HitKind::Album,
            title: "Night Market".to_owned(),
            by: vec!["Ada Brook".to_owned()],
            detail: None,
            artwork_url: None,
            page: Some(crate::catalog::SourceRef::youtube("MPREfakeAlbum")),
        };
        let found = Results {
            albums: vec![album],
            ..Results::default()
        };
        lock(&state).finish_search(&ticket, Ok(Parsed::Found(Box::new(found))));
        lock(&state)
            .navigate(crate::state::Route::Hit {
                id: Uuid::from_u128(42),
            })
            .unwrap();
        state
    }

    #[tokio::test]
    async fn an_opened_page_asks_its_source_once_and_then_the_state_holds_it() {
        let state = opened_album();
        let id = Uuid::from_u128(42);
        let source = FakeSource::answering(Ok(Results::default())).listing(Ok(vec![song(1)]));

        let first = page_with(&source, &state, id, false).await.unwrap();
        let again = page_with(&source, &state, id, false).await.unwrap();

        assert_eq!(first.status, crate::catalog::PageStatus::Ready);
        assert_eq!(first.tracks.len(), 1);
        assert_eq!(again, first);
        assert_eq!(source.paged(), [id]);
    }

    #[tokio::test]
    async fn two_opens_of_a_page_at_once_send_one_request_and_both_get_its_songs() {
        /// Answers a page once it is let.
        struct Slow {
            asked: std::sync::atomic::AtomicUsize,
            answer: tokio::sync::Semaphore,
        }

        impl Source for Slow {
            async fn search(
                &self,
                _: &str,
                _: SearchKind,
                _: usize,
                _: impl Fn() -> bool + Send + Sync,
            ) -> Result<Results, SourceError> {
                Err(SourceError::Unsupported)
            }

            async fn related(
                &self,
                _: &SourceRef,
                _: impl Fn() -> bool + Send + Sync,
            ) -> Result<Vec<Track>, SourceError> {
                Err(SourceError::Unsupported)
            }

            fn kept_related(&self, _: &SourceRef) -> Option<Vec<Track>> {
                None
            }

            async fn page(
                &self,
                _: &crate::catalog::Hit,
                _: impl Fn() -> bool + Send + Sync,
            ) -> Result<Vec<Track>, SourceError> {
                self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                self.answer.acquire().await.unwrap().forget();
                Ok(vec![song(1)])
            }
        }

        let state = opened_album();
        let id = Uuid::from_u128(42);
        let source = Slow {
            asked: Default::default(),
            answer: tokio::sync::Semaphore::new(0),
        };
        let release = async {
            for _ in 0..5 {
                tokio::task::yield_now().await;
            }
            source.answer.add_permits(2);
        };

        let (first, second, ()) = tokio::join!(
            page_with(&source, &state, id, false),
            page_with(&source, &state, id, false),
            release
        );

        assert_eq!(source.asked.load(std::sync::atomic::Ordering::SeqCst), 1);
        let first = first.unwrap();
        assert_eq!(first.status, crate::catalog::PageStatus::Ready);
        assert_eq!(second.unwrap(), first);
    }

    /// Answers with nothing, and by then its own search has been replaced.
    struct Replaced<'a>(&'a SharedState);

    impl Source for Replaced<'_> {
        async fn search(
            &self,
            _: &str,
            _: SearchKind,
            _: usize,
            _: impl Fn() -> bool + Send + Sync,
        ) -> Result<Results, SourceError> {
            lock(self.0).forget_live_search(Service::SoundCloud);
            Ok(Results::default())
        }

        async fn related(
            &self,
            _: &SourceRef,
            _: impl Fn() -> bool + Send + Sync,
        ) -> Result<Vec<Track>, SourceError> {
            Err(SourceError::Unsupported)
        }

        fn kept_related(&self, _: &SourceRef) -> Option<Vec<Track>> {
            None
        }
    }

    #[tokio::test]
    async fn rows_that_took_new_ids_are_announced_though_the_search_was_replaced() {
        let library = Arc::new(memory().0);
        let state = SharedState::default();
        let submitted = lock(&state).submit_search("paper", SourceFilter::All);
        let found = Track {
            id: Uuid::from_u128(99),
            ..song(1)
        };
        let youtube = FakeSource::answering(Ok(Results::of_songs(vec![found])));
        let first = search_with(
            &youtube,
            &state,
            &submitted.tickets[0],
            Some(Arc::clone(&library)),
        )
        .await
        .unwrap();
        assert_eq!(first.tracks[0].id, Uuid::from_u128(99));
        // The song is kept while SoundCloud's search is out, and that search
        // is replaced before its answer is taken up.
        library.keep(&song(1)).unwrap();
        let soundcloud = Replaced(&state);

        let view = search_with(&soundcloud, &state, &submitted.tickets[1], Some(library)).await;

        let view = view.expect("the rows changed, so there is a view to announce");
        assert_eq!(view.tracks[0].id, song(1).id);
        assert_eq!(view, lock(&state).search_view());
    }

    #[tokio::test]
    async fn a_page_that_fails_says_why_and_is_asked_again_only_on_request() {
        let state = opened_album();
        let id = Uuid::from_u128(42);
        let source = FakeSource::answering(Ok(Results::default()))
            .listing(Err(ServiceError::Offline.into()));

        let view = page_with(&source, &state, id, false).await.unwrap();
        let held = page_with(&source, &state, id, false).await.unwrap();
        page_with(&source, &state, id, true).await.unwrap();

        assert_eq!(view.status, crate::catalog::PageStatus::Offline);
        assert_eq!(held, view);
        assert_eq!(source.paged(), [id, id]);
    }

    #[tokio::test]
    async fn a_source_with_no_pages_gives_an_unexpected_page_and_a_page_not_open_is_refused() {
        let state = opened_album();
        let id = Uuid::from_u128(42);
        let source = FakeSource::answering(Ok(Results::default()));

        let view = page_with(&source, &state, id, false).await.unwrap();

        assert_eq!(view.status, crate::catalog::PageStatus::Unexpected);
        let other = Uuid::from_u128(9);
        assert!(page_with(&source, &state, other, false).await.is_err());
        assert_eq!(source.paged(), [id]);
    }
}
