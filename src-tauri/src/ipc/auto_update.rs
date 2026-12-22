//! The quiet update of the library in the background, on by default with a
//! switch in Settings. Rust alone runs it: a round now and then asks each
//! service that was imported and is signed in for what is new, one service at a
//! time, through the same paced requests as the user's own update. It never
//! opens a login window and leaves out a service that is cooling down, paused,
//! expired or busy. When a round is due is ruled in `sources::background`; here
//! it is told what counts as using Lumen.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::ipc::Invoke;
use tauri::{AppHandle, Manager, Runtime, State, Window, WindowEvent};

use super::blocking;
use super::library::{self, LibraryHandle};
use super::soundcloud::SoundCloudHandle;
use super::spotify::SpotifyHandle;
use super::switch::KeptSwitch;
use super::youtube_import::YoutubeImportHandle;
use super::{IpcError, MAIN_WINDOW};
use crate::audio::{PlaybackStatus, PlayerState};
use crate::guard;
use crate::library::Library;
use crate::sources::background::{Activity, Round, keep_up};
use crate::sources::youtube::{GateClock, SystemClock};

/// The switch is kept in the library under this setting.
const SETTING: KeptSwitch = KeptSwitch("auto_update_library");
/// Waited between two services of a round, on top of each one's own pacing.
const SPACING: Duration = Duration::from_secs(15);

/// Whether the quiet update is on, and whether Lumen is in use.
#[derive(Clone)]
pub struct AutoUpdateHandle {
    enabled: Arc<AtomicBool>,
    activity: Arc<Activity>,
}

impl AutoUpdateHandle {
    /// On, unless the user turned it off.
    fn kept_in(library: Option<&Library>) -> Self {
        Self {
            enabled: Arc::new(AtomicBool::new(SETTING.enabled_in(library))),
            activity: Arc::default(),
        }
    }

    fn enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
    }

    /// Keeps the choice in the library, then follows it.
    fn set(&self, library: &Library, enabled: bool) -> Result<bool, IpcError> {
        SETTING.keep(library, enabled)?;
        self.enabled.store(enabled, Ordering::SeqCst);
        Ok(enabled)
    }
}

/// Starts the rounds. Nothing is asked of any service before the first one.
pub fn start<R: Runtime>(app: &AppHandle<R>, list: bool) {
    let library = library::open_shared(app);
    let handle = AutoUpdateHandle::kept_in(library.as_deref());
    app.manage(handle.clone());
    // A `--list` run is scripted and has a library of its own: nothing updates it.
    // Without a library there is nothing to update.
    let Some(library) = library.filter(|_| !list) else {
        return;
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let (app, handle) = (&app, &handle);
        keep_up(
            &library,
            &handle.activity,
            || handle.enabled(),
            || SystemClock::default().jitter(),
            move || async move {
                if guard::caught(round(app, handle)).await.is_err() {
                    tracing::error!("the background library update panicked");
                }
            },
        )
        .await;
    });
}

/// Runs each command as `handler` does, and notes the ones that say the user
/// did something.
pub fn noting_use(
    handler: impl Fn(Invoke<tauri::Wry>) -> bool + Send + Sync + 'static,
) -> impl Fn(Invoke<tauri::Wry>) -> bool + Send + Sync + 'static {
    move |invoke| {
        if let Some(handle) = invoke.message.webview_ref().try_state::<AutoUpdateHandle>() {
            handle.activity.command(invoke.message.command());
        }
        handler(invoke)
    }
}

/// Bringing the window to the front is using Lumen, whatever is done in it.
pub fn on_window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    if window.label() == MAIN_WINDOW
        && matches!(event, WindowEvent::Focused(true))
        && let Some(handle) = window.try_state::<AutoUpdateHandle>()
    {
        handle.activity.used();
    }
}

/// So is a song playing, however it was started: a click, a media key, the tray.
pub fn player_changed<R: Runtime>(app: &AppHandle<R>, state: &PlayerState) {
    if let Some(handle) = app.try_state::<AutoUpdateHandle>() {
        handle
            .activity
            .playing(state.status == PlaybackStatus::Playing);
    }
}

/// Each service in turn, for as long as the switch is on.
async fn round<R: Runtime>(app: &AppHandle<R>, handle: &AutoUpdateHandle) {
    let mut round = Round::new(|| handle.enabled(), SPACING);
    if let Some(youtube) = app
        .try_state::<YoutubeImportHandle>()
        .and_then(|handle| handle.shared())
        && round.update(&*youtube).await
    {
        tracing::info!("the library was updated from YouTube Music in the background");
    }
    if let Some(soundcloud) = app
        .try_state::<SoundCloudHandle>()
        .and_then(|handle| handle.shared_import())
        && round.update(&*soundcloud).await
    {
        tracing::info!("the library was updated from SoundCloud in the background");
    }
    if let Some(spotify) = app
        .try_state::<SpotifyHandle>()
        .and_then(|handle| handle.shared())
        && round.update(&*spotify).await
    {
        tracing::info!("the library was updated from Spotify in the background");
    }
}

#[tauri::command]
pub fn get_auto_update_library(handle: State<'_, AutoUpdateHandle>) -> bool {
    handle.enabled()
}

/// Turns the quiet update on or off and keeps the choice. Answers with the
/// switch as it now is.
#[tauri::command]
pub async fn set_auto_update_library(
    handle: State<'_, AutoUpdateHandle>,
    library: State<'_, LibraryHandle>,
    enabled: bool,
) -> Result<bool, IpcError> {
    let library = library.inner().clone();
    let handle = handle.inner().clone();
    blocking(move || handle.set(library.library()?, enabled)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::testing::memory;
    use crate::sources::background::{EVERY, START_DELAY};

    #[test]
    fn the_update_is_on_until_it_is_turned_off_and_the_choice_is_kept() {
        let (library, _) = memory();
        assert!(AutoUpdateHandle::kept_in(None).enabled());
        let handle = AutoUpdateHandle::kept_in(Some(&library));
        assert!(handle.enabled());

        assert!(!handle.set(&library, false).unwrap());

        assert!(!handle.enabled());
        assert!(!AutoUpdateHandle::kept_in(Some(&library)).enabled());
        assert!(handle.set(&library, true).unwrap());
        assert!(AutoUpdateHandle::kept_in(Some(&library)).enabled());
    }

    #[test]
    fn the_rounds_keep_clear_of_the_start_and_of_the_services_own_pacing() {
        assert!(START_DELAY >= Duration::from_secs(20));
        assert!(EVERY >= Duration::from_secs(3 * 60 * 60));
        assert!(SPACING >= Duration::from_secs(10));
    }
}
