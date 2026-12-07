//! Media keys in, the overlay out. The rules live in `media`.
//!
//! The overlay has a thread of its own: Windows calls may wait, and nothing in
//! the player waits for them. It only ever hears of player state events and
//! sleeps between them.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use tauri::{AppHandle, Manager, Runtime};
use uuid::Uuid;

use super::playback::resolve_in_background;
use super::player::{Pending, PlayerHandle};
use super::{EventSink, IpcError, MAIN_WINDOW, art};
use crate::audio::{PlayerPosition, PlayerState};
use crate::catalog::SourceRef;
use crate::media::{Command, Key, Overlay, Smtc, command_for, keep_icon, name_process};

/// What the overlay's thread is told.
enum Message {
    Changed(Box<PlayerState>),
    Position(PlayerPosition),
    Art(Uuid, PathBuf),
    Key(Key),
    Stop,
}

/// The way to the overlay's thread.
pub struct MediaHandle(Sender<Message>);

impl MediaHandle {
    fn send(&self, message: Message) {
        // A thread that has ended needs to hear nothing more.
        let _ = self.0.send(message);
    }
}

/// Passes a new player state on to the overlay.
pub fn changed<R: Runtime>(app: &AppHandle<R>, state: &PlayerState) {
    if let Some(media) = app.try_state::<MediaHandle>() {
        media.send(Message::Changed(Box::new(state.clone())));
    }
}

/// Passes the passing of time on to the overlay.
pub fn position<R: Runtime>(app: &AppHandle<R>, position: PlayerPosition) {
    if let Some(media) = app.try_state::<MediaHandle>() {
        media.send(Message::Position(position));
    }
}

/// Gives the process the app's identity, which the overlay is named after.
/// Called before there is a window.
pub fn identify(id: &str) -> windows::core::Result<()> {
    name_process(id)
}

/// The app's icon as a file, for songs without a picture.
fn icon_file<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    let dir = app.path().app_cache_dir().ok()?;
    keep_icon(&dir)
        .inspect_err(|error| tracing::warn!("no icon for the overlay: {error}"))
        .ok()
}

/// Takes up the media keys and the overlay for the main window. Without them
/// Lumen still plays, so a failure is only reported.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    if let Err(error) = try_start(app) {
        tracing::warn!("no media keys: {error:#}");
    }
}

fn try_start<R: Runtime>(app: &AppHandle<R>) -> anyhow::Result<()> {
    let window = app
        .get_webview_window(MAIN_WINDOW)
        .ok_or_else(|| anyhow::anyhow!("there is no main window"))?;
    // As a number, the handle can move to the overlay's thread.
    let hwnd = window.hwnd()?.0 as isize;
    let (sender, receiver) = mpsc::channel();
    let keys = sender.clone();
    let thread_app = app.clone();
    let icon = icon_file(app);
    // Never joined: it cannot keep the app alive or hold up its exit.
    thread::Builder::new()
        .name("media-overlay".to_owned())
        .spawn(move || {
            let pressed = move |key| {
                let _ = keys.send(Message::Key(key));
            };
            match Smtc::new(hwnd, pressed) {
                Ok(smtc) => follow(&thread_app, Overlay::new(smtc, icon), receiver),
                Err(error) => tracing::warn!("no media keys: {error}"),
            }
        })?;
    app.manage(MediaHandle(sender));
    // What a launch file already started. Should a newer state overtake it, the
    // overlay drops this one.
    if let Some(player) = app.try_state::<PlayerHandle>() {
        changed(app, &player.state());
    }
    Ok(())
}

/// Asks the overlay's thread to let go of the keys and the overlay. Best
/// effort: the exit does not wait for it, so the process may end first.
pub fn stop<R: Runtime>(app: &AppHandle<R>) {
    if let Some(media) = app.try_state::<MediaHandle>() {
        media.send(Message::Stop);
    }
}

/// The overlay thread's life, until it is told to stop.
fn follow<R: Runtime>(app: &AppHandle<R>, mut overlay: Overlay<Smtc>, messages: Receiver<Message>) {
    for message in messages {
        match message {
            Message::Changed(state) => {
                if let Some(track) = overlay.changed(&state) {
                    fetch_art(app, track);
                }
            }
            Message::Position(position) => overlay.position(position),
            Message::Art(track, file) => overlay.art(track, file),
            Message::Key(key) => pressed(app, key),
            Message::Stop => break,
        }
    }
    overlay.backend_mut().detach();
}

fn fetch_art<R: Runtime>(app: &AppHandle<R>, track: Uuid) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let Some(file) = art::large_file(&app, track).await else {
            return;
        };
        if let Some(media) = app.try_state::<MediaHandle>() {
            media.send(Message::Art(track, file));
        }
    });
}

fn pressed<R: Runtime>(app: &AppHandle<R>, key: Key) {
    let Some(player) = app.try_state::<PlayerHandle>() else {
        return;
    };
    match press(&player, app, key) {
        Ok(Some((source, pending))) => resolve_in_background(app, pending, source),
        Ok(None) => {}
        Err(error) => tracing::warn!("a media key failed: {error}"),
    }
}

/// Does what a media key asks, through the same commands as the UI. Returns the
/// stream to resolve, if the press asked for a failed one again.
pub fn press(
    player: &PlayerHandle,
    sink: &impl EventSink,
    key: Key,
) -> Result<Option<(SourceRef, Pending)>, IpcError> {
    match key {
        Key::Next => player.next(sink)?,
        Key::Previous => player.previous(sink)?,
        Key::Seek(to) => player.seek(sink, i64::try_from(to.as_millis()).unwrap_or(i64::MAX))?,
        // Whether these change anything depends on the status.
        Key::Play | Key::Pause | Key::Toggle => {
            return player.toggle_if(sink, |status| {
                command_for(key, status) == Some(Command::TogglePlay)
            });
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use super::super::tests::RecordingSink;
    use super::*;
    use crate::audio::{FakeEngine, FakeTracks, PlaybackStatus, SimulatedEngine, SystemClock};
    use crate::catalog::Catalog;
    use crate::media::{Backend, Metadata, Overlay, Playback};

    #[derive(Default)]
    struct FakeBackend {
        shown: Option<Metadata>,
        playback: Option<Playback>,
        clears: usize,
    }

    impl Backend for FakeBackend {
        fn show(&mut self, metadata: &Metadata) {
            self.shown = Some(metadata.clone());
        }

        fn playback(&mut self, playback: Playback) {
            self.playback = Some(playback);
        }

        fn clear(&mut self) {
            self.clears += 1;
            self.shown = None;
            self.playback = None;
        }
    }

    /// The player over three library songs, and an overlay that follows it.
    struct Rig {
        player: PlayerHandle,
        sink: RecordingSink,
        overlay: Overlay<FakeBackend>,
        /// How many announced states the overlay has taken up.
        heard: usize,
        queue: Vec<Uuid>,
    }

    impl Rig {
        fn new() -> Self {
            let player = PlayerHandle::with_tracks(
                Arc::new(Catalog::empty()),
                Box::new(FakeEngine::default()),
                Box::new(FakeTracks::of(3)),
            );
            Self::over(player, FakeTracks::ids(3))
        }

        /// The player over an album of samples, which sound as soon as they
        /// are played.
        fn samples() -> Self {
            let catalog = Arc::new(Catalog::default());
            let queue = catalog.listed("night-shift").unwrap().to_vec();
            let engine = SimulatedEngine::new(SystemClock::default());
            let player = PlayerHandle::with_tracks(
                catalog,
                Box::new(engine),
                Box::new(FakeTracks::default()),
            );
            Self::over(player, queue)
        }

        fn over(player: PlayerHandle, queue: Vec<Uuid>) -> Self {
            Self {
                player,
                sink: RecordingSink::default(),
                overlay: Overlay::new(FakeBackend::default(), None),
                heard: 0,
                queue,
            }
        }

        fn follow(&mut self) {
            let states = self.sink.states.borrow();
            for state in &states[self.heard..] {
                self.overlay.changed(state);
            }
            self.heard = states.len();
        }

        fn play(&mut self) {
            self.player
                .play_list(&self.sink, self.queue.clone(), 0, None)
                .unwrap();
            self.follow();
        }

        fn press(&mut self, key: Key) {
            press(&self.player, &self.sink, key).unwrap();
            self.follow();
        }

        fn title(&self) -> Option<&str> {
            let shown = self.overlay.backend().shown.as_ref();
            shown.map(|metadata| metadata.title.as_str())
        }

        fn playing(&self) -> Option<bool> {
            self.overlay.backend().playback.map(|p| p.playing)
        }

        fn position_s(&self) -> Option<u32> {
            let playback = self.overlay.backend().playback;
            playback.map(|p| p.position_ms / 1_000)
        }
    }

    #[test]
    fn playing_shows_title_artists_and_the_playing_state() {
        let mut rig = Rig::samples();

        rig.play();

        let first = Catalog::default().track(rig.queue[0]).unwrap().clone();

        assert_eq!(
            rig.overlay.backend().shown,
            Some(Metadata {
                title: first.title,
                artists: first.artists.join(", "),
                duration_ms: first.duration_ms,
                art: None::<PathBuf>,
            })
        );
        assert_eq!(rig.playing(), Some(true));
    }

    #[test]
    fn a_next_key_press_advances_the_queue() {
        let mut rig = Rig::new();
        rig.play();

        rig.press(Key::Next);

        assert_eq!(rig.sink.states.borrow().last().unwrap().history, 1);
        assert_eq!(rig.title(), Some("Track 2"));
    }

    #[test]
    fn a_pause_key_press_pauses_and_a_second_one_changes_nothing() {
        let mut rig = Rig::samples();
        rig.play();

        rig.press(Key::Pause);
        rig.press(Key::Pause);

        let states = rig.sink.states.borrow();
        assert_eq!(states.len(), 2);
        assert_eq!(states[1].status, PlaybackStatus::Paused);
        assert_eq!(rig.playing(), Some(false));
    }

    #[test]
    fn a_seek_in_the_overlay_moves_the_song() {
        let mut rig = Rig::samples();
        rig.play();

        rig.press(Key::Seek(Duration::from_secs(60)));

        let states = rig.sink.states.borrow();
        assert_eq!(states.last().unwrap().position_ms / 1_000, 60);
        assert_eq!(states.last().unwrap().status, PlaybackStatus::Playing);
        // The bar stays where it was dropped.
        assert_eq!(rig.position_s(), Some(60));
    }

    #[test]
    fn a_seek_while_paused_moves_the_bar_and_stays_paused() {
        let mut rig = Rig::samples();
        rig.play();
        rig.press(Key::Pause);

        rig.press(Key::Seek(Duration::from_secs(60)));

        assert_eq!(rig.position_s(), Some(60));
        assert_eq!(rig.playing(), Some(false));
    }

    #[test]
    fn the_overlay_is_cleared_when_the_queue_empties() {
        let mut rig = Rig::new();
        rig.play();
        // Built by hand: no player action leaves the Queue without a song.
        let mut emptied = rig.sink.states.borrow()[0].clone();
        emptied.revision += 1;
        emptied.current = None;
        emptied.status = PlaybackStatus::Idle;

        rig.overlay.changed(&emptied);

        assert_eq!(rig.overlay.backend().clears, 1);
        assert_eq!(rig.title(), None);
    }
}
