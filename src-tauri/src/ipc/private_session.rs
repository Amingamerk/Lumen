//! Session-only private listening mode. Starts `false` on every launch and is
//! never persisted to SQLite. While active, `HistoryWriter` skips writing new
//! plays so background or sleep listening does not skew recommendations or stats.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{AppHandle, Emitter, Runtime, State};

use super::IpcError;

/// Emitted whenever private session mode is toggled. Mirrored in `src/lib/ipc/library.ts`.
pub const PRIVATE_SESSION_CHANGED: &str = "private-session-changed";

/// Shared session-only flag owned by Tauri state and shared with `HistoryWriter`.
#[derive(Clone, Default)]
pub struct PrivateSessionHandle {
    active: Arc<AtomicBool>,
}

impl PrivateSessionHandle {
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    pub fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.active)
    }

    /// Updates the flag and returns `(new_value, changed)`.
    pub fn set(&self, enabled: bool) -> (bool, bool) {
        let previous = self.active.swap(enabled, Ordering::SeqCst);
        (enabled, previous != enabled)
    }
}

#[tauri::command]
pub fn get_private_session(state: State<'_, PrivateSessionHandle>) -> bool {
    state.is_active()
}

#[tauri::command]
pub fn set_private_session<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, PrivateSessionHandle>,
    enabled: bool,
) -> Result<bool, IpcError> {
    let (value, changed) = state.set(enabled);
    if changed {
        app.emit(PRIVATE_SESSION_CHANGED, value)?;
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_disabled_and_tracks_changes_atomically() {
        let handle = PrivateSessionHandle::default();
        assert!(!handle.is_active());

        assert_eq!(handle.set(true), (true, true));
        assert!(handle.is_active());
        assert!(handle.flag().load(Ordering::SeqCst));

        assert_eq!(handle.set(true), (true, false));
        assert_eq!(handle.set(false), (false, true));
        assert!(!handle.is_active());
    }
}
