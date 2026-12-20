//! Rust-owned sleep timer. Emits `sleep-timer-changed` on every state change so
//! the UI mirrors it with zero polling.

use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use tokio::sync::Notify;

use super::player::PlayerHandle;
use super::{EventSink, IpcError, lock};
use crate::audio::PlaybackStatus;

/// Event emitted whenever the sleep timer state changes. Mirrored in `src/lib/ipc/player.ts`.
pub const SLEEP_TIMER_CHANGED: &str = "sleep-timer-changed";

/// Gentle fade-out duration before pausing when a timed sleep expires.
const FADE_DURATION: Duration = Duration::from_secs(3);
const FADE_STEPS: u32 = 15;
const MAX_SLEEP_MINUTES: u32 = 720;

/// Current sleep timer state mirrored by the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SleepTimerState {
    #[default]
    Off,
    EndOfTrack,
    #[serde(rename_all = "camelCase")]
    Until {
        ends_at_ms: u64,
    },
}

/// Requested sleep timer configuration from the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SleepTimerMode {
    Off,
    EndOfTrack,
    Duration { minutes: u32 },
}

#[derive(Default)]
struct Inner {
    state: SleepTimerState,
    generation: u64,
    cancel: Option<Arc<Notify>>,
}

/// Manages the active sleep timer across commands, background countdown, and
/// natural track-end notifications.
#[derive(Clone, Default)]
pub struct SleepTimerHandle {
    inner: Arc<Mutex<Inner>>,
}

/// Seam so the countdown task can emit events in both the app and unit tests.
trait SleepSink: EventSink + Send + 'static {
    fn sleep_timer_changed(&self, state: SleepTimerState) -> Result<(), IpcError>;
}

impl<R: Runtime> SleepSink for AppHandle<R> {
    fn sleep_timer_changed(&self, state: SleepTimerState) -> Result<(), IpcError> {
        Ok(self.emit(SLEEP_TIMER_CHANGED, state)?)
    }
}

impl SleepTimerHandle {
    pub fn state(&self) -> SleepTimerState {
        lock(&self.inner).state
    }

    fn is_generation(&self, generation: u64) -> bool {
        lock(&self.inner).generation == generation
    }

    fn clear_if_generation(&self, generation: u64) -> bool {
        let mut inner = lock(&self.inner);
        if inner.generation != generation {
            return false;
        }
        inner.state = SleepTimerState::Off;
        inner.cancel = None;
        true
    }

    /// Cancels any active timer task without emitting (used during app shutdown).
    pub fn cancel_all(&self) {
        let mut inner = lock(&self.inner);
        inner.generation = inner.generation.wrapping_add(1);
        inner.state = SleepTimerState::Off;
        if let Some(cancel) = inner.cancel.take() {
            cancel.notify_one();
        }
    }

    /// Transitions `EndOfTrack` back to `Off` after the player paused on natural track end.
    fn finish_end_of_track(&self) -> bool {
        let mut inner = lock(&self.inner);
        if inner.state != SleepTimerState::EndOfTrack {
            return false;
        }
        inner.generation = inner.generation.wrapping_add(1);
        inner.state = SleepTimerState::Off;
        inner.cancel = None;
        true
    }

    fn apply_mode<S: SleepSink>(
        &self,
        mode: SleepTimerMode,
        player: &PlayerHandle,
        sink: S,
        fade: Duration,
    ) -> Result<SleepTimerState, IpcError> {
        let wait = match mode {
            SleepTimerMode::Off | SleepTimerMode::EndOfTrack => None,
            SleepTimerMode::Duration { minutes } => {
                if minutes == 0 || minutes > MAX_SLEEP_MINUTES {
                    return Err(IpcError::SleepTimer(format!(
                        "Sleep timer duration must be between 1 and {MAX_SLEEP_MINUTES} minutes"
                    )));
                }
                Some(Duration::from_secs(u64::from(minutes) * 60))
            }
        };

        // Cancel any previous timer or in-flight fade and restore normal volume.
        let (state, generation, cancel) = {
            let mut inner = lock(&self.inner);
            inner.generation = inner.generation.wrapping_add(1);
            if let Some(previous) = inner.cancel.take() {
                previous.notify_one();
            }
            let next_state = match mode {
                SleepTimerMode::Off => SleepTimerState::Off,
                SleepTimerMode::EndOfTrack => SleepTimerState::EndOfTrack,
                SleepTimerMode::Duration { .. } => {
                    let duration_ms = u64::try_from(wait.unwrap().as_millis()).unwrap_or(u64::MAX);
                    SleepTimerState::Until {
                        ends_at_ms: unix_now_ms().saturating_add(duration_ms),
                    }
                }
            };
            let cancel = wait.map(|_| Arc::new(Notify::new()));
            inner.state = next_state;
            inner.cancel = cancel.clone();
            (next_state, inner.generation, cancel)
        };

        player.with(|p| {
            p.restore_engine_volume();
            p.set_stop_after_track(matches!(mode, SleepTimerMode::EndOfTrack));
        });

        sink.sleep_timer_changed(state)?;

        if let (Some(wait), Some(cancel)) = (wait, cancel) {
            let handle = self.clone();
            let player = player.clone();
            tokio::spawn(run_timer(
                generation, wait, fade, cancel, handle, player, sink,
            ));
        }

        Ok(state)
    }
}

async fn run_timer<S: SleepSink>(
    generation: u64,
    wait: Duration,
    fade: Duration,
    cancel: Arc<Notify>,
    timer: SleepTimerHandle,
    player: PlayerHandle,
    sink: S,
) {
    let actual_fade = wait.min(fade);
    let pre_fade = wait.saturating_sub(actual_fade);
    if !pre_fade.is_zero() {
        tokio::select! {
            () = tokio::time::sleep(pre_fade) => {}
            () = cancel.notified() => return,
        }
    }
    if !timer.is_generation(generation) {
        return;
    }

    // Gently fade the engine volume down while playing, never touching the
    // user's saved volume setting so next launch is never muted.
    if !actual_fade.is_zero() && player.state().status == PlaybackStatus::Playing {
        let step_delay = actual_fade / FADE_STEPS;
        for step in 1..=FADE_STEPS {
            if !timer.is_generation(generation) {
                player.with(|p| p.restore_engine_volume());
                return;
            }
            let current = player.state();
            if current.status != PlaybackStatus::Playing {
                player.with(|p| p.restore_engine_volume());
                break;
            }
            let remaining = FADE_STEPS - step;
            let target = ((u32::from(current.volume) * remaining) / FADE_STEPS) as u8;
            player.with(|p| p.set_engine_volume(target));
            tokio::select! {
                () = tokio::time::sleep(step_delay) => {}
                () = cancel.notified() => {
                    player.with(|p| p.restore_engine_volume());
                    return;
                }
            }
        }
    }

    if !timer.is_generation(generation) {
        player.with(|p| p.restore_engine_volume());
        return;
    }

    let changed = player.with(|p| p.pause_for_sleep());
    if let Some(state) = changed {
        let _ = sink.player_changed(&state);
    }
    if timer.clear_if_generation(generation) {
        let _ = sink.sleep_timer_changed(SleepTimerState::Off);
    }
}

fn unix_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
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
    timer.apply_mode(mode, &player, app, FADE_DURATION)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{EngineEvent, FakeEngine, FakeTracks, PlayerPosition, PlayerState};
    use crate::catalog::SearchView;
    use crate::state::NavigationState;

    #[derive(Clone, Default)]
    struct TestSleepSink {
        player_states: Arc<Mutex<Vec<PlayerState>>>,
        timer_states: Arc<Mutex<Vec<SleepTimerState>>>,
    }

    impl EventSink for TestSleepSink {
        fn navigation_changed(&self, _: &NavigationState) -> Result<(), IpcError> {
            Ok(())
        }
        fn player_changed(&self, state: &PlayerState) -> Result<(), IpcError> {
            lock(&self.player_states).push(state.clone());
            Ok(())
        }
        fn player_position(&self, _: &PlayerPosition) -> Result<(), IpcError> {
            Ok(())
        }
        fn search_changed(&self, _: &SearchView) -> Result<(), IpcError> {
            Ok(())
        }
        fn likes_changed(&self, _: &crate::ipc::library::LikesChanged) -> Result<(), IpcError> {
            Ok(())
        }
        fn history_changed(&self, _: &crate::ipc::library::HistoryChanged) -> Result<(), IpcError> {
            Ok(())
        }
        fn playlists_changed(
            &self,
            _: &crate::ipc::playlists::PlaylistsChanged,
        ) -> Result<(), IpcError> {
            Ok(())
        }
    }

    impl SleepSink for TestSleepSink {
        fn sleep_timer_changed(&self, state: SleepTimerState) -> Result<(), IpcError> {
            lock(&self.timer_states).push(state);
            Ok(())
        }
    }

    fn playing_rig() -> (PlayerHandle, FakeEngine, TestSleepSink) {
        let engine = FakeEngine::default();
        let handle =
            PlayerHandle::with_tracks(Box::new(engine.clone()), Box::new(FakeTracks::of(3)));
        let sink = TestSleepSink::default();
        handle
            .play_list(&sink, FakeTracks::ids(3), 0, None)
            .unwrap();
        handle.open_song();
        assert_eq!(handle.state().status, PlaybackStatus::Playing);
        assert_eq!(handle.state().volume, 80);
        (handle, engine, sink)
    }

    #[tokio::test(start_paused = true)]
    async fn timed_sleep_fades_volume_pauses_and_restores_user_volume() {
        let (player, engine, sink) = playing_rig();
        let timer = SleepTimerHandle::default();

        let state = timer
            .apply_mode(
                SleepTimerMode::Duration { minutes: 1 },
                &player,
                sink.clone(),
                FADE_DURATION,
            )
            .unwrap();
        assert!(matches!(state, SleepTimerState::Until { .. }));

        // Halfway through the 3s fade (at 58.5s): engine volume is reduced,
        // but Player's logical volume stays 80.
        tokio::time::sleep(Duration::from_millis(58_500)).await;
        assert!(
            engine.fake().volume < 80,
            "expected faded volume, got {}",
            engine.fake().volume
        );
        assert_eq!(player.state().volume, 80);

        // Past the deadline: playback is paused, engine volume restored to 80, timer is Off.
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert_eq!(player.state().status, PlaybackStatus::Paused);
        assert_eq!(player.state().volume, 80);
        assert_eq!(engine.fake().volume, 80);
        assert_eq!(timer.state(), SleepTimerState::Off);

        let events = lock(&sink.timer_states).clone();
        assert_eq!(events.len(), 2);
        assert!(matches!(events[0], SleepTimerState::Until { .. }));
        assert_eq!(events[1], SleepTimerState::Off);
    }

    #[tokio::test(start_paused = true)]
    async fn cancelling_mid_fade_restores_engine_volume_and_keeps_playing() {
        let (player, engine, sink) = playing_rig();
        let timer = SleepTimerHandle::default();

        timer
            .apply_mode(
                SleepTimerMode::Duration { minutes: 1 },
                &player,
                sink.clone(),
                FADE_DURATION,
            )
            .unwrap();

        tokio::time::sleep(Duration::from_millis(58_500)).await;
        assert!(engine.fake().volume < 80);

        timer
            .apply_mode(SleepTimerMode::Off, &player, sink.clone(), FADE_DURATION)
            .unwrap();
        assert_eq!(engine.fake().volume, 80);
        assert_eq!(timer.state(), SleepTimerState::Off);

        // Advancing past the old deadline does not pause playback.
        tokio::time::sleep(Duration::from_secs(10)).await;
        assert_eq!(player.state().status, PlaybackStatus::Playing);
        assert_eq!(engine.fake().volume, 80);
    }

    #[test]
    fn end_of_track_stops_without_advancing_and_clears_timer() {
        let (player, engine, sink) = playing_rig();
        let timer = SleepTimerHandle::default();
        engine.fake().duration = Duration::from_secs(200);
        engine.fake().position = Duration::from_secs(200);

        let state = timer
            .apply_mode(
                SleepTimerMode::EndOfTrack,
                &player,
                sink.clone(),
                FADE_DURATION,
            )
            .unwrap();
        assert_eq!(state, SleepTimerState::EndOfTrack);
        assert_eq!(
            player.state().current.as_ref().unwrap().track.title,
            "Track 1"
        );

        // Natural track end pauses instead of advancing to Track 2.
        let (ended, sleep_ended) = player.with(|p| {
            let ev = p.on_engine_event(EngineEvent::Ended);
            (ev, p.take_sleep_ended())
        });
        assert!(ended.is_some());
        assert!(sleep_ended);
        assert_eq!(player.state().status, PlaybackStatus::Ended);
        assert_eq!(
            player.state().current.as_ref().unwrap().track.title,
            "Track 1"
        );
        assert!(!engine.fake().playing);
        assert_eq!(engine.fake().volume, 80);

        assert!(timer.finish_end_of_track());
        assert_eq!(timer.state(), SleepTimerState::Off);
    }

    #[test]
    fn rejects_invalid_sleep_durations() {
        let (player, _, sink) = playing_rig();
        let timer = SleepTimerHandle::default();

        assert!(
            timer
                .apply_mode(
                    SleepTimerMode::Duration { minutes: 0 },
                    &player,
                    sink.clone(),
                    FADE_DURATION,
                )
                .is_err()
        );
        assert!(
            timer
                .apply_mode(
                    SleepTimerMode::Duration { minutes: 721 },
                    &player,
                    sink,
                    FADE_DURATION,
                )
                .is_err()
        );
        assert_eq!(timer.state(), SleepTimerState::Off);
    }
}
