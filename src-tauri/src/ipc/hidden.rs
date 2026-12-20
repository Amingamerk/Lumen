//! Whether the main window is hidden in the tray. Nobody sees the bar then, so
//! position events stay at home and the webview is asked to hold less memory.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{AppHandle, Manager, Runtime};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
};

use super::spotify_player::set_memory_target;
use super::{EventSink, IpcError, MAIN_WINDOW};
use crate::audio::PlayerState;

/// Shared by the tray, which hides the window, and everything that shows it.
#[derive(Clone, Default)]
pub struct MainWindowHidden(Arc<AtomicBool>);

impl MainWindowHidden {
    /// Marks the window as hidden.
    pub fn hide(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// Marks the window as shown. When it was hidden, the UI missed events, so
    /// one fresh player state goes out at once, when there is one. Answers whether it was hidden.
    pub fn show(
        &self,
        sink: &impl EventSink,
        state: impl FnOnce() -> Option<PlayerState>,
    ) -> Result<bool, IpcError> {
        let was_hidden = self.0.swap(false, Ordering::SeqCst);
        if was_hidden && let Some(state) = state() {
            sink.player_changed(&state)?;
        }
        Ok(was_hidden)
    }

    /// Whether the UI wants position events.
    pub fn wants_positions(&self) -> bool {
        !self.0.load(Ordering::SeqCst)
    }
}

/// Whether position events go to the UI; they do when no flag is kept.
pub fn ui_wants_positions<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.try_state::<MainWindowHidden>()
        .is_none_or(|hidden| hidden.wants_positions())
}

/// Called after the window is hidden: marks it, and trims the webview's memory.
pub fn window_hidden<R: Runtime>(app: &AppHandle<R>) {
    if let Some(hidden) = app.try_state::<MainWindowHidden>() {
        hidden.hide();
    }
    set_main_memory(app, true);
}

/// Called after the window is shown: normal memory, and one fresh state for
/// the UI if it was hidden.
pub fn window_shown<R: Runtime>(app: &AppHandle<R>) {
    let Some(hidden) = app.try_state::<MainWindowHidden>() else {
        return;
    };
    // The flag clears first, whatever else is missing. Showing sends
    // `player_changed`, which also refreshes the Windows media overlay with the
    // same state; that is harmless.
    let fresh = || {
        app.try_state::<super::player::PlayerHandle>()
            .map(|player| player.state())
    };
    match hidden.show(app, fresh) {
        Ok(true) => set_main_memory(app, false),
        Ok(false) => {}
        Err(error) => tracing::warn!("could not refresh the player after showing: {error}"),
    }
}

/// Glue to WebView2, checked on Windows by hand: Low while hidden, Normal after.
/// A failure only logs.
fn set_main_memory<R: Runtime>(app: &AppHandle<R>, low: bool) {
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return;
    };
    let level = if low {
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
    } else {
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
    };
    let asked = window.with_webview(move |platform| {
        if let Err(error) = set_memory_target(&platform, level) {
            tracing::warn!("could not set the main webview's memory target: {error}");
        }
    });
    if let Err(error) = asked {
        tracing::warn!("could not reach the main webview: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::PlaybackStatus;
    use crate::ipc::tests::RecordingSink;
    use crate::queue::Repeat;

    fn state() -> Option<PlayerState> {
        Some(PlayerState {
            revision: 1,
            status: PlaybackStatus::Idle,
            loading_stage: None,
            current: None,
            service: None,
            position_ms: 0,
            duration_ms: 0,
            volume: 80,
            can_next: false,
            can_previous: false,
            upcoming: 0,
            history: 0,
            queue_revision: 0,
            shuffle: false,
            repeat: Repeat::Off,
            error: None,
            skipped: None,
        })
    }

    #[test]
    fn positions_stop_while_hidden_and_resume_when_shown() {
        let hidden = MainWindowHidden::default();
        assert!(hidden.wants_positions());
        hidden.hide();
        assert!(!hidden.wants_positions());
        hidden.show(&RecordingSink::default(), state).unwrap();
        assert!(hidden.wants_positions());
    }

    #[test]
    fn showing_after_a_hide_sends_one_fresh_state() {
        let hidden = MainWindowHidden::default();
        let sink = RecordingSink::default();
        hidden.hide();

        assert!(hidden.show(&sink, state).unwrap());
        assert!(!hidden.show(&sink, state).unwrap());

        assert_eq!(sink.states.borrow().len(), 1);
    }

    #[test]
    fn showing_a_window_that_was_never_hidden_sends_nothing() {
        let sink = RecordingSink::default();
        assert!(!MainWindowHidden::default().show(&sink, state).unwrap());
        assert!(sink.states.borrow().is_empty());
    }
}
