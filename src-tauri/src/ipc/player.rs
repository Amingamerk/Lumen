//! Player commands in, player events out. The rules live in `audio`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager, Runtime, State};
use tokio::sync::Notify;
use uuid::Uuid;

use super::account::AccountHandle;
use super::library::{LibraryHandle, blocking, find_track};
use super::playback::{AppResolver, play_stream, resolve_in_background};
use super::soundcloud::SoundCloudHandle;
use super::{EventSink, IpcError, SharedState, lock, radio, recovery, spotify_player};
use crate::audio::{
    DEFAULT_VOLUME, Engine, EngineEvent, Media, MpvEngine, MpvEvents, MpvShutdown, Placement,
    PlaybackStatus, Player, PlayerError, PlayerEvent, PlayerState, QueueSlice, RadioContext,
    RadioTicket, Refill, RefillTicket, RoutingEngine, TrackLookup, file_media,
};
use crate::catalog::{Catalog, SourceKind, SourceRef, Track, TrackRow, Unplayable};
use crate::library::{Library, PlayLog};
use crate::queue::Repeat;
use crate::recs::{LibraryRecommender, NoPicks, Recommender};
use crate::sources::spotify::web_player::is_track_id;

/// Events sent to the UI. Mirrored in `src/lib/ipc.ts`.
pub const PLAYER_CHANGED: &str = "player-changed";
pub const PLAYER_POSITION: &str = "player-position";

/// libmpv in the app, stand-ins in tests.
pub(super) type AppPlayer = Player<Box<dyn Engine>>;

/// The settings shuffle and repeat are kept under.
const SHUFFLE_SETTING: &str = "shuffle";
const REPEAT_SETTING: &str = "repeat";
/// The volume is kept under this setting too.
const VOLUME_SETTING: &str = "volume";

/// The player behind its own lock, so playback never waits for a search. Clones
/// share it, so one can move to a blocking thread.
#[derive(Clone)]
pub struct PlayerHandle {
    player: Arc<Mutex<AppPlayer>>,
    /// Held while shuffle and repeat are written.
    saving: Arc<Mutex<()>>,
}

impl PlayerHandle {
    fn with_recommender(
        catalog: Arc<Catalog>,
        engine: Box<dyn Engine>,
        recommender: Box<dyn Recommender>,
    ) -> Self {
        let player = Arc::new(Mutex::new(Player::new(engine, catalog, recommender)));
        Self {
            player,
            saving: Arc::default(),
        }
    }

    /// A player that picks from the catalog.
    #[cfg(test)]
    fn new(catalog: Arc<Catalog>, engine: Box<dyn Engine>) -> Self {
        let recommender = crate::recs::StaticRecommender::new(Arc::clone(&catalog));
        Self::with_recommender(catalog, engine, Box::new(recommender))
    }

    /// A player whose Queue finds its songs in `tracks`.
    #[cfg(test)]
    pub(super) fn with_tracks(
        catalog: Arc<Catalog>,
        engine: Box<dyn Engine>,
        tracks: Box<dyn TrackLookup>,
    ) -> Self {
        let handle = Self::new(catalog, engine);
        lock(&handle.player).set_tracks(tracks);
        handle
    }

    /// A player whose autoplay picks from `library` as it is now, timed by
    /// `clock`.
    #[cfg(test)]
    pub(super) fn picking_from(
        library: Arc<Library>,
        tracks: Box<dyn TrackLookup>,
        clock: crate::sources::youtube::testing::FakeClock,
    ) -> Self {
        let recommender = LibraryRecommender::new(library);
        recommender.refresh();
        let engine = Box::new(crate::audio::FakeEngine::default());
        let catalog = Arc::new(Catalog::empty());
        let handle = Self::with_recommender(catalog, engine, Box::new(recommender));
        let mut player = lock(&handle.player);
        player.set_tracks(tracks);
        player.set_clock(clock);
        drop(player);
        handle
    }

    /// The song that waits for its stream gets one and starts.
    #[cfg(test)]
    pub(super) fn open_song(&self) {
        let mut player = lock(&self.player);
        let fetch = player.due_fetch().expect("a fetch is due");
        let media = Media::Stream {
            url: "https://a.googlevideo.com/x".to_owned(),
            headers: Vec::new(),
            expires_at: None,
        };
        player.finish_fetch(fetch.ticket, Ok(media));
        player.on_engine_event(EngineEvent::Loaded);
    }

    #[cfg(test)]
    pub(super) fn set_repeat(&self, repeat: Repeat) {
        lock(&self.player).set_repeat(repeat);
    }

    /// Where the plays of this run are written.
    fn log_to(&self, log: Box<dyn PlayLog>) {
        lock(&self.player).set_log(log);
    }

    /// The song that is current, as the library would keep it.
    pub fn current_track(&self) -> Option<Track> {
        lock(&self.player).current_track()
    }

    /// Plays a file before the UI is there to ask: it reads the state later.
    fn play_file(&self, path: PathBuf) {
        let (media, row) = file_media(path);
        lock(&self.player).play_media(media, row);
    }
}

/// The library's Tracks, found by id for the Queue.
struct LibraryTracks {
    library: Arc<Library>,
    /// Whether Spotify's web player may start a song now.
    web_ready: Box<dyn Fn() -> bool + Send + Sync>,
    /// Whether the playback account is connected.
    web_connected: Box<dyn Fn() -> bool + Send + Sync>,
}

impl TrackLookup for LibraryTracks {
    fn track(&self, id: Uuid) -> Option<Track> {
        self.library.track(id).ok().flatten()
    }

    fn waiting(&self, id: Uuid) -> bool {
        self.library.spotify_waiting(id).unwrap_or(false)
    }

    fn unplayable(&self, track: &Track) -> Option<Unplayable> {
        self.library.unplayable(track).ok().flatten()
    }

    fn web_media(&self, track: &Track) -> Option<Media> {
        let song = track
            .sources
            .iter()
            .find(|source| source.kind == SourceKind::Spotify && is_track_id(&source.id))?;
        Some(Media::Spotify {
            track_id: song.id.clone(),
            title: track.title.clone(),
        })
    }

    fn web_ready(&self) -> bool {
        (self.web_ready)()
    }

    fn web_connected(&self) -> bool {
        (self.web_connected)()
    }
}

/// A song waiting for its stream. It outlives the command that chose it.
pub struct Pending {
    player: Arc<Mutex<AppPlayer>>,
    key: u32,
}

impl Pending {
    /// Whether it is still the song to play.
    pub fn wanted(&self) -> bool {
        lock(&self.player).awaits(self.key)
    }

    /// The change the outcome made, if it was still wanted.
    pub fn finish(&self, outcome: Result<Media, String>) -> Option<PlayerState> {
        lock(&self.player).finish_stream(self.key, outcome)
    }
}

impl PlayerHandle {
    /// Queues the Tracks by id, plays the one at `start`, from `source` if one
    /// was picked, and announces it.
    pub fn play_list(
        &self,
        sink: &impl EventSink,
        tracks: Vec<Uuid>,
        start: usize,
        source: Option<SourceKind>,
    ) -> Result<(), IpcError> {
        command(self, sink, |p| {
            p.play_list_from(tracks, start, source).map(Some)
        })
    }

    /// Plays the Spotify version of a library song by itself and announces it.
    pub fn play_spotify(&self, sink: &impl EventSink, track: Uuid) -> Result<(), IpcError> {
        command(self, sink, |p| p.play_spotify(track).map(Some))
    }

    /// Reads again what plays the songs to come, after a match changed.
    pub fn matches_changed(&self, sink: &impl EventSink) -> Result<(), IpcError> {
        command(self, sink, |p| Ok(Some(p.matches_changed())))
    }

    /// Adds a song the library knows to the Queue and announces it.
    pub fn enqueue(
        &self,
        sink: &impl EventSink,
        track: Uuid,
        placement: Placement,
    ) -> Result<(), IpcError> {
        command(self, sink, |p| p.enqueue(track, placement))
    }

    /// A radio has been asked for: any that still waits is replaced by it.
    pub fn claim_radio(&self) -> RadioTicket {
        lock(&self.player).claim_radio()
    }

    pub fn awaits_radio(&self, ticket: RadioTicket) -> bool {
        lock(&self.player).awaits_radio(ticket)
    }

    /// The seed of a radio plays, or goes on, and that is announced. `false`
    /// for a radio that has been replaced.
    pub fn start_radio(
        &self,
        sink: &impl EventSink,
        ticket: RadioTicket,
        seed: Uuid,
        shown: Uuid,
    ) -> Result<bool, IpcError> {
        // The lock is released before the event goes out. The revision keeps order.
        let changed = lock(&self.player).start_radio(ticket, seed, shown);
        if let Some(state) = &changed {
            sink.player_changed(state)?;
        }
        Ok(changed.is_some())
    }

    pub fn radio_context(&self, ticket: RadioTicket) -> Option<RadioContext> {
        lock(&self.player).radio_context(ticket)
    }

    /// The radio of `ticket` has had its say, with songs or without.
    pub fn end_radio(&self, ticket: RadioTicket) {
        lock(&self.player).end_radio(ticket);
    }

    pub fn due_refill(&self) -> Option<Refill> {
        lock(&self.player).due_refill()
    }

    pub fn wants_refill(&self, ticket: RefillTicket) -> bool {
        lock(&self.player).wants_refill(ticket)
    }

    pub fn refill_context(&self, ticket: RefillTicket) -> Option<RadioContext> {
        lock(&self.player).refill_context(ticket)
    }

    /// Appends the songs of a refill and announces it. `false` if they were not
    /// taken.
    pub fn finish_refill(
        &self,
        sink: &impl EventSink,
        ticket: RefillTicket,
        context: &RadioContext,
        songs: Vec<Uuid>,
    ) -> Result<bool, IpcError> {
        let changed = lock(&self.player).finish_refill(ticket, context, songs);
        if let Some(state) = &changed {
            sink.player_changed(state)?;
        }
        Ok(changed.is_some())
    }

    /// Queues the songs of a radio and announces it. `false` if the radio has
    /// been replaced or had nothing to add.
    pub fn finish_radio(
        &self,
        sink: &impl EventSink,
        ticket: RadioTicket,
        songs: Vec<Uuid>,
    ) -> Result<bool, IpcError> {
        let changed = lock(&self.player).finish_radio(ticket, songs);
        if let Some(state) = &changed {
            sink.player_changed(state)?;
        }
        Ok(changed.is_some())
    }

    #[cfg(test)]
    pub fn queue_slice(&self, offset: usize, limit: usize) -> QueueSlice {
        lock(&self.player).queue_slice(offset, limit)
    }

    /// Shows `row` as loading and announces it.
    pub fn begin_stream(
        &self,
        sink: &impl EventSink,
        source: SourceRef,
        row: TrackRow,
    ) -> Result<Pending, IpcError> {
        // The lock is released before the event goes out. The revision keeps order.
        let (key, state) = lock(&self.player).begin_stream(source, row);
        sink.player_changed(&state)?;
        Ok(Pending {
            player: Arc::clone(&self.player),
            key,
        })
    }
}

/// The transport commands, as the UI and the media keys give them.
impl PlayerHandle {
    pub fn state(&self) -> PlayerState {
        lock(&self.player).state()
    }

    /// Plays or pauses. A stream that failed is asked for again instead, and
    /// returned for the caller to resolve.
    pub fn toggle(&self, sink: &impl EventSink) -> Result<Option<(SourceRef, Pending)>, IpcError> {
        self.toggle_if(sink, |_| true)
    }

    /// Like [`PlayerHandle::toggle`], if `wanted` says so of the status as it
    /// stands. Nothing else can change the player in between.
    pub fn toggle_if(
        &self,
        sink: &impl EventSink,
        wanted: impl FnOnce(PlaybackStatus) -> bool,
    ) -> Result<Option<(SourceRef, Pending)>, IpcError> {
        // The lock is released before the event goes out. The revision keeps order.
        let (retried, changed) = {
            let mut player = lock(&self.player);
            if !wanted(player.state().status) {
                return Ok(None);
            }
            match player.retry_stream() {
                Some((source, key, state)) => (Some((source, key)), Some(state)),
                None => (None, player.toggle_play()),
            }
        };
        if let Some(state) = changed {
            sink.player_changed(&state)?;
        }
        Ok(retried.map(|(source, key)| {
            let player = Arc::clone(&self.player);
            (source, Pending { player, key })
        }))
    }

    pub fn next(&self, sink: &impl EventSink) -> Result<(), IpcError> {
        command(self, sink, |p| Ok(p.next_track()))
    }

    pub fn previous(&self, sink: &impl EventSink) -> Result<(), IpcError> {
        command(self, sink, |p| Ok(p.previous_track()))
    }

    pub fn seek(&self, sink: &impl EventSink, position_ms: i64) -> Result<(), IpcError> {
        command(self, sink, |p| Ok(p.seek(position_ms)))
    }
}

impl PlayerHandle {
    /// Takes up shuffle and repeat as the last run left them. A setting that
    /// is missing or cannot be read means off.
    fn restore_modes(&self, library: &Library) {
        let kept = |key| library.setting(key).ok().flatten();
        let shuffle = kept(SHUFFLE_SETTING).as_deref() == Some("on");
        let repeat = match kept(REPEAT_SETTING).as_deref() {
            Some("all") => Repeat::All,
            Some("one") => Repeat::One,
            _ => Repeat::Off,
        };
        let mut player = lock(&self.player);
        player.set_shuffle(shuffle);
        player.set_repeat(repeat);
    }

    /// Takes up the volume as the last run left it. A setting that is missing,
    /// not a number or above 100 means the default.
    fn restore_volume(&self, library: &Library) {
        let volume = library
            .setting(VOLUME_SETTING)
            .ok()
            .flatten()
            .and_then(|kept| kept.parse::<u8>().ok())
            .filter(|volume| *volume <= 100)
            .unwrap_or(DEFAULT_VOLUME);
        lock(&self.player).set_volume(i64::from(volume));
    }

    /// Changes the volume, announces it and keeps it for the next launch.
    /// Writes to the database, so it belongs on a blocking thread.
    fn change_volume_kept(
        &self,
        sink: &impl EventSink,
        library: Option<&Library>,
        act: impl FnOnce(&mut AppPlayer) -> Option<PlayerState>,
    ) -> Result<(), IpcError> {
        let announced = command(self, sink, |p| Ok(act(p)));
        if let Some(library) = library {
            // Read once it is this write's turn, so the last write is the latest.
            let _turn = lock(&self.saving);
            let volume = lock(&self.player).state().volume;
            if let Err(error) = library.set_setting(VOLUME_SETTING, &volume.to_string()) {
                eprintln!("lumen: could not keep the volume: {error}");
            }
        }
        announced
    }

    /// Changes shuffle or repeat, announces it and keeps both for the next
    /// launch. Writes to the database, so it belongs on a blocking thread.
    fn change_modes(
        &self,
        sink: &impl EventSink,
        library: Option<&Library>,
        act: impl FnOnce(&mut AppPlayer) -> Option<PlayerState>,
    ) -> Result<(), IpcError> {
        let announced = command(self, sink, |p| Ok(act(p)));
        if let Some(library) = library {
            self.save_modes(library);
        }
        announced
    }

    fn save_modes(&self, library: &Library) {
        // The player is read once it is this write's turn, so the last write
        // holds the latest modes.
        let _turn = lock(&self.saving);
        let (shuffle, repeat) = lock(&self.player).modes();
        let shuffle = if shuffle { "on" } else { "off" };
        let repeat = match repeat {
            Repeat::Off => "off",
            Repeat::All => "all",
            Repeat::One => "one",
        };
        let saved = library
            .set_setting(SHUFFLE_SETTING, shuffle)
            .and_then(|()| library.set_setting(REPEAT_SETTING, repeat));
        // The modes hold for this run either way.
        if let Err(error) = saved {
            eprintln!("lumen: could not keep shuffle and repeat: {error}");
        }
    }
}

/// How long [`AudioThread::stop`] waits for mpv to shut down.
const STOP_PATIENCE: Duration = Duration::from_secs(2);

/// The thread that reads mpv's events. It holds the player, and with it the
/// engine, so dropping the engine cannot end it: [`AudioThread::stop`] does.
pub struct AudioThread {
    shutdown: MpvShutdown,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl AudioThread {
    fn new(shutdown: MpvShutdown, thread: JoinHandle<()>) -> Self {
        Self {
            shutdown,
            thread: Mutex::new(Some(thread)),
        }
    }

    /// Tells mpv to quit and waits a little for the thread to end. Whether it
    /// ended; if not, the process exit ends it.
    pub fn stop(&self) -> bool {
        self.shutdown.shut_down();
        let Some(thread) = lock(&self.thread).take() else {
            return true;
        };
        let started = Instant::now();
        while !thread.is_finished() {
            if started.elapsed() >= STOP_PATIENCE {
                return false;
            }
            thread::sleep(Duration::from_millis(10));
        }
        thread.join().is_ok()
    }
}

/// What autoplay picks from: the library, if it can be read. Playback goes on
/// without picks when it cannot.
fn recommender(library: Option<&Arc<Library>>) -> Box<dyn Recommender> {
    let Some(library) = library else {
        return Box::new(NoPicks);
    };
    match LibraryRecommender::start(Arc::clone(library)) {
        Ok(recommender) => Box::new(recommender),
        Err(error) => {
            eprintln!("lumen: autoplay is off: {error}");
            Box::new(NoPicks)
        }
    }
}

/// Sets the player up over libmpv, plays `file` if the launch asked for one,
/// and starts listening to mpv.
pub fn start<R: Runtime>(app: &AppHandle<R>, file: Option<PathBuf>) -> anyhow::Result<()> {
    let catalog = lock(app.state::<SharedState>().inner()).catalog();
    let (mpv, events) = MpvEngine::new()?;
    let shutdown = mpv.shutdown_handle();
    // Spotify songs go to Spotify's web player, everything else to libmpv.
    let (web, driving) = spotify_player::engine(app);
    let library = super::library::open_shared(app);
    let handle = PlayerHandle::with_recommender(
        catalog,
        Box::new(RoutingEngine::new(mpv, web)),
        recommender(library.as_ref()),
    );
    if let Some(writer) = super::library::play_log(app) {
        handle.log_to(Box::new(writer));
    }
    let refill_library = library.clone();
    if let Some(library) = library {
        handle.restore_modes(&library);
        handle.restore_volume(&library);
        let sink = app.clone();
        let account = app.clone();
        lock(&handle.player).set_tracks(Box::new(LibraryTracks {
            library,
            web_ready: Box::new(move || spotify_player::ready(&sink)),
            web_connected: Box::new(move || spotify_player::connected(&account)),
        }));
    }
    if let Some(path) = file {
        handle.play_file(path);
    }
    let player = Arc::clone(&handle.player);
    let wake = Arc::new(Notify::new());
    let changed = Arc::clone(&wake);
    let refill = Arc::new(Notify::new());
    let queued = Arc::clone(&refill);
    lock(&player).on_change(move || {
        changed.notify_one();
        queued.notify_one();
    });
    if let Some(library) = refill_library {
        radio::refill_after(app, handle.clone(), library, refill);
    }
    app.manage(handle);
    tauri::async_runtime::spawn(recovery::watch(
        app.clone(),
        Arc::clone(&player),
        Arc::clone(app.state::<AccountHandle>().youtube()),
        Arc::clone(app.state::<SoundCloudHandle>().service()),
        Arc::clone(app.state::<Arc<AppResolver>>().inner()),
        wake,
    ));
    let sink = app.clone();
    let thread = listen(events, move |event| {
        // A failure means the window is gone: nobody is left to tell.
        let _ = relay(&player, event, &sink);
    })?;
    app.manage(AudioThread::new(shutdown, thread));
    let player = Arc::clone(&app.state::<PlayerHandle>().player);
    let sink = app.clone();
    spotify_player::run(app, driving, move |web, generation, event| {
        let current = || web.is_current(generation);
        // A failure means the window is gone: nobody is left to tell.
        let _ = relay_current(&player, current, event, &sink);
    });
    Ok(())
}

/// Ends playback before the app exits, so mpv shuts down cleanly.
pub fn stop<R: Runtime>(app: &AppHandle<R>) {
    if let Some(audio) = app.try_state::<AudioThread>() {
        audio.stop();
    }
    // The song that plays now ends with the app, and the history says so.
    if let Some(handle) = app.try_state::<PlayerHandle>() {
        lock(&handle.player).shutdown();
    }
}

/// Hands each event mpv reports to `heard`, on a thread of its own, until mpv
/// shuts down.
fn listen(
    mut events: MpvEvents,
    mut heard: impl FnMut(EngineEvent) + Send + 'static,
) -> std::io::Result<JoinHandle<()>> {
    thread::Builder::new()
        .name("mpv-events".to_owned())
        .spawn(move || {
            while let Some(event) = events.wait() {
                heard(event);
            }
        })
}

/// Gives the player what the engine heard, and tells the UI what came of it.
fn relay(
    player: &Mutex<AppPlayer>,
    event: EngineEvent,
    sink: &impl EventSink,
) -> Result<(), IpcError> {
    relay_current(player, || true, event, sink)
}

/// As [`relay`], unless `current` says that the event is of a song the engine
/// has let go of. It is asked under the player's lock, so no load comes between.
fn relay_current(
    player: &Mutex<AppPlayer>,
    current: impl FnOnce() -> bool,
    event: EngineEvent,
    sink: &impl EventSink,
) -> Result<(), IpcError> {
    // The lock is released before the event goes out. The revision keeps order.
    let heard = {
        let mut player = lock(player);
        current().then(|| player.on_engine_event(event)).flatten()
    };
    match heard {
        Some(heard) => announce(&heard, sink),
        None => Ok(()),
    }
}

/// Sends what the engine found out.
fn announce(event: &PlayerEvent, sink: &impl EventSink) -> Result<(), IpcError> {
    match event {
        PlayerEvent::Changed(state) => sink.player_changed(state),
        PlayerEvent::Position(position) => sink.player_position(position),
    }
}

/// Runs one change on the player. Only a real change is announced; the answer to
/// a command is the event.
fn command(
    handle: &PlayerHandle,
    sink: &impl EventSink,
    act: impl FnOnce(&mut AppPlayer) -> Result<Option<PlayerState>, PlayerError>,
) -> Result<(), IpcError> {
    // The lock is released before the event goes out. The revision keeps order.
    let changed = act(&mut lock(&handle.player))?;
    if let Some(state) = changed {
        sink.player_changed(&state)?;
    }
    Ok(())
}

#[tauri::command]
pub fn get_player_state(player: State<'_, PlayerHandle>) -> PlayerState {
    player.state()
}

#[tauri::command]
pub fn play_collection<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    id: String,
    index: usize,
) -> Result<(), IpcError> {
    command(&player, &app, |p| p.play_collection(&id, index).map(Some))
}

#[tauri::command]
pub async fn play_search_result<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, SharedState>,
    player: State<'_, PlayerHandle>,
    library: State<'_, LibraryHandle>,
    track_id: Uuid,
) -> Result<(), IpcError> {
    // The app's lock is released before the player's is taken.
    let on_spotify = lock(&state).web_pick(track_id);
    if let Some(track) = on_spotify {
        let (player, library) = (player.inner().clone(), library.inner().clone());
        return blocking(move || play_on_spotify(&player, library.library()?, &app, &track)).await;
    }
    let (source, row) = lock(&state).search_pick(track_id)?;
    play_stream(&app, &player, source, row)
}

/// Keeps a search hit that only Spotify plays, and plays it as a Queue of its
/// own in the web player.
fn play_on_spotify(
    player: &PlayerHandle,
    library: &Library,
    sink: &impl EventSink,
    track: &Track,
) -> Result<(), IpcError> {
    let kept = library.keep(track)?;
    player.play_list(sink, vec![kept], 0, Some(SourceKind::Spotify))
}

#[tauri::command]
pub fn toggle_play<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
) -> Result<(), IpcError> {
    if let Some((source, pending)) = player.toggle(&app)? {
        resolve_in_background(&app, pending, source);
    }
    Ok(())
}

/// Goes on with the current song from another of its sources.
#[tauri::command]
pub fn switch_source<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    source: SourceKind,
) -> Result<(), IpcError> {
    command(&player, &app, |p| p.switch_source(source))
}

#[tauri::command]
pub fn next_track<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
) -> Result<(), IpcError> {
    player.next(&app)
}

#[tauri::command]
pub fn previous_track<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
) -> Result<(), IpcError> {
    player.previous(&app)
}

#[tauri::command]
pub fn seek<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    position_ms: i64,
) -> Result<(), IpcError> {
    player.seek(&app, position_ms)
}

#[tauri::command]
pub fn seek_by<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    delta_ms: i64,
) -> Result<(), IpcError> {
    command(&player, &app, |p| Ok(p.seek_by(delta_ms)))
}

#[tauri::command]
pub async fn set_volume<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    library: State<'_, LibraryHandle>,
    volume: i64,
) -> Result<(), IpcError> {
    let (player, library) = (player.inner().clone(), library.inner().clone());
    blocking(move || {
        let library = library.library().ok().map(Arc::as_ref);
        player.change_volume_kept(&app, library, |p| p.set_volume(volume))
    })
    .await
}

#[tauri::command]
pub async fn change_volume<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    library: State<'_, LibraryHandle>,
    delta: i64,
) -> Result<(), IpcError> {
    let (player, library) = (player.inner().clone(), library.inner().clone());
    blocking(move || {
        let library = library.library().ok().map(Arc::as_ref);
        player.change_volume_kept(&app, library, |p| p.change_volume(delta))
    })
    .await
}

#[tauri::command]
pub async fn toggle_shuffle<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    library: State<'_, LibraryHandle>,
) -> Result<(), IpcError> {
    let (player, library) = (player.inner().clone(), library.inner().clone());
    blocking(move || {
        let library = library.library().ok().map(Arc::as_ref);
        player.change_modes(&app, library, AppPlayer::toggle_shuffle)
    })
    .await
}

/// Moves the repeat mode on: off, all, one.
#[tauri::command]
pub async fn cycle_repeat<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    library: State<'_, LibraryHandle>,
) -> Result<(), IpcError> {
    let (player, library) = (player.inner().clone(), library.inner().clone());
    blocking(move || {
        let library = library.library().ok().map(Arc::as_ref);
        player.change_modes(&app, library, AppPlayer::cycle_repeat)
    })
    .await
}

/// The visible window of the upcoming entries. Their rows come from the library,
/// so this waits on a blocking thread.
#[tauri::command]
pub async fn get_queue(
    player: State<'_, PlayerHandle>,
    offset: usize,
    limit: usize,
) -> Result<QueueSlice, IpcError> {
    let player = Arc::clone(&player.player);
    blocking(move || Ok(lock(&player).queue_slice(offset, limit))).await
}

/// The visible window of the entries played before the current one, the latest
/// first.
#[tauri::command]
pub async fn get_queue_history(
    player: State<'_, PlayerHandle>,
    offset: usize,
    limit: usize,
) -> Result<QueueSlice, IpcError> {
    let player = Arc::clone(&player.player);
    blocking(move || Ok(lock(&player).history_slice(offset, limit))).await
}

#[tauri::command]
pub fn move_queue_entry<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    key: u32,
    before: Option<u32>,
) -> Result<(), IpcError> {
    command(&player, &app, |p| p.move_queue_entry(key, before))
}

/// Adds a song to the Queue: one of the results on show, a catalog song, what
/// plays now or one the library holds. The song is kept in the library first,
/// so the Queue finds it by id, and nothing is asked of any service.
#[tauri::command]
pub async fn queue_track<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, SharedState>,
    player: State<'_, PlayerHandle>,
    library: State<'_, LibraryHandle>,
    track_id: Uuid,
    placement: Placement,
) -> Result<(), IpcError> {
    // The app's lock is released before the player's is taken.
    let (known, is_sample) = {
        let state = lock(&state);
        (
            state.known_track(track_id),
            state.catalog().track(track_id).is_some(),
        )
    };
    let current = player.current_track();
    let known = known.or_else(|| current.clone().filter(|track| track.id == track_id));
    let handle = library.inner().clone();
    let id = blocking(move || {
        if is_sample {
            return Ok(track_id);
        }
        let track = find_track(&handle, known, track_id)?;
        let library = handle.library()?;
        // A stand-alone song that plays now becomes the first entry.
        if let Some(current) = current {
            library.keep(&current)?;
        }
        Ok(library.keep(&track)?)
    })
    .await?;
    player.enqueue(&app, id, placement)
}

/// Plays an entry of the queue panel now: an upcoming one, with those before
/// it passed over, or a played one again.
#[tauri::command]
pub fn jump_to_queue_entry<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    key: u32,
) -> Result<(), IpcError> {
    command(&player, &app, |p| p.jump_to_entry(key))
}

#[tauri::command]
pub fn remove_queue_entry<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
    key: u32,
) -> Result<(), IpcError> {
    command(&player, &app, |p| p.remove_queue_entry(key).map(Some))
}

/// Drops the upcoming entries. The current song keeps playing.
#[tauri::command]
pub fn clear_queue<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, PlayerHandle>,
) -> Result<(), IpcError> {
    command(&player, &app, |p| Ok(p.clear_queue()))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::tests::RecordingSink;
    use super::*;
    use crate::audio::{
        FakeEngine, FakeTracks, NowPlaying, PlayerPosition, QueueItem, SimulatedEngine, Skipped,
        SystemClock,
    };
    use crate::catalog::{SourceKind, SourceTag};
    use crate::library::testing::{library_at, memory, reopen};

    /// A player that can play the catalog's samples.
    fn handle() -> PlayerHandle {
        let engine = SimulatedEngine::new(SystemClock::default());
        PlayerHandle::new(Arc::default(), Box::new(engine))
    }

    /// A player over an engine like libmpv: real audio only.
    fn real() -> (PlayerHandle, FakeEngine) {
        let engine = FakeEngine::default();
        let handle = PlayerHandle::new(Arc::default(), Box::new(engine.clone()));
        (handle, engine)
    }

    #[test]
    fn stopping_ends_the_event_thread_while_it_holds_the_player() {
        let (engine, events) = MpvEngine::silent().expect("libmpv-2.dll starts");
        let shutdown = engine.shutdown_handle();
        let handle = PlayerHandle::new(Arc::default(), Box::new(engine));
        let player = Arc::clone(&handle.player);
        let thread = listen(events, move |_| {
            let _ = lock(&player).state();
        })
        .unwrap();
        let audio = AudioThread::new(shutdown, thread);

        assert!(audio.stop(), "the event thread is still running");
        drop(handle);
    }

    fn play(handle: &PlayerHandle, sink: &RecordingSink) -> Result<(), IpcError> {
        command(handle, sink, |p| {
            p.play_collection("night-shift", 0).map(Some)
        })
    }

    #[test]
    fn a_command_announces_the_new_state_once() {
        let handle = handle();
        let sink = RecordingSink::default();

        play(&handle, &sink).unwrap();

        assert_eq!(*sink.states.borrow(), [lock(&handle.player).state()]);
        assert_eq!(sink.states.borrow()[0].revision, 1);
    }

    #[test]
    fn a_toggle_is_decided_and_done_under_one_lock() {
        let handle = handle();
        let sink = RecordingSink::default();
        play(&handle, &sink).unwrap();
        let mut held = false;

        handle
            .toggle_if(&sink, |status| {
                held = handle.player.try_lock().is_err();
                status == PlaybackStatus::Playing
            })
            .unwrap();

        assert!(held, "another change could slip in before the toggle");
        assert_eq!(handle.state().status, PlaybackStatus::Paused);
    }

    #[test]
    fn a_no_op_stays_quiet() {
        let handle = handle();
        let sink = RecordingSink::default();

        command(&handle, &sink, |p| Ok(p.toggle_play())).unwrap();

        assert!(sink.states.borrow().is_empty());
    }

    #[test]
    fn a_failed_command_stays_quiet() {
        let handle = handle();
        let sink = RecordingSink::default();

        let error = command(&handle, &sink, |p| p.play_collection("nope", 0).map(Some))
            .expect_err("there is no such collection");

        assert_eq!(
            serde_json::to_value(&error).unwrap(),
            json!("no playlist or album has the id “nope”")
        );
        assert!(sink.states.borrow().is_empty());
    }

    #[test]
    fn a_sample_track_is_refused_in_words_and_changes_nothing() {
        let (handle, _) = real();
        let sink = RecordingSink::default();

        let error = play(&handle, &sink).expect_err("samples have no audio");

        assert_eq!(
            serde_json::to_value(&error).unwrap(),
            json!("sample track, cannot be played")
        );
        assert!(sink.states.borrow().is_empty());
    }

    #[test]
    fn playing_a_list_announces_the_chosen_song_once_and_a_bad_start_stays_quiet() {
        let engine = FakeEngine::default();
        let handle = PlayerHandle::new(Arc::new(Catalog::empty()), Box::new(engine.clone()));
        lock(&handle.player).set_tracks(Box::new(FakeTracks::of(3)));
        let sink = RecordingSink::default();

        handle
            .play_list(&sink, FakeTracks::ids(3), 1, None)
            .unwrap();
        let refused = handle.play_list(&sink, FakeTracks::ids(3), 3, None);

        assert!(refused.is_err());
        let states = sink.states.borrow();
        assert_eq!(states.len(), 1);
        assert_eq!(states[0].current.as_ref().unwrap().track.title, "Track 2");
        assert_eq!((states[0].history, states[0].upcoming), (1, 1));
        assert_eq!(states[0].status, PlaybackStatus::Loading);
        assert!(engine.fake().loads.is_empty());
    }

    #[test]
    fn an_event_of_a_song_the_engine_let_go_of_is_dropped() {
        let (handle, _) = real();
        let sink = RecordingSink::default();
        handle.play_file(PathBuf::from(r"C:\music	one.wav"));

        relay_current(&handle.player, || false, EngineEvent::Failed, &sink).unwrap();

        assert!(sink.states.borrow().is_empty());
        assert_eq!(handle.state().status, PlaybackStatus::Loading);
    }

    #[test]
    fn a_library_song_goes_to_the_web_player_by_its_spotify_id_only() {
        let (library, _) = memory();
        let tracks = LibraryTracks {
            library: Arc::new(library),
            web_ready: Box::new(|| false),
            web_connected: Box::new(|| true),
        };
        let mut track = FakeTracks::track(1);
        assert_eq!(tracks.web_media(&track), None);

        track.sources.push(SourceRef {
            kind: SourceKind::Spotify,
            id: "not an id".to_owned(),
        });
        assert_eq!(tracks.web_media(&track), None);

        track.sources[1].id = "4uLU6hMCjMI75M1A2tKUQC".to_owned();
        let media = tracks.web_media(&track);
        assert_eq!(
            media,
            Some(Media::Spotify {
                track_id: "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
                title: track.title.clone(),
            })
        );
        assert!(!tracks.web_ready());
        assert!(tracks.web_connected());
    }

    #[test]
    fn a_spotify_hit_is_kept_and_plays_by_itself_in_the_web_player() {
        let library = Arc::new(memory().0);
        let engine = FakeEngine::default();
        let handle = PlayerHandle::with_tracks(
            Arc::new(Catalog::empty()),
            Box::new(engine.clone()),
            Box::new(LibraryTracks {
                library: Arc::clone(&library),
                web_ready: Box::new(|| true),
                web_connected: Box::new(|| true),
            }),
        );
        let sink = RecordingSink::default();
        let mut hit = FakeTracks::track(1);
        hit.sources = vec![SourceRef {
            kind: SourceKind::Spotify,
            id: "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
        }];

        play_on_spotify(&handle, &library, &sink, &hit).unwrap();

        assert_eq!(library.track(hit.id).unwrap(), Some(hit.clone()));
        let state = handle.state();
        assert_eq!((state.history, state.upcoming), (0, 0));
        assert_eq!(state.current.unwrap().track.title, hit.title);
        let loaded: Vec<Media> = engine.fake().loads.iter().map(|l| l.0.clone()).collect();
        assert_eq!(
            loaded,
            [Media::Spotify {
                track_id: "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
                title: hit.title,
            }]
        );
        assert_eq!(sink.states.borrow().len(), 1);
    }

    #[test]
    fn a_launch_file_is_loaded_and_the_engine_is_relayed() {
        let (handle, engine) = real();
        let sink = RecordingSink::default();

        handle.play_file(PathBuf::from(r"C:\music\tone.wav"));
        let state = lock(&handle.player).state();
        assert_eq!(state.status, PlaybackStatus::Loading);
        assert_eq!(state.current.unwrap().track.title, "tone");

        engine.fake().duration = std::time::Duration::from_secs(9);
        relay(&handle.player, EngineEvent::Loaded, &sink).unwrap();
        engine.fake().position = std::time::Duration::from_secs(2);
        relay(&handle.player, EngineEvent::Progress, &sink).unwrap();
        relay(&handle.player, EngineEvent::Progress, &sink).unwrap();
        relay(&handle.player, EngineEvent::Failed, &sink).unwrap();

        let statuses: Vec<PlaybackStatus> = sink.states.borrow().iter().map(|s| s.status).collect();
        assert_eq!(statuses, [PlaybackStatus::Playing, PlaybackStatus::Error]);
        assert_eq!(sink.positions.borrow().len(), 1);
    }

    /// Changes the modes as the two commands do.
    fn press(handle: &PlayerHandle, library: Option<&Library>, sink: &RecordingSink) {
        handle
            .change_modes(sink, library, AppPlayer::toggle_shuffle)
            .unwrap();
        for _ in 0..2 {
            handle
                .change_modes(sink, library, AppPlayer::cycle_repeat)
                .unwrap();
        }
    }

    #[test]
    fn shuffle_and_repeat_are_announced_and_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        let before = handle();
        let sink = RecordingSink::default();

        press(&before, Some(&library), &sink);

        let announced: Vec<_> = sink
            .states
            .borrow()
            .iter()
            .map(|s| (s.shuffle, s.repeat))
            .collect();
        assert_eq!(
            announced,
            [
                (true, Repeat::Off),
                (true, Repeat::All),
                (true, Repeat::One)
            ]
        );
        drop(library);

        let after = handle();
        after.restore_modes(&reopen(&path));

        let state = lock(&after.player).state();
        assert_eq!((state.shuffle, state.repeat), (true, Repeat::One));
    }

    #[test]
    fn modes_go_back_off_for_the_next_launch_too() {
        let (library, _) = memory();
        let handle_before = handle();
        let sink = RecordingSink::default();
        press(&handle_before, Some(&library), &sink);
        handle_before
            .change_modes(&sink, Some(&library), AppPlayer::toggle_shuffle)
            .unwrap();
        handle_before
            .change_modes(&sink, Some(&library), AppPlayer::cycle_repeat)
            .unwrap();

        let after = handle();
        after.restore_modes(&library);

        assert_eq!(lock(&after.player).modes(), (false, Repeat::Off));
        assert_eq!(library.setting("shuffle").unwrap().as_deref(), Some("off"));
        assert_eq!(library.setting("repeat").unwrap().as_deref(), Some("off"));
    }

    #[test]
    fn a_new_or_unreadable_setting_leaves_the_mode_off() {
        let (library, _) = memory();
        let fresh = handle();
        fresh.restore_modes(&library);
        assert_eq!(lock(&fresh.player).modes(), (false, Repeat::Off));

        library.set_setting("shuffle", "maybe").unwrap();
        library.set_setting("repeat", "twice").unwrap();
        fresh.restore_modes(&library);

        assert_eq!(lock(&fresh.player).modes(), (false, Repeat::Off));
        assert_eq!(lock(&fresh.player).state().revision, 0);
    }

    #[test]
    fn the_volume_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        let before = handle();
        let sink = RecordingSink::default();

        before
            .change_volume_kept(&sink, Some(&library), |p| p.set_volume(35))
            .unwrap();
        before
            .change_volume_kept(&sink, Some(&library), |p| p.change_volume(-5))
            .unwrap();
        drop(library);

        let after = handle();
        after.restore_volume(&reopen(&path));

        assert_eq!(lock(&after.player).state().volume, 30);
    }

    #[test]
    fn a_missing_or_invalid_volume_falls_back_to_80() {
        let (library, _) = memory();
        let fresh = handle();
        fresh.restore_volume(&library);
        assert_eq!(lock(&fresh.player).state().volume, 80);

        for bad in ["loud", "-3", "101", "", "35.5"] {
            library.set_setting("volume", bad).unwrap();
            fresh.restore_volume(&library);
            assert_eq!(lock(&fresh.player).state().volume, 80, "{bad:?}");
        }
        assert_eq!(lock(&fresh.player).state().revision, 0);
    }

    #[test]
    fn a_restored_volume_reaches_the_engine() {
        let (library, _) = memory();
        library.set_setting("volume", "0").unwrap();
        let (handle, engine) = real();
        handle.restore_volume(&library);
        assert_eq!(lock(&handle.player).state().volume, 0);
        assert_eq!(engine.fake().volume, 0);
    }

    #[test]
    fn without_a_library_the_modes_still_change() {
        let handle = handle();
        let sink = RecordingSink::default();

        press(&handle, None, &sink);

        assert_eq!(lock(&handle.player).modes(), (true, Repeat::One));
        assert_eq!(sink.states.borrow().len(), 3);
    }

    #[test]
    fn engine_events_go_out_as_changes_or_positions() {
        let handle = handle();
        let sink = RecordingSink::default();
        let state = lock(&handle.player).state();
        let position = PlayerPosition {
            revision: 2,
            position_ms: 3_000,
        };

        announce(&PlayerEvent::Changed(state.clone()), &sink).unwrap();
        announce(&PlayerEvent::Position(position), &sink).unwrap();

        assert_eq!(*sink.states.borrow(), [state]);
        assert_eq!(*sink.positions.borrow(), [position]);
    }

    #[test]
    fn player_payloads_serialize_for_the_ui() {
        let track = TrackRow {
            id: Uuid::from_u128(7),
            title: "Harbor Lights".to_owned(),
            artists: vec!["Mira Sol".to_owned()],
            album: None,
            duration_ms: 201_000,
            has_art: true,
            unmatched: false,
            unplayable: None,
            sources: vec![SourceTag {
                source: SourceKind::YouTube,
                badge: "YT",
            }],
        };
        let wire_track = serde_json::to_value(&track).unwrap();
        let state = PlayerState {
            revision: 4,
            status: PlaybackStatus::Playing,
            current: Some(NowPlaying {
                key: 2,
                track: track.clone(),
                autoplay: false,
                alone: false,
            }),
            service: Some(SourceKind::Spotify),
            position_ms: 1_000,
            duration_ms: 201_000,
            volume: 80,
            can_next: true,
            can_previous: true,
            upcoming: 5,
            history: 2,
            queue_revision: 3,
            shuffle: true,
            repeat: Repeat::One,
            error: None,
            skipped: Some(Box::new(Skipped {
                key: 1,
                message: "Lumen skipped “Harbor Lights”.".to_owned(),
            })),
        };

        assert_eq!(
            serde_json::to_value(&state).unwrap(),
            json!({
                "revision": 4,
                "status": "playing",
                "current": { "key": 2, "track": wire_track, "autoplay": false, "alone": false },
                "service": "spotify",
                "positionMs": 1_000,
                "durationMs": 201_000,
                "volume": 80,
                "canNext": true,
                "canPrevious": true,
                "upcoming": 5,
                "history": 2,
                "queueRevision": 3,
                "shuffle": true,
                "repeat": "one",
                "error": null,
                "skipped": { "key": 1, "message": "Lumen skipped “Harbor Lights”." }
            })
        );
        assert_eq!(
            serde_json::to_value(PlayerPosition {
                revision: 4,
                position_ms: 2_000
            })
            .unwrap(),
            json!({ "revision": 4, "positionMs": 2_000 })
        );
        let slice = QueueSlice {
            queue_revision: 3,
            offset: 0,
            total: 5,
            items: vec![QueueItem {
                key: 8,
                track,
                autoplay: true,
            }],
        };
        assert_eq!(
            serde_json::to_value(&slice).unwrap(),
            json!({
                "queueRevision": 3,
                "offset": 0,
                "total": 5,
                "items": [{ "key": 8, "track": wire_track, "autoplay": true }]
            })
        );
        for (status, wire) in [
            (PlaybackStatus::Idle, "idle"),
            (PlaybackStatus::Loading, "loading"),
            (PlaybackStatus::Paused, "paused"),
            (PlaybackStatus::Reconnecting, "reconnecting"),
            (PlaybackStatus::Ended, "ended"),
            (PlaybackStatus::Error, "error"),
        ] {
            assert_eq!(serde_json::to_value(status).unwrap(), json!(wire));
        }
    }
}
