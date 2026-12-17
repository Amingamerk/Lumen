//! Spotify's web player as the app runs it: the hidden WebView2 window on the
//! playback account's profile, the watcher of its responses, and the safety
//! gate that paces it. The rules are in `sources::spotify::web_player`.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::webview::NewWindowResponse;
use tauri::{
    AppHandle, Emitter, Manager, Runtime, State, Url, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};
use tokio::sync::{mpsc, oneshot};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL, ICoreWebView2_2, ICoreWebView2_8,
    ICoreWebView2_19,
};
use webview2_com::{WebResourceResponseReceivedEventHandler, take_pwstr};
use windows_core::{Interface, PWSTR, w};

use super::library::{LibraryHandle, blocking};
use super::player::PlayerHandle;
use super::spotify_playback::SpotifyPlaybackHandle;
use super::{IpcError, MAIN_WINDOW, SharedState, lock, login_window, spotify_search};

use crate::audio::EngineEvent;
use crate::library::{Library, LibraryError};
#[cfg(test)]
use crate::sources::spotify::web_player::LOOK_EVERY;
use crate::sources::spotify::web_player::{
    Action, Command, Driver, Gate, GateStore, GateStoreError, LEAVE_CALL, Page, PageError, Paused,
    Reading, SCRIPT, Seen, WebEngine, WebHandle, action_call, classify, hear_call, location, parse,
    state_call, track_url, web_engine,
};
use crate::sources::youtube::{GateClock, SystemClock};

/// Told to the UI when an ad made Lumen leave a Spotify song for its match.
/// Mirrored in `src/lib/ipc.ts`.
pub const SPOTIFY_AD_SKIPPED: &str = "spotify-ad-skipped";

/// The player window's label. No capability may name it, so Spotify's pages
/// cannot call into Rust.
const PLAYER_WINDOW: &str = "spotify-player";
const BLANK_PAGE: &str = "about:blank";
/// How the browser of both windows on the playback profile is started; two
/// that share a profile must be started alike. Media keys and the Windows
/// overlay are Lumen's alone: left on, Spotify's page would take them and play
/// its own next song. Scripts are compiled for size, as the player window has a
/// memory cap (ADR 0004). The rest is what Tauri passes when nothing is asked
/// for.
pub(super) const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,\
msSmartScreenProtection,HardwareMediaKeyHandling --autoplay-policy=no-user-gesture-required \
--js-flags=--optimize-for-size";
/// How long the window has to be ready to load a page.
const SETUP_TIMEOUT: Duration = Duration::from_secs(10);
/// A page that takes longer to answer counts as not answering, and the window is
/// muted. With the half second between two looks, a change on the page is heard
/// for about 600 ms at most.
const ANSWER_TIMEOUT: Duration = Duration::from_millis(100);
/// How often, and how many times, a closing window is looked for.
const GONE_PAUSE: Duration = Duration::from_millis(50);
const GONE_TRIES: u32 = 100;
/// Give a forced destroy another short chance to finish.
const FORCE_GONE_PAUSE: Duration = Duration::from_millis(50);
const FORCE_GONE_TRIES: u32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShutdownLog {
    Started,
    ForceDestroy,
    Gone,
    StillOpen,
}

#[derive(Clone, Copy)]
struct ShutdownWaits {
    gone_tries: u32,
    gone_pause: Duration,
    force_tries: u32,
    force_pause: Duration,
}

const SHUTDOWN_WAITS: ShutdownWaits = ShutdownWaits {
    gone_tries: GONE_TRIES,
    gone_pause: GONE_PAUSE,
    force_tries: FORCE_GONE_TRIES,
    force_pause: FORCE_GONE_PAUSE,
};

trait ShutdownWindow {
    fn exists(&self) -> bool;
    fn destroy(&mut self);
    fn log(&mut self, event: ShutdownLog);
}

/// Destroys the window, retries once if it outlives the bounded wait, and logs
/// whether it was released. The wait callback keeps this testable without
/// sleeping in fake-window tests.
async fn shutdown_with<W, Wait, WaitFuture>(window: &mut W, mut wait: Wait, waits: ShutdownWaits)
where
    W: ShutdownWindow,
    Wait: FnMut(Duration) -> WaitFuture,
    WaitFuture: Future<Output = ()>,
{
    if !window.exists() {
        return;
    }

    window.log(ShutdownLog::Started);
    window.destroy();
    for _ in 0..waits.gone_tries {
        if !window.exists() {
            window.log(ShutdownLog::Gone);
            return;
        }
        wait(waits.gone_pause).await;
    }
    if !window.exists() {
        window.log(ShutdownLog::Gone);
        return;
    }

    window.log(ShutdownLog::ForceDestroy);
    window.destroy();
    for _ in 0..waits.force_tries {
        if !window.exists() {
            window.log(ShutdownLog::Gone);
            return;
        }
        wait(waits.force_pause).await;
    }
    if window.exists() {
        window.log(ShutdownLog::StillOpen);
    } else {
        window.log(ShutdownLog::Gone);
    }
}

/// Sent when the switch changes. Mirrored in `src/lib/ipc/library.ts`.
pub const SPOTIFY_WEB_PLAYBACK_CHANGED: &str = "spotify-web-playback-changed";

/// The switch is kept in the library under this setting.
const SETTING: &str = "spotify_web_playback";

/// The user's switch for playing through the web player. Off, the app acts as
/// if no playback account were connected, so the player window never opens.
struct Switch(AtomicBool);

impl Switch {
    /// On unless the user turned it off.
    fn load(library: Option<&Library>) -> Self {
        let off = library
            .and_then(|library| library.setting(SETTING).ok().flatten())
            .is_some_and(|value| value == "off");
        Self(AtomicBool::new(!off))
    }

    /// Keeps the choice, and takes it up once it is kept.
    fn keep(&self, library: &Library, enabled: bool) -> Result<(), LibraryError> {
        library.set_setting(SETTING, if enabled { "on" } else { "off" })?;
        self.0.store(enabled, Ordering::SeqCst);
        Ok(())
    }

    fn on(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    /// Whether the web player may be used, with an account that is `usable`.
    fn allows(&self, usable: bool) -> bool {
        self.on() && usable
    }
}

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
    let (engine, handle, commands) = web_engine(Arc::clone(&player.gate), move || connected(&sink));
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

/// Force-destroys the player window during app exit, if one is still present.
pub fn close_window<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let Some(window) = app.get_webview_window(PLAYER_WINDOW) else {
        return Ok(());
    };
    tracing::info!("Spotify playback window shutdown started");
    tracing::info!("destroying Spotify playback window during app shutdown");
    let result = window.destroy();
    if app.get_webview_window(PLAYER_WINDOW).is_none() {
        tracing::info!("Spotify playback window is gone");
    }
    result
}

/// Shuts down the hidden player and waits for WebView2 to release its profile.
pub async fn shutdown<R: Runtime>(app: &AppHandle<R>) {
    let Some(player) = app.try_state::<SpotifyPlayer>() else {
        let _ = close_window(app);
        return;
    };
    let _shutdown = player.shutdown.lock().await;
    let mut window = PlayerWindowShutdown { app };
    shutdown_with(&mut window, tokio::time::sleep, SHUTDOWN_WAITS).await;
}

struct PlayerWindowShutdown<'a, R: Runtime> {
    app: &'a AppHandle<R>,
}

impl<R: Runtime> ShutdownWindow for PlayerWindowShutdown<'_, R> {
    fn exists(&self) -> bool {
        self.app.get_webview_window(PLAYER_WINDOW).is_some()
    }

    fn destroy(&mut self) {
        if let Some(window) = self.app.get_webview_window(PLAYER_WINDOW) {
            let _ = window.destroy();
        }
    }

    fn log(&mut self, event: ShutdownLog) {
        match event {
            ShutdownLog::Started => tracing::info!("Spotify playback window shutdown started"),
            ShutdownLog::ForceDestroy => {
                tracing::warn!("Spotify playback window did not close; destroying it")
            }
            ShutdownLog::Gone => tracing::info!("Spotify playback window is gone"),
            ShutdownLog::StillOpen => {
                tracing::warn!("Spotify playback window is still present after destroy")
            }
        }
    }
}

/// The window a song is loaded into, as [`window_for`] sees it.
trait Slot {
    type Window;
    fn existing(&self) -> Option<Self::Window>;
    /// Ends what is there, ready or not, and waits for it to be gone.
    async fn remove(&mut self);
    async fn create(&mut self) -> Result<Self::Window, PageError>;
}

/// The window to load a song into: the one that is open and `prepared`, or a
/// new one. `lifecycle` is held by a shutdown until the window is gone, so a
/// window on its way out is waited for and never loaded into.
async fn window_for<S: Slot>(
    lifecycle: &tokio::sync::Mutex<()>,
    slot: &mut S,
    prepared: &mut bool,
) -> Result<S::Window, PageError> {
    let _lifecycle = lifecycle.lock().await;
    if let Some(window) = slot.existing().filter(|_| *prepared) {
        return Ok(window);
    }
    // One that was not made ready is never used.
    *prepared = false;
    slot.remove().await;
    let window = slot.create().await?;
    *prepared = true;
    Ok(window)
}

struct WindowSlot<'a, R: Runtime>(&'a PlayerWindow<R>);

impl<R: Runtime> Slot for WindowSlot<'_, R> {
    type Window = WebviewWindow<R>;

    fn existing(&self) -> Option<WebviewWindow<R>> {
        self.0.window()
    }

    // Not `shutdown`: the lifecycle lock is held already.
    async fn remove(&mut self) {
        let mut window = PlayerWindowShutdown { app: &self.0.app };
        shutdown_with(&mut window, tokio::time::sleep, SHUTDOWN_WAITS).await;
    }

    async fn create(&mut self) -> Result<WebviewWindow<R>, PageError> {
        self.0.create().await
    }
}

fn web<R: Runtime>(app: &AppHandle<R>) -> Option<WebHandle> {
    app.try_state::<SpotifyPlayer>()?.web.get().cloned()
}

/// The hidden window. Nothing here logs: addresses and answers of the page can
/// carry tokens.
struct PlayerWindow<R: Runtime> {
    app: AppHandle<R>,
    profile: PathBuf,
    /// Where the response watcher reports.
    seen: mpsc::UnboundedSender<Seen>,
    /// Whether the window that is open is muted and watched.
    prepared: bool,
}

impl<R: Runtime> PlayerWindow<R> {
    fn window(&self) -> Option<WebviewWindow<R>> {
        self.app.get_webview_window(PLAYER_WINDOW)
    }

    /// A hidden window on the playback account's profile, muted and watched
    /// before it loads anything.
    async fn create(&self) -> Result<WebviewWindow<R>, PageError> {
        let blank = Url::parse(BLANK_PAGE).map_err(|_| PageError)?;
        let window =
            WebviewWindowBuilder::new(&self.app, PLAYER_WINDOW, WebviewUrl::External(blank))
                .title("Lumen: Spotify player")
                // Wide enough for the web player to show all of itself.
                .inner_size(1280.0, 800.0)
                .visible(false)
                .focused(false)
                .skip_taskbar(true)
                .data_directory(self.profile.clone())
                .additional_browser_args(BROWSER_ARGS)
                .initialization_script(SCRIPT)
                .on_navigation(login_window::allows_navigation)
                .on_new_window(|_, _| NewWindowResponse::Deny)
                .build()
                .map_err(|_| PageError)?;
        let seen = self.seen.clone();
        on_webview(&window, move |platform| prepare(&platform, seen)).await?;
        Ok(window)
    }
}

impl<R: Runtime> Page for PlayerWindow<R> {
    async fn open(&mut self, track: &str) -> Result<(), PageError> {
        let lifecycle = self
            .app
            .try_state::<SpotifyPlayer>()
            .map_or_else(Arc::default, |player| Arc::clone(&player.shutdown));
        let mut prepared = self.prepared;
        let window = window_for(&lifecycle, &mut WindowSlot(self), &mut prepared).await;
        self.prepared = prepared;
        let window = window?;
        let url = Url::parse(&track_url(track)).map_err(|_| PageError)?;
        window.eval(LEAVE_CALL).map_err(|_| PageError)?;
        // A full load, so nothing of the last song plays on.
        window.navigate(url).map_err(|_| PageError)
    }

    async fn read(&mut self, volume: u8) -> Option<Reading> {
        let window = self.window()?;
        let location = location(&window.url().ok()?);
        let call = state_call(volume);
        let answer = login_window::evaluate(&window, &call);
        let answer = tokio::time::timeout(ANSWER_TIMEOUT, answer).await;
        let page = answer.ok().flatten().and_then(|result| parse(&result));
        Some(Reading { location, page })
    }

    async fn press(&mut self, action: &Action, track: &str) {
        if let Some(window) = self.window() {
            // A press that is lost shows in the next readings.
            let _ = window.eval(action_call(action, track));
        }
    }

    async fn hear(&mut self, track: &str, title: &str, epoch: u64) {
        if let Some(window) = self.window() {
            // A word that is lost is said again at the next look.
            let _ = window.eval(hear_call(track, title, epoch));
        }
    }

    async fn mute(&mut self, muted: bool) -> Result<(), PageError> {
        let window = self.window().ok_or(PageError)?;
        on_webview(&window, move |platform| set_muted(&platform, muted)).await
    }

    async fn leave(&mut self) -> Result<(), PageError> {
        let window = self.window().ok_or(PageError)?;
        let blank = Url::parse(BLANK_PAGE).map_err(|_| PageError)?;
        window.eval(LEAVE_CALL).map_err(|_| PageError)?;
        window.navigate(blank).map_err(|_| PageError)
    }

    async fn save_memory(&mut self) {
        if let Some(window) = self.window() {
            // One that stays unseen starts nothing: the load fails in time. A
            // song plays on in a window that will not give anything up.
            let _ = on_webview(&window, |platform| {
                set_seen(&platform, true)?;
                // Low anew, so that it gives up again what it holds by now.
                set_memory_target(&platform, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL)?;
                set_memory_target(&platform, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW)
            })
            .await;
        }
    }

    async fn close(&mut self) {
        self.prepared = false;
        // Until it is gone, no new one can take its name or keep the profile open.
        shutdown(&self.app).await;
    }
}

/// Runs `act` on the thread that owns the window's webview, and waits for it.
async fn on_webview<R: Runtime>(
    window: &WebviewWindow<R>,
    act: impl FnOnce(tauri::webview::PlatformWebview) -> windows_core::Result<()> + Send + 'static,
) -> Result<(), PageError> {
    let (done, outcome) = oneshot::channel();
    window
        .with_webview(move |platform| {
            // Nobody listens once the wait below has timed out.
            let _ = done.send(act(platform).is_ok());
        })
        .map_err(|_| PageError)?;
    match tokio::time::timeout(SETUP_TIMEOUT, outcome).await {
        Ok(Ok(true)) => Ok(()),
        _ => Err(PageError),
    }
}

fn set_muted(platform: &tauri::webview::PlatformWebview, muted: bool) -> windows_core::Result<()> {
    // SAFETY: COM calls on the thread that owns the webview.
    unsafe {
        let core: ICoreWebView2_8 = platform.controller().CoreWebView2()?.cast()?;
        core.SetIsMuted(muted)
    }
}

/// From a low target the window's browser gives up what memory it can.
pub(super) fn set_memory_target(
    platform: &tauri::webview::PlatformWebview,
    level: COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL,
) -> windows_core::Result<()> {
    // SAFETY: COM calls on the thread that owns the webview.
    unsafe {
        let core: ICoreWebView2_19 = platform.controller().CoreWebView2()?.cast()?;
        core.SetMemoryUsageTargetLevel(level)
    }
}

/// Tells the webview whether anybody sees it, which hiding its window does not.
/// An unseen page draws nothing and holds less, but starts no song.
fn set_seen(platform: &tauri::webview::PlatformWebview, seen: bool) -> windows_core::Result<()> {
    // SAFETY: a COM call on the thread that owns the webview.
    unsafe { platform.controller().SetIsVisible(seen) }
}

/// Mutes the new window, keeps its memory down and reports every Spotify
/// response that matters, as endpoint kind and status.
fn prepare(
    platform: &tauri::webview::PlatformWebview,
    seen: mpsc::UnboundedSender<Seen>,
) -> windows_core::Result<()> {
    set_muted(platform, true)?;
    // The page loads unseen and trimmed, until `save_memory` before the press
    // that starts its song. Only memory rests on these two: a window that
    // refuses one plays all the same.
    let _ = set_seen(platform, false);
    let _ = set_memory_target(platform, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW);
    let handler = WebResourceResponseReceivedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let (mut uri, mut method) = (PWSTR::null(), PWSTR::null());
        // SAFETY: COM calls inside the event, on the thread that raised it; the
        // strings they allocate are taken over by `take_pwstr`.
        let (uri, method, status, retry_after) = unsafe {
            let request = args.Request()?;
            request.Uri(&mut uri)?;
            let uri = take_pwstr(uri);
            request.Method(&mut method)?;
            let method = take_pwstr(method);
            let response = args.Response()?;
            let mut status = 0;
            response.StatusCode(&mut status)?;
            let mut retry_after = None;
            if status == 429 {
                let mut value = PWSTR::null();
                let headers = response.Headers()?;
                if headers.GetHeader(w!("Retry-After"), &mut value).is_ok() {
                    retry_after = Some(take_pwstr(value));
                }
            }
            (uri, method, status, retry_after)
        };
        let status = u16::try_from(status).unwrap_or(0);
        let told = classify(&method, &uri, status, retry_after.as_deref())
            .filter(|response| response.licence_request || response.stop.is_some());
        if let Some(response) = told {
            // The driver is gone only when the app closes.
            let _ = seen.send(response);
        }
        Ok(())
    }));
    // SAFETY: COM calls on the thread that owns the webview.
    unsafe {
        let core: ICoreWebView2_2 = platform.controller().CoreWebView2()?.cast()?;
        let mut token = 0;
        core.add_WebResourceResponseReceived(&handler, &mut token)
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use std::sync::Mutex;

    use super::*;

    #[derive(Clone, Default)]
    struct FakeSlot(Arc<Mutex<Option<&'static str>>>);

    impl FakeSlot {
        fn set(&self, window: Option<&'static str>) {
            *self.0.lock().unwrap() = window;
        }
    }

    impl Slot for FakeSlot {
        type Window = &'static str;

        fn existing(&self) -> Option<&'static str> {
            *self.0.lock().unwrap()
        }

        async fn remove(&mut self) {
            self.set(None);
        }

        async fn create(&mut self) -> Result<&'static str, PageError> {
            self.set(Some("new"));
            Ok("new")
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_song_is_not_loaded_into_a_window_that_is_shutting_down() {
        let lifecycle = Arc::new(tokio::sync::Mutex::new(()));
        let slot = FakeSlot::default();
        slot.set(Some("old"));
        let closing = Arc::clone(&lifecycle).lock_owned().await;

        let opening = tokio::spawn({
            let (lifecycle, mut slot) = (Arc::clone(&lifecycle), slot.clone());
            async move { window_for(&lifecycle, &mut slot, &mut true).await }
        });
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(!opening.is_finished());

        slot.set(None);
        drop(closing);

        assert_eq!(opening.await.unwrap().ok(), Some("new"));
    }

    #[tokio::test]
    async fn a_ready_window_is_used_again() {
        let slot = FakeSlot::default();
        slot.set(Some("old"));

        let lifecycle = tokio::sync::Mutex::new(());
        let (mut again, mut prepared) = (slot.clone(), true);

        let window = window_for(&lifecycle, &mut again, &mut prepared);

        assert_eq!(window.await.ok(), Some("old"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{FakeEngine, FakeTracks};
    use crate::catalog::{Catalog, SourceFilter};
    use crate::ipc::MAIN_WINDOW;
    use crate::library::testing::{library_at, memory};
    use crate::state::Service;

    #[test]
    fn web_playback_is_on_unless_turned_off_and_the_choice_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        let switch = Switch::load(Some(&library));
        assert!(switch.allows(true));
        assert!(!switch.allows(false));

        switch.keep(&library, false).unwrap();

        assert!(!switch.allows(true));
        drop(library);
        let (library, _) = library_at(&path);
        assert!(!Switch::load(Some(&library)).allows(true));
        Switch::load(Some(&library)).keep(&library, true).unwrap();
        assert!(Switch::load(Some(&library)).allows(true));
        assert!(Switch::load(None).allows(true));
    }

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
        let queue = PlayerHandle::with_tracks(
            Arc::new(Catalog::empty()),
            Box::new(FakeEngine::default()),
            Box::new(FakeTracks::of(0)),
        );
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

    struct FakeShutdownWindow {
        open: bool,
        destroy_closes_on: Option<u32>,
        destroy_calls: u32,
        logs: Vec<ShutdownLog>,
    }

    impl ShutdownWindow for FakeShutdownWindow {
        fn exists(&self) -> bool {
            self.open
        }

        fn destroy(&mut self) {
            self.destroy_calls += 1;
            if self.destroy_closes_on == Some(self.destroy_calls) {
                self.open = false;
            }
        }

        fn log(&mut self, event: ShutdownLog) {
            self.logs.push(event);
        }
    }

    fn test_waits(gone_tries: u32) -> ShutdownWaits {
        ShutdownWaits {
            gone_tries,
            gone_pause: Duration::ZERO,
            force_tries: 2,
            force_pause: Duration::ZERO,
        }
    }

    #[tokio::test]
    async fn a_window_gone_after_the_first_destroy_is_logged_once() {
        let mut window = FakeShutdownWindow {
            open: true,
            destroy_closes_on: Some(1),
            destroy_calls: 0,
            logs: Vec::new(),
        };

        shutdown_with(&mut window, |_| std::future::ready(()), test_waits(3)).await;

        assert_eq!(window.destroy_calls, 1);
        assert_eq!(window.logs, [ShutdownLog::Started, ShutdownLog::Gone]);
    }

    #[tokio::test]
    async fn a_stuck_window_is_destroyed_again_and_then_gone() {
        let mut window = FakeShutdownWindow {
            open: true,
            destroy_closes_on: Some(2),
            destroy_calls: 0,
            logs: Vec::new(),
        };
        let mut waits = 0;

        shutdown_with(
            &mut window,
            |_| {
                waits += 1;
                std::future::ready(())
            },
            test_waits(3),
        )
        .await;

        assert_eq!(window.destroy_calls, 2);
        assert_eq!(waits, 3);
        assert!(!window.open);
        assert_eq!(
            window.logs,
            [
                ShutdownLog::Started,
                ShutdownLog::ForceDestroy,
                ShutdownLog::Gone
            ]
        );
    }

    #[tokio::test]
    async fn a_window_still_stuck_after_the_second_destroy_is_logged() {
        let mut window = FakeShutdownWindow {
            open: true,
            destroy_closes_on: None,
            destroy_calls: 0,
            logs: Vec::new(),
        };
        let mut waits = 0;

        shutdown_with(
            &mut window,
            |_| {
                waits += 1;
                std::future::ready(())
            },
            test_waits(3),
        )
        .await;

        assert_eq!(window.destroy_calls, 2);
        assert_eq!(waits, 5);
        assert!(window.open);
        assert_eq!(
            window.logs,
            [
                ShutdownLog::Started,
                ShutdownLog::ForceDestroy,
                ShutdownLog::StillOpen
            ]
        );
    }

    #[tokio::test]
    async fn an_already_gone_window_does_nothing() {
        let mut window = FakeShutdownWindow {
            open: false,
            destroy_closes_on: Some(1),
            destroy_calls: 0,
            logs: Vec::new(),
        };

        shutdown_with(&mut window, |_| std::future::ready(()), test_waits(3)).await;

        assert_eq!(window.destroy_calls, 0);
        assert!(window.logs.is_empty());
    }

    #[test]
    fn the_player_window_is_its_own_and_in_no_capability() {
        assert_ne!(PLAYER_WINDOW, MAIN_WINDOW);
        assert_ne!(PLAYER_WINDOW, "spotify-playback-login");
        let capability = include_str!("../../capabilities/default.json");
        assert!(!capability.contains(PLAYER_WINDOW) && !capability.contains('*'));
    }

    #[test]
    fn the_spotify_windows_compile_scripts_for_size() {
        assert!(BROWSER_ARGS.ends_with(" --js-flags=--optimize-for-size"));
    }

    #[test]
    fn the_spotify_windows_take_no_media_keys_and_make_no_overlay_of_their_own() {
        assert!(BROWSER_ARGS.contains("HardwareMediaKeyHandling"));
        // What Tauri passes unasked, which passing any replaces. The player
        // needs the page to start a song by itself.
        for kept in [
            "msWebOOUI,msPdfOOUI,msSmartScreenProtection",
            "--autoplay-policy=no-user-gesture-required",
        ] {
            assert!(BROWSER_ARGS.contains(kept), "{kept}");
        }
        // Two windows on one profile must be started alike.
        for source in [
            include_str!("spotify_player.rs"),
            include_str!("spotify_playback.rs"),
        ] {
            let code = source
                .split(
                    "#[cfg(test)]
mod tests",
                )
                .next()
                .unwrap_or(source);
            assert!(code.contains(".additional_browser_args("));
        }
    }

    #[test]
    fn a_change_on_the_page_is_heard_for_about_600_ms_at_most() {
        assert!(LOOK_EVERY + ANSWER_TIMEOUT <= Duration::from_millis(600));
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
