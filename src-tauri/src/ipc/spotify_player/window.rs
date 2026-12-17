//! The hidden WebView2 window itself: making it, loading songs into it and
//! reading its page.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, Runtime, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tokio::sync::{mpsc, oneshot};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL, ICoreWebView2_2, ICoreWebView2_8,
    ICoreWebView2_19,
};
use webview2_com::{WebResourceResponseReceivedEventHandler, take_pwstr};
use windows_core::{Interface, PWSTR, w};

use super::super::login_window;
use super::SpotifyPlayer;
use super::shutdown::{PlayerWindowShutdown, SHUTDOWN_WAITS, shutdown, shutdown_with};
#[cfg(test)]
use crate::sources::spotify::web_player::LOOK_EVERY;
use crate::sources::spotify::web_player::{
    Action, LEAVE_CALL, Page, PageError, Reading, SCRIPT, Seen, action_call, classify, hear_call,
    location, parse, state_call, track_url,
};

/// The player window's label. No capability may name it, so Spotify's pages
/// cannot call into Rust.
pub(super) const PLAYER_WINDOW: &str = "spotify-player";
const BLANK_PAGE: &str = "about:blank";
/// How the browser of both windows on the playback profile is started; two
/// that share a profile must be started alike. Media keys and the Windows
/// overlay are Lumen's alone: left on, Spotify's page would take them and play
/// its own next song. Scripts are compiled for size, as the player window has a
/// memory cap (ADR 0004). The rest is what Tauri passes when nothing is asked
/// for.
pub(in crate::ipc) const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,\
msSmartScreenProtection,HardwareMediaKeyHandling --autoplay-policy=no-user-gesture-required \
--js-flags=--optimize-for-size";
/// How long the window has to be ready to load a page.
const SETUP_TIMEOUT: Duration = Duration::from_secs(10);
/// A page that takes longer to answer counts as not answering, and the window is
/// muted. With the half second between two looks, a change on the page is heard
/// for about 600 ms at most.
const ANSWER_TIMEOUT: Duration = Duration::from_millis(100);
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

/// The hidden window. Nothing here logs: addresses and answers of the page can
/// carry tokens.
pub(super) struct PlayerWindow<R: Runtime> {
    pub app: AppHandle<R>,
    pub profile: PathBuf,
    /// Where the response watcher reports.
    pub seen: mpsc::UnboundedSender<Seen>,
    /// Whether the window that is open is muted and watched.
    pub prepared: bool,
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
pub(in crate::ipc) fn set_memory_target(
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
    use crate::ipc::MAIN_WINDOW;

    #[test]
    fn the_player_window_is_its_own_and_in_no_capability() {
        assert_ne!(PLAYER_WINDOW, MAIN_WINDOW);
        assert_ne!(PLAYER_WINDOW, "spotify-playback-login");
        let capability = include_str!("../../../capabilities/default.json");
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
            include_str!("window.rs"),
            include_str!("../spotify_playback.rs"),
        ] {
            let code = source.split("\nmod tests").next().unwrap_or(source);
            assert!(code.contains(".additional_browser_args("));
        }
    }

    #[test]
    fn a_change_on_the_page_is_heard_for_about_600_ms_at_most() {
        assert!(LOOK_EVERY + ANSWER_TIMEOUT <= Duration::from_millis(600));
    }
}
