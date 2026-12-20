//! The quiet update of the library in the background, on by default with a
//! switch in Settings. Rust alone runs it: a round now and then asks each
//! service that was imported and is signed in for what is new, one service at a
//! time, through the same paced requests as the user's own update. It never
//! opens a login window and leaves out a service that is cooling down, paused,
//! expired or busy.

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::{AppHandle, Manager, Runtime, State};

use super::IpcError;
use super::blocking;
use super::library::{self, LibraryHandle};
use super::soundcloud::{self, SoundCloudHandle};
use super::spotify::{self, SpotifyHandle};
use super::switch::KeptSwitch;
use super::youtube_import::{self, YoutubeImportHandle};
use crate::guard;
use crate::library::Library;
use crate::sources::background::{Quiet, Round};
use crate::sources::youtube::in_background;

/// The switch is kept in the library under this setting.
const SETTING: KeptSwitch = KeptSwitch("auto_update_library");
/// The first round waits this long after start, well after the window shows,
/// so it never slows the start down.
const START_DELAY: Duration = Duration::from_secs(20);
/// Waited between two rounds.
const EVERY: Duration = Duration::from_secs(3 * 60 * 60);
/// Waited between two services of a round, on top of each one's own pacing.
const SPACING: Duration = Duration::from_secs(15);

/// Whether the quiet update is on.
#[derive(Clone)]
pub struct AutoUpdateHandle {
    enabled: Arc<AtomicBool>,
}

impl AutoUpdateHandle {
    /// On, unless the user turned it off.
    fn kept_in(library: Option<&Library>) -> Self {
        Self {
            enabled: Arc::new(AtomicBool::new(SETTING.enabled_in(library))),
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

impl Quiet for youtube_import::Importer {
    fn ready(&self) -> bool {
        self.can_update_quietly()
    }

    fn update(&self) -> impl Future<Output = ()> + Send {
        in_background(Self::update(self))
    }
}

impl Quiet for soundcloud::Importer {
    fn ready(&self) -> bool {
        self.can_update_quietly()
    }

    fn update(&self) -> impl Future<Output = ()> + Send {
        in_background(Self::update(self))
    }
}

impl Quiet for spotify::Service {
    fn ready(&self) -> bool {
        self.can_update_quietly()
    }

    fn update(&self) -> impl Future<Output = ()> + Send {
        in_background(Self::update(self))
    }
}

/// Starts the rounds. Nothing is asked of any service before the first one.
pub fn start<R: Runtime>(app: &AppHandle<R>, list: bool) {
    let library = library::open_shared(app);
    let handle = AutoUpdateHandle::kept_in(library.as_deref());
    app.manage(handle.clone());
    // A `--list` run is scripted and has a library of its own: nothing updates it.
    if list {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(START_DELAY).await;
        loop {
            if handle.enabled() && guard::caught(round(&app, &handle)).await.is_err() {
                tracing::error!("the background library update panicked");
            }
            tokio::time::sleep(EVERY).await;
        }
    });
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
