use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager, Runtime};
use tokio::sync::Notify;
use tokio::time::{self, Instant as TokioInstant, MissedTickBehavior};

use super::super::account::AccountHandle;
use super::super::library::LibraryHandle;
use super::super::matching;
use super::super::playback::AppResolver;
use super::super::soundcloud::SoundCloudHandle;
use super::super::{EventSink, IpcError, lock, radio, recovery, spotify_player};
use super::AppPlayer;
use super::handle::{LibraryTracks, PlayerHandle};
use crate::audio::{
    AHEAD_DELAY, EngineEvent, Heard, MpvEngine, MpvEvents, MpvShutdown, PlayerEvent, RoutingEngine,
};
use crate::guard;
use crate::library::{Library, QueueSnapshot};
use crate::recs::{LibraryRecommender, NoPicks, Recommender, SharedCopy};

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
fn recommender(library: Option<&Arc<Library>>, copy: SharedCopy) -> Box<dyn Recommender> {
    let Some(library) = library else {
        return Box::new(NoPicks);
    };
    match LibraryRecommender::start(Arc::clone(library), copy) {
        Ok(recommender) => Box::new(recommender),
        Err(error) => {
            tracing::warn!("autoplay is off: {error}");
            Box::new(NoPicks)
        }
    }
}

/// Saves queue edits promptly and the current position only at a calm interval.
async fn save_queue_in_background(
    player: PlayerHandle,
    wake: Arc<Notify>,
    save: impl Fn(Option<QueueSnapshot>),
) {
    // Outside the runs: what a run panicked over is saved by the next one.
    let last_revision = Mutex::new(player.with(|p| p.queue_revision()));
    guard::supervised("saving the queue", || {
        save_queue_changes(&player, &wake, &save, &last_revision)
    })
    .await;
}

async fn save_queue_changes(
    player: &PlayerHandle,
    wake: &Notify,
    save: &impl Fn(Option<QueueSnapshot>),
    last_revision: &Mutex<u64>,
) {
    let mut interval = time::interval_at(
        TokioInstant::now() + QUEUE_SAVE_INTERVAL,
        QUEUE_SAVE_INTERVAL,
    );
    interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            _ = wake.notified() => {
                let last = *lock(last_revision);
                let changed = player.saved_queue_snapshot_if(|revision, _| revision != last);
                if let Some((revision, saved)) = changed {
                    save(saved);
                    *lock(last_revision) = revision;
                }
            }
            _ = interval.tick() => {
                if let Some((_, saved)) = player.saved_queue_snapshot_if(|_, playing| playing) {
                    save(saved);
                }
            }
        }
    }
}

/// Sets the player up over libmpv, plays `file` if the launch asked for one,
/// and starts listening to mpv.
pub fn start<R: Runtime>(app: &AppHandle<R>, file: Option<PathBuf>) -> anyhow::Result<()> {
    let (mpv, events) = MpvEngine::new()?;
    let shutdown = mpv.shutdown_handle();
    // Spotify songs go to Spotify's web player, everything else to libmpv.
    let (web, driving) = spotify_player::engine(app);
    let library = super::super::library::open_shared(app);
    let copy = app
        .try_state::<LibraryHandle>()
        .map(|handle| handle.copy().clone())
        .unwrap_or_default();
    let handle = PlayerHandle::with_recommender(
        Box::new(RoutingEngine::new(mpv, web)),
        recommender(library.as_ref(), copy),
    );
    if let Some(writer) = super::super::library::play_log(app) {
        handle.log_to(Box::new(writer));
    }
    let refill_library = library.clone();
    let mut restored = None;
    if let Some(library) = library {
        handle.restore_modes(&library);
        handle.restore_volume(&library);
        super::super::audio_settings::start(app, Some(&library), &handle);
        let sink = app.clone();
        let account = app.clone();
        let switch = app.clone();
        let tracks = LibraryTracks::new(
            Arc::clone(&library),
            Box::new(move || spotify_player::ready(&sink)),
            Box::new(move || spotify_player::connected(&account)),
        )
        .with_web_off(Box::new(move || spotify_player::switched_off(&switch)));
        let matcher = app.clone();
        let tracks = tracks.with_match_first(Box::new(move |coming| {
            matching::match_first(&matcher, coming);
        }));
        lock(&handle.player).set_tracks(Box::new(tracks));
        match library.saved_queue() {
            Ok(Some(saved)) => restored = handle.restore_queue(saved),
            Ok(None) => {}
            Err(error) => tracing::warn!("could not restore the saved queue: {error}"),
        }
    } else {
        super::super::audio_settings::start(app, None, &handle);
    }
    super::super::sleep_timer::start(app);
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
    // Songs skipped in quick succession cost no resolve.
    lock(&player).set_ahead_delay(AHEAD_DELAY);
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
    let saver = app.clone();
    tauri::async_runtime::spawn(save_queue_in_background(handle, queue_wake, move |saved| {
        super::super::library::save_queue(&saver, saved);
    }));
    let by_event = (Arc::clone(&player), app.clone());
    let by_panic = (Arc::clone(&player), app.clone());
    let thread = listen(
        events,
        move |event| deliver(&by_event.0, event, &by_event.1),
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
    super::super::sleep_timer::stop(app);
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
    mut heard: impl FnMut(Heard) + Send + 'static,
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

/// Hands an event of mpv's to the player, unless mpv has let go of the media
/// it is about.
fn deliver(player: &Mutex<AppPlayer>, heard: Heard, sink: &impl EventSink) {
    let event = heard.event;
    guarded(player, move || heard.is_current(), event, sink);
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
    let (heard, sleep_ended) = {
        let mut player = lock(player);
        let heard = current().then(|| player.on_engine_event(event)).flatten();
        let sleep_ended = player.take_sleep_ended();
        (heard, sleep_ended)
    };
    // The timer is told even when the announcement fails, else it stays set.
    let announced = match heard {
        Some(heard) => announce(&heard, sink),
        None => Ok(()),
    };
    if sleep_ended {
        sink.sleep_timer_ended();
    }
    announced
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
    use crate::audio::{FakeEngine, PlaybackStatus, PlayerEvent, PlayerPosition, PlayerState};
    use crate::audio::{Heard, Media, RoutingEngine};
    use crate::catalog::{SearchView, TrackRow};
    use crate::state::NavigationState;
    use libmpv2::events::Event;
    use libmpv2::mpv_end_file_reason;

    /// A player over an engine like libmpv: real audio only.
    fn real() -> (PlayerHandle, FakeEngine) {
        let engine = FakeEngine::default();
        let handle = PlayerHandle::new(Box::new(engine.clone()));
        (handle, engine)
    }
    #[tokio::test(start_paused = true)]
    async fn the_queue_is_copied_out_only_when_there_is_something_to_save() {
        let handle = PlayerHandle::with_tracks(
            Box::new(FakeEngine::default()),
            Box::new(crate::audio::FakeTracks::of(3)),
        );
        lock(&handle.player)
            .play_list(crate::audio::FakeTracks::ids(3), 0)
            .unwrap();
        let wake = Arc::new(Notify::new());
        let saves = Cell::new(0);
        let saving = save_queue_in_background(handle.clone(), Arc::clone(&wake), |_| {
            saves.set(saves.get() + 1);
        });
        let taken = || crate::audio::SNAPSHOTS.with(Cell::get);
        let script = async {
            tokio::time::sleep(Duration::from_millis(10)).await;
            let before = taken();
            // Changes that are not the Queue's, and ticks while nothing plays.
            for _ in 0..5 {
                wake.notify_one();
                tokio::time::sleep(QUEUE_SAVE_INTERVAL).await;
            }
            assert_eq!((taken() - before, saves.get()), (0, 0));

            lock(&handle.player)
                .enqueue(uuid::Uuid::from_u128(2), crate::audio::Placement::Last)
                .unwrap();
            wake.notify_one();
            tokio::time::sleep(Duration::from_millis(10)).await;
            assert_eq!((taken() - before, saves.get()), (1, 1));
        };
        tokio::select! {
            () = saving => panic!("the saving ended"),
            () = script => {}
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_save_that_panics_does_not_end_the_saving() {
        let handle = PlayerHandle::with_tracks(
            Box::new(FakeEngine::default()),
            Box::new(crate::audio::FakeTracks::of(3)),
        );
        let wake = Arc::new(Notify::new());
        let calls = Cell::new(0);
        let saving = save_queue_in_background(handle.clone(), Arc::clone(&wake), |saved| {
            calls.set(calls.get() + 1);
            assert!(calls.get() > 1, "the first save falls over");
            assert!(saved.is_some());
        });
        let script = async {
            tokio::time::sleep(Duration::from_millis(10)).await;
            lock(&handle.player)
                .play_list(crate::audio::FakeTracks::ids(3), 0)
                .unwrap();
            wake.notify_one();
            tokio::time::sleep(Duration::from_secs(5)).await;
            assert_eq!(calls.get(), 1);
            wake.notify_one();
            tokio::time::sleep(Duration::from_secs(5)).await;
            assert_eq!(calls.get(), 2, "the queue is saved after the panic");
        };
        tokio::select! {
            () = saving => panic!("the saving ended"),
            () = script => {}
        }
    }

    #[test]
    fn stopping_ends_the_event_thread_while_it_holds_the_player() {
        let (engine, events) = MpvEngine::silent().expect("libmpv-2.dll starts");
        let shutdown = engine.shutdown_handle();
        let handle = PlayerHandle::new(Box::new(engine));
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
    /// A window that cannot be reached, which counts the sleep timer's end.
    #[derive(Default)]
    struct DeafSink {
        sleeps: Cell<usize>,
    }

    impl EventSink for DeafSink {
        fn navigation_changed(&self, _: &NavigationState) -> Result<(), IpcError> {
            Ok(())
        }
        fn player_changed(&self, _: &PlayerState) -> Result<(), IpcError> {
            Err(IpcError::SleepTimer("window gone".to_owned()))
        }
        fn player_position(&self, _: &PlayerPosition) -> Result<(), IpcError> {
            Ok(())
        }
        fn search_changed(&self, _: &SearchView) -> Result<(), IpcError> {
            Ok(())
        }
        fn likes_changed(&self, _: &crate::ipc::library::LikesChanged) -> Result<(), IpcError> {
            Ok(())
        }
        fn history_changed(&self, _: &crate::ipc::library::HistoryChanged) -> Result<(), IpcError> {
            Ok(())
        }
        fn playlists_changed(
            &self,
            _: &crate::ipc::playlists::PlaylistsChanged,
        ) -> Result<(), IpcError> {
            Ok(())
        }
        fn sleep_timer_ended(&self) {
            self.sleeps.set(self.sleeps.get() + 1);
        }
    }

    #[test]
    fn the_sleep_timer_ends_even_when_the_announcement_fails() {
        let (handle, _) = real();
        handle.play_file(PathBuf::from(r"C:\music\tone.wav"));
        lock(&handle.player).set_stop_after_track(true);
        let sink = DeafSink::default();

        let result = relay_current(&handle.player, || true, EngineEvent::Ended, &sink);

        assert!(result.is_err());
        assert_eq!(sink.sleeps.get(), 1);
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
    /// An mpv engine beside a stand-in web player, and a way to have mpv say
    /// that the file it holds has come to its end.
    fn routed() -> (PlayerHandle, MpvEvents, tempfile::TempDir) {
        let (mpv, events) = MpvEngine::silent().expect("libmpv-2.dll starts");
        let engine = RoutingEngine::new(mpv, FakeEngine::default());
        let handle = PlayerHandle::new(Box::new(engine));
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("one.wav"), b"").unwrap();
        std::fs::write(dir.path().join("two.wav"), b"").unwrap();
        handle.play_file(dir.path().join("one.wav"));
        (handle, events, dir)
    }

    fn end_of_file(events: &MpvEvents) -> Heard {
        assert!(events.hear(Ok(Event::StartFile)).is_none());
        events
            .hear(Ok(Event::EndFile(mpv_end_file_reason::Eof)))
            .expect("an end is reported")
    }

    #[test]
    fn an_mpv_end_heard_before_a_switch_to_the_web_player_is_dropped() {
        let (handle, events, _dir) = routed();
        let sink = RecordingSink::default();
        let heard = end_of_file(&events);
        assert!(heard.is_current());

        let spotify = Media::Spotify {
            track_id: "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
            title: "Song".to_owned(),
        };
        let before =
            lock(&handle.player).play_media(spotify, TrackRow::untagged("Song".to_owned()));
        deliver(&handle.player, heard, &sink);

        assert!(sink.states.borrow().is_empty());
        assert_eq!(handle.state(), before);
    }

    #[test]
    fn an_mpv_end_heard_before_another_file_is_loaded_is_dropped() {
        let (handle, events, dir) = routed();
        let sink = RecordingSink::default();
        let heard = end_of_file(&events);

        handle.play_file(dir.path().join("two.wav"));
        deliver(&handle.player, heard, &sink);

        assert!(sink.states.borrow().is_empty());
        assert_eq!(handle.state().status, PlaybackStatus::Loading);
    }

    #[test]
    fn an_mpv_end_of_the_file_still_loaded_is_delivered() {
        let (handle, events, _dir) = routed();
        let sink = RecordingSink::default();

        deliver(&handle.player, end_of_file(&events), &sink);

        assert_eq!(handle.state().status, PlaybackStatus::Ended);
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
        let (handle, _) = real();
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
