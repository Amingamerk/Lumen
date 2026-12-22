//! Spotify's web player as the app runs it: the hidden WebView2 window on the
//! playback account's profile, the watcher of its responses, and the safety
//! gate that paces it. The rules are in `sources::spotify::web_player`.

mod shutdown;
mod switch;
mod window;

use std::sync::Arc;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use tokio::sync::mpsc;

use super::blocking;
use super::library::LibraryHandle;
use super::player::PlayerHandle;
use super::spotify_playback::SpotifyPlaybackHandle;
use super::{IpcError, MAIN_WINDOW, SharedState, lock, spotify_search};

use crate::audio::EngineEvent;
use crate::library::{Library, LibraryError};
use crate::sources::spotify::web_player::{
    Command, Driver, Gate, GateStore, GateStoreError, Paused, WebEngine, WebHandle, web_engine,
};
use crate::sources::youtube::{GateClock, SystemClock};

pub use shutdown::{close_window, shutdown};
use switch::Switch;
use window::PlayerWindow;
pub(super) use window::{BROWSER_ARGS, set_memory_target};

/// Told to the UI when an ad made Lumen leave a Spotify song for its match.
/// Mirrored in `src/lib/ipc.ts`.
pub const SPOTIFY_AD_SKIPPED: &str = "spotify-ad-skipped";

/// Sent when the switch changes. Mirrored in `src/lib/ipc/library.ts`.
pub const SPOTIFY_WEB_PLAYBACK_CHANGED: &str = "spotify-web-playback-changed";

impl SpotifyPlayer {
    /// Whether songs may play on an account that is `usable`.
    fn connected(&self, usable: bool) -> bool {
        self.switch.allows(usable)
    }

    /// Whether a song may start in the web player now.
    fn ready(&self, usable: bool) -> bool {
        self.gate.allows_start() && self.connected(usable)
    }

    /// Tells the search whether there is an account to search on. A search
    /// opens no player window, so the switch has no say in it.
    fn note_search(&self, state: &SharedState, usable: bool) {
        lock(state).set_spotify_connected(usable);
    }
}

/// The web player the rest of the app reaches.
pub struct SpotifyPlayer {
    switch: Arc<Switch>,
    gate: Arc<Gate>,
    /// Set once the player has its engine.
    web: std::sync::OnceLock<WebHandle>,
    /// Serializes driver shutdown with account disconnect.
    shutdown: Arc<tokio::sync::Mutex<()>>,
}

/// The pacing history, in the library.
struct LibraryHistory(Option<Arc<Library>>);

impl GateStore for LibraryHistory {
    fn load(&self) -> Result<Option<String>, GateStoreError> {
        let library = self.0.as_ref().ok_or(GateStoreError)?;
        library.spotify_gate().map_err(|_| GateStoreError)
    }

    fn save(&self, history: &str) -> Result<(), GateStoreError> {
        let library = self.0.as_ref().ok_or(GateStoreError)?;
        library
            .save_spotify_gate(history)
            .map_err(|_| GateStoreError)
    }
}

/// Opens the gate on its saved history. Comes after the playback account, and
/// sends nothing to Spotify.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    let library = super::library::open_shared(app);
    let switch = Arc::new(Switch::load(library.as_deref()));
    let history = LibraryHistory(library);
    let sink = app.clone();
    let gate = Gate::open(history, SystemClock::default(), move || {
        // The gate can be changed under the player's lock, so this waits for
        // nothing.
        let app = sink.clone();
        tauri::async_runtime::spawn(async move { tell(app) });
    });
    let gate = Arc::new(gate);
    spotify_search::start(app, Arc::clone(&gate));
    app.manage(SpotifyPlayer {
        switch,
        gate,
        web: std::sync::OnceLock::new(),
        shutdown: Arc::default(),
    });
    tell(app.clone());
}

/// Puts the gate's pause on the account's row, and again once a cool-down is
/// over.
fn tell<R: Runtime>(app: AppHandle<R>) {
    let (Some(player), Some(account)) = (
        app.try_state::<SpotifyPlayer>(),
        app.try_state::<SpotifyPlaybackHandle>(),
    ) else {
        return;
    };
    let paused = player.gate.paused();
    if !account.show_paused(paused) {
        return;
    }
    let Some(Paused::Until { until_ms }) = paused else {
        return;
    };
    let left = until_ms.saturating_sub(SystemClock::default().wall_ms());
    tauri::async_runtime::spawn(async move {
        // The gate counts in whole seconds.
        tokio::time::sleep(Duration::from_millis(left) + Duration::from_secs(1)).await;
        tell(app);
    });
}

/// What [`run`] drives the engine of [`engine`] with.
pub struct Driving {
    handle: WebHandle,
    commands: mpsc::UnboundedReceiver<Command>,
}

/// The web player's side of the engine, and what drives it.
pub fn engine<R: Runtime>(app: &AppHandle<R>) -> (WebEngine, Driving) {
    let player = app.state::<SpotifyPlayer>();
    let sink = app.clone();
    let clock = SystemClock::default();
    let (engine, handle, commands) = web_engine(
        Arc::clone(&player.gate),
        move || connected(&sink),
        move || clock.monotonic(),
    );
    // Set once: the app makes one engine.
    let _ = player.web.set(handle.clone());
    (engine, Driving { handle, commands })
}

/// Starts the driver. `heard` gets what the web player reports of a song, with
/// the handle that tells whether that song is still the one loaded.
pub fn run<R: Runtime>(
    app: &AppHandle<R>,
    driving: Driving,
    heard: impl Fn(&WebHandle, u64, EngineEvent) + Send + 'static,
) {
    let Driving { handle, commands } = driving;
    let (seen, responses) = mpsc::unbounded_channel();
    let profile = app.state::<SpotifyPlaybackHandle>().profile();
    let page = PlayerWindow {
        app: app.clone(),
        profile,
        seen,
        prepared: false,
    };
    let current = handle.clone();
    let clock = SystemClock::default();
    let sink = app.clone();
    let driver = Driver::new(
        page,
        handle,
        commands,
        move |generation, event| heard(&current, generation, event),
        move || clock.monotonic(),
    )
    .on_ad_stop(move || {
        // A failure means the window is gone: nobody is left to tell.
        let _ = sink.emit_to(MAIN_WINDOW, SPOTIFY_AD_SKIPPED, ());
    });
    tauri::async_runtime::spawn(driver.run(responses));
}

/// Whether the playback account can be used for playing now: the switch is on
/// and the account is usable.
pub fn connected<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.try_state::<SpotifyPlayer>()
        .is_some_and(|player| player.connected(account_usable(app)))
}

fn account_usable<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.try_state::<SpotifyPlaybackHandle>()
        .is_some_and(|account| account.usable())
}

/// Whether the user has turned web playback off.
pub fn switched_off<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.try_state::<SpotifyPlayer>()
        .is_some_and(|player| !player.switch.on())
}

/// Tells the search whether there is an account to search on.
pub fn note_search<R: Runtime>(app: &AppHandle<R>, state: &SharedState) {
    if let Some(player) = app.try_state::<SpotifyPlayer>() {
        player.note_search(state, account_usable(app));
    }
}

#[tauri::command]
pub fn get_spotify_web_playback(player: State<'_, SpotifyPlayer>) -> bool {
    player.switch.on()
}

/// Turns playing through the web player on or off and keeps the choice. Turned
/// off, a song in the web player is left for its match, or passed over, and the
/// player window is destroyed. Answers with the switch as it now is.
#[tauri::command]
pub async fn set_spotify_web_playback<R: Runtime>(
    app: AppHandle<R>,
    player: State<'_, SpotifyPlayer>,
    library: State<'_, LibraryHandle>,
    enabled: bool,
) -> Result<bool, IpcError> {
    let library = library.inner().clone();
    let switch = Arc::clone(&player.switch);
    let queue = app
        .try_state::<PlayerHandle>()
        .map(|queue| queue.inner().clone());
    let sink = app.clone();
    blocking(move || {
        change_web_playback(
            &switch,
            library.library()?,
            queue.as_ref(),
            enabled,
            || leave(&sink),
            |enabled| {
                // A failure means the window is gone: nobody is left to tell.
                let _ = sink.emit_to(MAIN_WINDOW, SPOTIFY_WEB_PLAYBACK_CHANGED, enabled);
            },
        )?;
        Ok(())
    })
    .await?;
    if !enabled {
        shutdown(&app).await;
    }
    // The songs to come are read again, and the badges of the current one.
    if let Some(queue) = app.try_state::<PlayerHandle>() {
        queue.matches_changed(&app)?;
    }
    Ok(enabled)
}

/// Keeps the choice, `stop`s the web player if it is now off, and announces it.
/// The first two happen between the player's steps: a load the player makes
/// either sees the switch off, or is queued ahead of the stop.
fn change_web_playback(
    switch: &Switch,
    library: &Library,
    queue: Option<&PlayerHandle>,
    enabled: bool,
    stop: impl FnOnce(),
    announce: impl FnOnce(bool),
) -> Result<(), LibraryError> {
    let take_up = || {
        switch.keep(library, enabled)?;
        if !enabled {
            stop();
        }
        Ok::<_, LibraryError>(())
    };
    match queue {
        Some(queue) => queue.between_loads(take_up)?,
        None => take_up()?,
    }
    announce(enabled);
    Ok(())
}

/// Whether a song may start in the web player now. Asks nothing of Spotify.
pub fn ready<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.try_state::<SpotifyPlayer>()
        .is_some_and(|player| player.ready(account_usable(app)))
}

fn web<R: Runtime>(app: &AppHandle<R>) -> Option<WebHandle> {
    app.try_state::<SpotifyPlayer>()?.web.get().cloned()
}

/// Ends the song in the web player, as the playback account is being forgotten
/// or web playback is turned off.
pub fn leave<R: Runtime>(app: &AppHandle<R>) {
    if let Some(web) = web(app) {
        web.abort();
    }
}

/// A new sign-in of the playback account.
pub fn signed_in<R: Runtime>(app: &AppHandle<R>) {
    if let Some(player) = app.try_state::<SpotifyPlayer>() {
        player.gate.logged_in();
    }
}

/// Counts a load that has not played yet before the app exits.
pub fn stop<R: Runtime>(app: &AppHandle<R>) {
    if let Some(web) = web(app) {
        web.settle();
    }
    // RunEvent::Exit is the final chance to release the WebView2 process. It
    // cannot wait for the UI loop to finish a requested close.
    let _ = close_window(app);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{FakeEngine, FakeTracks};
    use crate::catalog::SourceFilter;
    use crate::library::testing::memory;
    use crate::state::Service;

    fn spotify_player(library: Arc<Library>) -> SpotifyPlayer {
        let switch = Arc::new(Switch::load(Some(&library)));
        let history = LibraryHistory(Some(library));
        SpotifyPlayer {
            switch,
            gate: Arc::new(Gate::open(history, SystemClock::default(), || {})),
            web: std::sync::OnceLock::new(),
            shutdown: Arc::default(),
        }
    }

    #[test]
    fn search_stays_on_the_account_with_web_playback_off() {
        let library = Arc::new(memory().0);
        let player = spotify_player(Arc::clone(&library));
        player.switch.keep(&library, false).unwrap();
        let state = SharedState::default();

        player.note_search(&state, true);

        let tickets = lock(&state)
            .submit_search("paper", SourceFilter::All)
            .tickets;
        assert!(tickets.iter().any(|t| t.service == Service::Spotify));
    }

    #[test]
    fn the_account_plays_only_while_it_is_usable_and_the_switch_is_on() {
        let library = Arc::new(memory().0);
        let player = spotify_player(Arc::clone(&library));
        assert!(player.connected(true) && player.ready(true));
        assert!(!player.connected(false) && !player.ready(false));

        player.switch.keep(&library, false).unwrap();

        assert!(!player.connected(true) && !player.ready(true));
    }

    #[test]
    fn a_change_of_the_switch_is_kept_and_announced_and_stops_between_loads() {
        let library = Arc::new(memory().0);
        let switch = Switch::load(Some(&library));
        let queue =
            PlayerHandle::with_tracks(Box::new(FakeEngine::default()), Box::new(FakeTracks::of(0)));
        for enabled in [false, true] {
            let (mut stopped, mut said) = (None, None);

            change_web_playback(
                &switch,
                &library,
                Some(&queue),
                enabled,
                // The switch is already down, and the player cannot load now.
                || stopped = Some((switch.on(), queue.is_held())),
                |value| said = Some(value),
            )
            .unwrap();

            assert_eq!(stopped, (!enabled).then_some((false, true)));
            assert_eq!(said, Some(enabled));
            assert_eq!(Switch::load(Some(&library)).on(), enabled);
        }
    }

    #[test]
    fn the_gate_history_lives_in_the_library_and_is_unusable_without_one() {
        let (library, _) = memory();
        let history = LibraryHistory(Some(Arc::new(library)));

        history.save("kept").unwrap();

        assert_eq!(history.load().unwrap().as_deref(), Some("kept"));
        let none = LibraryHistory(None);
        assert!(none.load().is_err() && none.save("lost").is_err());
    }
}
