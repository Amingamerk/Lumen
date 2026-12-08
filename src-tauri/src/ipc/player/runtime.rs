use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager, Runtime};
use tokio::sync::Notify;
use tokio::time::{self, Instant as TokioInstant, MissedTickBehavior};

use super::super::account::AccountHandle;
use super::super::playback::AppResolver;
use super::super::soundcloud::SoundCloudHandle;
use super::super::{EventSink, IpcError, SharedState, lock, radio, recovery, spotify_player};
use super::AppPlayer;
use super::handle::{LibraryTracks, PlayerHandle};
use crate::audio::{EngineEvent, MpvEngine, MpvEvents, MpvShutdown, PlayerEvent, RoutingEngine};
use crate::library::Library;
use crate::recs::{LibraryRecommender, NoPicks, Recommender};

/// How long [`AudioThread::stop`] waits for mpv to shut down.
const STOP_PATIENCE: Duration = Duration::from_secs(2);
/// Refresh the saved playback position infrequently while a song is playing.
const QUEUE_SAVE_INTERVAL: Duration = Duration::from_secs(20);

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
            tracing::warn!("autoplay is off: {error}");
            Box::new(NoPicks)
        }
    }
}

fn queue_revision_changed(previous: &mut Option<u64>, revision: u64) -> bool {
    if *previous == Some(revision) {
        return false;
    }
    *previous = Some(revision);
    true
}

/// Saves queue edits promptly and the current position only at a calm interval.
async fn save_queue_in_background<R: Runtime>(
    app: AppHandle<R>,
    player: PlayerHandle,
    wake: Arc<Notify>,
) {
    let (revision, _, _) = player.saved_queue_snapshot();
    let mut last_revision = Some(revision);
    let mut interval = time::interval_at(
        TokioInstant::now() + QUEUE_SAVE_INTERVAL,
        QUEUE_SAVE_INTERVAL,
    );
    interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = wake.notified() => {
                let (revision, _, saved) = player.saved_queue_snapshot();
                if queue_revision_changed(&mut last_revision, revision) {
                    super::super::library::save_queue(&app, saved);
                }
            }
            _ = interval.tick() => {
                let (_, playing, saved) = player.saved_queue_snapshot();
                if playing {
                    super::super::library::save_queue(&app, saved);
                }
            }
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
    let library = super::super::library::open_shared(app);
    let handle = PlayerHandle::with_recommender(
        catalog,
        Box::new(RoutingEngine::new(mpv, web)),
        recommender(library.as_ref()),
    );
    if let Some(writer) = super::super::library::play_log(app) {
        handle.log_to(Box::new(writer));
    }
    let refill_library = library.clone();
    let mut restored = None;
    if let Some(library) = library {
        handle.restore_modes(&library);
        handle.restore_volume(&library);
        let sink = app.clone();
        let account = app.clone();
        let switch = app.clone();
        let tracks = LibraryTracks::new(
            Arc::clone(&library),
            Box::new(move || spotify_player::ready(&sink)),
            Box::new(move || spotify_player::connected(&account)),
        )
        .with_web_off(Box::new(move || spotify_player::switched_off(&switch)));
        lock(&handle.player).set_tracks(Box::new(tracks));
        match library.saved_queue() {
            Ok(Some(saved)) => restored = handle.restore_queue(saved),
            Ok(None) => {}
            Err(error) => tracing::warn!("could not restore the saved queue: {error}"),
        }
    }
    if let Some(path) = file {
        handle.play_file(path);
    }
    let player = Arc::clone(&handle.player);
    let wake = Arc::new(Notify::new());
    let changed = Arc::clone(&wake);
    let refill = Arc::new(Notify::new());
    let queued = Arc::clone(&refill);
    let queue_wake = Arc::new(Notify::new());
    let queue_changed = Arc::clone(&queue_wake);
    lock(&player).on_change(move || {
        changed.notify_one();
        queued.notify_one();
        queue_changed.notify_one();
    });
    if let Some(library) = refill_library {
        radio::refill_after(app, handle.clone(), library, refill);
    }
    app.manage(handle.clone());
    if let Some(state) = restored {
        app.player_changed(&state)?;
    }
    tauri::async_runtime::spawn(recovery::watch(
        app.clone(),
        Arc::clone(&player),
        Arc::clone(app.state::<AccountHandle>().youtube()),
        Arc::clone(app.state::<SoundCloudHandle>().service()),
        Arc::clone(app.state::<Arc<AppResolver>>().inner()),
        wake,
    ));
    tauri::async_runtime::spawn(save_queue_in_background(app.clone(), handle, queue_wake));
    let by_event = (Arc::clone(&player), app.clone());
    let by_panic = (Arc::clone(&player), app.clone());
    let thread = listen(
        events,
        move |event| guarded(&by_event.0, || true, event, &by_event.1),
        move |_| {
            // A panic inside the guard itself: the hook has logged it, and the
            // player was already failed over, so the notice has been said.
            let _ = report_playback_failure(&by_panic.0, &by_panic.1);
        },
    )?;
    app.manage(AudioThread::new(shutdown, thread));
    let player = Arc::clone(&app.state::<PlayerHandle>().player);
    let sink = app.clone();
    spotify_player::run(app, driving, move |web, generation, event| {
        // The driver is a loop of its own: a panic between the engine and the
        // window is the hook's to log, and is not replayed.
        guarded(&player, || web.is_current(generation), event, &sink);
    });
    Ok(())
}

/// Ends playback before the app exits, so mpv shuts down cleanly.
pub fn stop<R: Runtime>(app: &AppHandle<R>) {
    if let Some(handle) = app.try_state::<PlayerHandle>() {
        let (_, _, saved) = handle.saved_queue_snapshot();
        super::super::library::save_queue(app, saved);
    }
    if let Some(audio) = app.try_state::<AudioThread>() {
        audio.stop();
    }
    // The song that plays now ends with the app, and the history says so.
    if let Some(handle) = app.try_state::<PlayerHandle>() {
        lock(&handle.player).shutdown();
    }
}

/// What the UI is told when a panic has stopped playback: said once, through
/// the player's own state, and the next play starts again. The recovery watch
/// says it the same way when a step of its own panics.
pub(in crate::ipc) const PANIC_NOTICE: &str = "Playback stopped after an error";

/// Hands each event mpv reports to `heard`, on a thread of its own, until mpv
/// shuts down. A panic in a handler ends only that event: the hook has logged
/// it, `caught` is told, and the listener carries on.
fn listen(
    mut events: MpvEvents,
    mut heard: impl FnMut(EngineEvent) + Send + 'static,
    mut caught: impl FnMut(Box<dyn std::any::Any + Send>) + Send + 'static,
) -> std::io::Result<JoinHandle<()>> {
    thread::Builder::new()
        .name("mpv-events".to_owned())
        .spawn(move || {
            while let Some(event) = events.wait() {
                // A panic ends only this event, so playback does not stop
                // with it.
                if let Err(panic) =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| heard(event)))
                {
                    caught(panic);
                }
            }
        })
}

/// Hands one event to the player, unless `current` says that it is of a song
/// the engine has let go of. A panic between the engine and the window is the
/// hook's to log, and is not replayed: the player goes on as failed, and the
/// UI hears of it once. An emit that fails means the window is gone: nobody
/// is left to tell.
fn guarded(
    player: &Mutex<AppPlayer>,
    current: impl FnOnce() -> bool,
    event: EngineEvent,
    sink: &impl EventSink,
) {
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        relay_current(player, current, event, sink)
    }))
    .is_err();
    if panicked {
        // A failure here stops nothing more, and is said once: the hook has
        // logged it.
        let _ = report_playback_failure(player, sink);
    }
}

/// Puts the player in its failed state, so the next play starts it again, and
/// tells the UI of it once. A panic here ends the report, never the listener
/// it is said from; a player already failed over by a half-done report is
/// left alone.
pub(in crate::ipc) fn report_playback_failure(
    player: &Mutex<AppPlayer>,
    sink: &impl EventSink,
) -> Result<(), IpcError> {
    let reported = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let changed = {
            let mut player = lock(player);
            if player.state().error.as_deref() == Some(PANIC_NOTICE) {
                return Ok(());
            }
            player.record_playback_failure(PANIC_NOTICE)
        };
        sink.player_changed(&changed)
    }));
    reported.unwrap_or(Ok(()))
}

/// Gives the player what the engine heard, and tells the UI what came of it,
/// unless `current` says that the event is of a song the engine has let go
/// of. It is asked under the player's lock, so no load comes between.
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

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::path::PathBuf;

    use super::super::super::tests::RecordingSink;
    use super::*;
    use crate::audio::{
        FakeEngine, PlaybackStatus, PlayerEvent, PlayerPosition, PlayerState, SimulatedEngine,
        SystemClock,
    };
    use crate::catalog::SearchView;
    use crate::state::NavigationState;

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
    fn queue_persistence_ignores_non_queue_player_changes() {
        let mut last_revision = Some(4);

        assert!(!queue_revision_changed(&mut last_revision, 4));
        assert!(queue_revision_changed(&mut last_revision, 5));
        assert!(!queue_revision_changed(&mut last_revision, 5));
    }

    #[test]
    fn stopping_ends_the_event_thread_while_it_holds_the_player() {
        let (engine, events) = MpvEngine::silent().expect("libmpv-2.dll starts");
        let shutdown = engine.shutdown_handle();
        let handle = PlayerHandle::new(Arc::default(), Box::new(engine));
        let player = Arc::clone(&handle.player);
        let thread = listen(
            events,
            move |_| {
                let _ = lock(&player).state();
            },
            |_| {},
        )
        .unwrap();
        let audio = AudioThread::new(shutdown, thread);

        assert!(audio.stop(), "the event thread is still running");
        drop(handle);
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
    fn a_launch_file_is_loaded_and_the_engine_is_relayed() {
        let (handle, engine) = real();
        let sink = RecordingSink::default();

        handle.play_file(PathBuf::from(r"C:\music\tone.wav"));
        let state = lock(&handle.player).state();
        assert_eq!(state.status, PlaybackStatus::Loading);
        assert_eq!(state.current.unwrap().track.title, "tone");

        engine.fake().duration = std::time::Duration::from_secs(9);
        relay_current(&handle.player, || true, EngineEvent::Loaded, &sink).unwrap();
        engine.fake().position = std::time::Duration::from_secs(2);
        relay_current(&handle.player, || true, EngineEvent::Progress, &sink).unwrap();
        relay_current(&handle.player, || true, EngineEvent::Progress, &sink).unwrap();
        relay_current(&handle.player, || true, EngineEvent::Failed, &sink).unwrap();

        let statuses: Vec<PlaybackStatus> = sink.states.borrow().iter().map(|s| s.status).collect();
        assert_eq!(statuses, [PlaybackStatus::Playing, PlaybackStatus::Error]);
        assert_eq!(sink.positions.borrow().len(), 1);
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

        announce(&PlayerEvent::Changed(Box::new(state.clone())), &sink).unwrap();
        announce(&PlayerEvent::Position(position), &sink).unwrap();

        assert_eq!(*sink.states.borrow(), [state]);
        assert_eq!(*sink.positions.borrow(), [position]);
    }

    /// Says what the window says, but panics the first `panics_left` times:
    /// what a window that has died does.
    #[derive(Default)]
    struct FlakySink {
        inner: RecordingSink,
        panics_left: Cell<usize>,
    }

    impl EventSink for FlakySink {
        fn player_changed(&self, state: &PlayerState) -> Result<(), IpcError> {
            if self.panics_left.get() > 0 {
                self.panics_left.set(self.panics_left.get() - 1);
                panic!("the window fell over");
            }
            self.inner.player_changed(state)
        }

        fn player_position(&self, position: &PlayerPosition) -> Result<(), IpcError> {
            self.inner.player_position(position)
        }

        fn navigation_changed(&self, navigation: &NavigationState) -> Result<(), IpcError> {
            self.inner.navigation_changed(navigation)
        }

        fn search_changed(&self, view: &SearchView) -> Result<(), IpcError> {
            self.inner.search_changed(view)
        }

        fn likes_changed(
            &self,
            change: &crate::ipc::library::LikesChanged,
        ) -> Result<(), IpcError> {
            self.inner.likes_changed(change)
        }

        fn history_changed(
            &self,
            change: &crate::ipc::library::HistoryChanged,
        ) -> Result<(), IpcError> {
            self.inner.history_changed(change)
        }

        fn playlists_changed(
            &self,
            change: &crate::ipc::playlists::PlaylistsChanged,
        ) -> Result<(), IpcError> {
            self.inner.playlists_changed(change)
        }
    }

    #[test]
    fn a_panicking_handler_is_caught_and_reported_once() {
        let (handle, engine) = real();
        let sink = FlakySink {
            panics_left: Cell::new(1),
            ..Default::default()
        };
        handle.play_file(PathBuf::from(r"C:\music\tone.wav"));
        assert_eq!(handle.state().status, PlaybackStatus::Loading);

        guarded(&handle.player, || true, EngineEvent::Loaded, &sink);

        let said = sink.inner.states.borrow();
        assert_eq!(said.len(), 1, "the notice is said once: {said:?}");
        assert_eq!(said[0].status, PlaybackStatus::Error);
        assert_eq!(said[0].error.as_deref(), Some(PANIC_NOTICE));
        drop(said);
        assert_eq!(handle.state().status, PlaybackStatus::Error);
        assert_eq!(engine.fake().stops, 1);
    }

    #[test]
    fn after_a_forced_panic_the_next_play_works() {
        let (handle, engine) = real();
        let sink = FlakySink {
            panics_left: Cell::new(1),
            ..Default::default()
        };
        handle.play_file(PathBuf::from(r"C:\music\tone.wav"));
        guarded(&handle.player, || true, EngineEvent::Loaded, &sink);
        assert_eq!(handle.state().status, PlaybackStatus::Error);

        handle.toggle(&sink).unwrap();

        assert_eq!(engine.fake().loads.len(), 2);
        assert!(engine.fake().playing);
        assert_eq!(handle.state().status, PlaybackStatus::Loading);
    }

    #[test]
    fn a_playback_failure_report_survives_a_panicking_emit() {
        let (handle, _) = real();
        // Panics on every emit, as the window that was lost does.
        let sink = FlakySink {
            panics_left: Cell::new(usize::MAX),
            ..Default::default()
        };
        handle.play_file(PathBuf::from(r"C:\music\tone.wav"));

        // What the listener does with a guard that has panicked: catch it,
        // and report the failure — without an emit that panics.
        let escaped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            guarded(&handle.player, || true, EngineEvent::Loaded, &sink);
        }));
        if escaped.is_err() {
            let _ = report_playback_failure(&handle.player, &sink);
        }

        assert_eq!(handle.state().status, PlaybackStatus::Error);
        assert_eq!(handle.state().error.as_deref(), Some(PANIC_NOTICE));
        assert!(
            sink.inner.states.borrow().is_empty(),
            "no emit survived the lost window"
        );
    }

    #[test]
    fn a_playback_failure_is_reported_once_even_when_the_report_runs_twice() {
        let (handle, _) = real();
        let sink = RecordingSink::default();
        handle.play_file(PathBuf::from(r"C:\music\tone.wav"));

        report_playback_failure(&handle.player, &sink).unwrap();
        // What the listener's caught does when the first report panicked
        // halfway: the player was failed over already.
        report_playback_failure(&handle.player, &sink).unwrap();

        let said = sink.states.borrow();
        assert_eq!(said.len(), 1, "the notice is said once: {said:?}");
        drop(said);
        assert_eq!(handle.state().error.as_deref(), Some(PANIC_NOTICE));
    }

    #[test]
    fn an_event_of_a_lost_song_is_dropped_without_a_report() {
        let (handle, _) = real();
        // Panics on the first emit, as the web player that is gone does.
        let sink = FlakySink {
            panics_left: Cell::new(1),
            ..Default::default()
        };
        handle.play_file(PathBuf::from(r"C:\music\tone.wav"));
        let state = lock(&handle.player).state();
        assert_eq!(state.status, PlaybackStatus::Loading);

        // The song the event is of is no longer the one the engine holds.
        guarded(&handle.player, || false, EngineEvent::Failed, &sink);

        assert_eq!(sink.panics_left.get(), 1, "nothing was emitted");
        assert!(sink.inner.states.borrow().is_empty());
        assert_eq!(handle.state().status, PlaybackStatus::Loading);
    }
}
