//! The notice of a newer release. Rust alone asks GitHub and opens its page;
//! the webview is told the version.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use tauri::{AppHandle, Emitter, Manager, Runtime, State};

use super::IpcError;
use crate::release::{GitHub, MAX_JITTER_MS, Update, check};

/// Sent to the UI when a newer release exists.
pub const UPDATE_AVAILABLE: &str = "update-available";
/// The check waits this long after start, so it never slows the start down.
const START_DELAY: Duration = Duration::from_secs(45);

/// The newer release found, if any.
#[derive(Default)]
pub struct ReleaseHandle(Mutex<Option<Update>>);

impl ReleaseHandle {
    fn found(&self) -> Option<Update> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn keep(&self, update: Update) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(update);
    }
}

/// Checks once, a little after start, on a task that then ends. A `--list` run
/// is scripted and asks nothing.
pub fn start<R: Runtime>(app: &AppHandle<R>, list: bool) {
    app.manage(ReleaseHandle::default());
    let Some(library) = super::library::open_shared(app).filter(|_| !list) else {
        return;
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(START_DELAY).await;
        let Ok(github) = GitHub::new() else {
            return;
        };
        let now = UNIX_EPOCH
            .elapsed()
            .map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(0));
        // Random enough to spread retries; a v4 id is the randomness at hand.
        let jitter = uuid::Uuid::new_v4().as_u64_pair().1 % MAX_JITTER_MS;
        let running = app.package_info().version.clone();
        if let Some(update) = check(&github, &library, &running, now, jitter).await {
            app.state::<ReleaseHandle>().keep(update.clone());
            // Nobody listening yet is fine: the UI asks for what it missed.
            let _ = app.emit(UPDATE_AVAILABLE, update);
        }
    });
}

/// The newer release found before the UI was listening.
#[tauri::command]
pub fn get_available_update(handle: State<'_, ReleaseHandle>) -> Option<Update> {
    handle.found()
}

/// Opens the found release's page in the default browser. The address is
/// Rust's own, never one the webview gives.
#[tauri::command]
pub fn open_release_page(handle: State<'_, ReleaseHandle>) -> Result<(), IpcError> {
    let Some(update) = handle.found() else {
        return Ok(());
    };
    std::process::Command::new(crate::shell::explorer())
        .arg(update.url)
        .spawn()
        .map_err(|error| IpcError::ReleasePage(error.to_string()))?;
    Ok(())
}
