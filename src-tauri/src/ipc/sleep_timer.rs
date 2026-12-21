//! Tauri commands and event emission for the sleep timer in [`crate::sleep_timer`].

use tauri::{AppHandle, Emitter, Manager, Runtime, State};

use crate::audio::PlayerState;
use crate::sleep_timer::{FADE_DURATION, SleepSink, SleepTimerError};
pub use crate::sleep_timer::{SleepTimerHandle, SleepTimerMode, SleepTimerState};

use super::player::PlayerHandle;
use super::{EventSink, IpcError};

/// Event emitted whenever the sleep timer state changes. Mirrored in `src/lib/ipc/player.ts`.
pub const SLEEP_TIMER_CHANGED: &str = "sleep-timer-changed";

impl<R: Runtime> SleepSink for AppHandle<R> {
    fn player_changed(&self, state: &PlayerState) -> Result<(), SleepTimerError> {
        <Self as EventSink>::player_changed(self, state)
            .map_err(|error| SleepTimerError::Announce(error.to_string()))
    }

    fn sleep_timer_changed(&self, state: SleepTimerState) -> Result<(), SleepTimerError> {
        self.emit(SLEEP_TIMER_CHANGED, state)
            .map_err(|error| SleepTimerError::Announce(error.to_string()))
    }
}

/// Registers the sleep timer handle on app startup.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    app.manage(SleepTimerHandle::default());
}

/// Stops any active sleep timer task on app exit.
pub fn stop<R: Runtime>(app: &AppHandle<R>) {
    if let Some(handle) = app.try_state::<SleepTimerHandle>() {
        handle.cancel_all();
    }
}

/// Called when the player paused playback because `EndOfTrack` triggered.
pub fn on_track_ended<R: Runtime>(app: &AppHandle<R>) {
    let Some(handle) = app.try_state::<SleepTimerHandle>() else {
        return;
    };
    if handle.finish_end_of_track() {
        let _ = app.emit(SLEEP_TIMER_CHANGED, SleepTimerState::Off);
    }
}

#[tauri::command]
pub fn get_sleep_timer(timer: State<'_, SleepTimerHandle>) -> SleepTimerState {
    timer.state()
}

#[tauri::command]
pub async fn set_sleep_timer<R: Runtime>(
    app: AppHandle<R>,
    timer: State<'_, SleepTimerHandle>,
    player: State<'_, PlayerHandle>,
    mode: SleepTimerMode,
) -> Result<SleepTimerState, IpcError> {
    timer
        .apply_mode(mode, &player, app, FADE_DURATION)
        .map_err(|error| IpcError::SleepTimer(error.to_string()))
}
