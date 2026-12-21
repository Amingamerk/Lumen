//! The main window has no Windows title bar, so the UI draws its own caption
//! buttons and drag areas and asks Rust to act on them. The webview needs no
//! window permissions for this.

use std::sync::atomic::{AtomicBool, Ordering};

use tauri::{Emitter, Manager, Runtime, State, WebviewWindow, Window, WindowEvent};

use super::mini::MiniPlayer;
use super::{IpcError, MAIN_WINDOW};

/// Event sent when the main window is maximized (`true`) or restored.
/// Mirrored in `src/lib/ipc/window.ts`.
pub const MAXIMIZED_CHANGED: &str = "window-maximized-changed";

/// Event sent when the main window enters (`true`) or leaves fullscreen.
/// Mirrored in `src/lib/ipc/window.ts`.
pub const FULLSCREEN_CHANGED: &str = "window-fullscreen-changed";

/// The fullscreen state the UI was last told.
#[derive(Default)]
pub struct Fullscreen(AtomicBool);

impl Fullscreen {
    /// Keeps `now`; answers it only when it differs from what was kept.
    fn changed(&self, now: bool) -> Option<bool> {
        (self.0.swap(now, Ordering::SeqCst) != now).then_some(now)
    }

    /// Records the window's actual state without emitting.
    fn sync(&self, now: bool) {
        self.0.store(now, Ordering::SeqCst);
    }
}

/// The maximized state the UI was last told.
#[derive(Default)]
pub struct Maximized(AtomicBool);

impl Maximized {
    /// Keeps `now`; answers it only when it differs from what was kept.
    fn changed(&self, now: bool) -> Option<bool> {
        (self.0.swap(now, Ordering::SeqCst) != now).then_some(now)
    }

    /// What a resize changed. A minimized window says it is not maximized,
    /// though restoring it brings the maximized size back, so it says nothing.
    fn resized(&self, minimized: bool, maximized: bool) -> Option<bool> {
        if minimized {
            return None;
        }
        self.changed(maximized)
    }

    /// Records the window's actual state without emitting, so a window that
    /// started maximized still reports its next restore as a change.
    fn sync(&self, now: bool) {
        self.0.store(now, Ordering::SeqCst);
    }
}

/// Whether a window control from the window `label` acts. Only the main window
/// has them, and the mini player has none.
fn acts(label: &str, mini: bool) -> bool {
    label == MAIN_WINDOW && !mini
}

fn emit_if_changed<R: Runtime>(app: &tauri::AppHandle<R>, state: &Maximized, now: bool) {
    if let Some(now) = state.changed(now) {
        emit(app, now);
    }
}

fn emit<R: Runtime>(app: &tauri::AppHandle<R>, maximized: bool) {
    if let Err(error) = app.emit(MAXIMIZED_CHANGED, maximized) {
        tracing::warn!("could not say the window was maximized or restored: {error}");
    }
}

fn emit_fullscreen<R: Runtime>(app: &tauri::AppHandle<R>, fullscreen: bool) {
    if let Err(error) = app.emit(FULLSCREEN_CHANGED, fullscreen) {
        tracing::warn!("could not say the window entered or left fullscreen: {error}");
    }
}

/// The window calls `exit_fullscreen` needs, so a fake can stand in for a window.
trait FullscreenControl {
    fn fullscreen(&self) -> tauri::Result<bool>;
    fn set_fullscreen_to(&self, on: bool) -> tauri::Result<()>;
}

impl<R: Runtime> FullscreenControl for WebviewWindow<R> {
    fn fullscreen(&self) -> tauri::Result<bool> {
        self.is_fullscreen()
    }

    fn set_fullscreen_to(&self, on: bool) -> tauri::Result<()> {
        self.set_fullscreen(on)
    }
}

/// Takes a fullscreen window out of fullscreen and keeps the state to match.
/// Answers `true` when it left fullscreen, so the caller tells the UI.
fn exit_fullscreen<W: FullscreenControl>(window: &W, state: &Fullscreen) -> bool {
    if !window.fullscreen().unwrap_or(false) {
        return false;
    }
    if let Err(error) = window.set_fullscreen_to(false) {
        tracing::warn!("could not leave fullscreen: {error}");
        return false;
    }
    state.sync(false);
    true
}

/// Leaves fullscreen when the window is in it (the mini player cannot be
/// fullscreen) and tells the UI.
pub(super) fn leave_fullscreen<R: Runtime>(window: &WebviewWindow<R>) {
    let app = window.app_handle();
    let Some(state) = app.try_state::<Fullscreen>() else {
        return;
    };
    if exit_fullscreen(window, &state) {
        emit_fullscreen(app, false);
    }
}

/// Tells the UI when a resize maximized, restored or fullscreened the main window.
pub fn on_window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    if window.label() != MAIN_WINDOW || !matches!(event, WindowEvent::Resized(_)) {
        return;
    }
    if let Some(fullscreen) = window.app_handle().try_state::<Fullscreen>() {
        let now = window.is_fullscreen().unwrap_or(false);
        if let Some(now) = fullscreen.changed(now) {
            emit_fullscreen(window.app_handle(), now);
        }
        // A fullscreen window fills the screen without being maximized.
        if now {
            return;
        }
    }
    let Some(state) = window.app_handle().try_state::<Maximized>() else {
        return;
    };
    let now = state.resized(
        window.is_minimized().unwrap_or(false),
        window.is_maximized().unwrap_or(false),
    );
    if let Some(now) = now {
        emit(window.app_handle(), now);
    }
}

#[tauri::command]
pub fn minimize_window<R: Runtime>(
    window: WebviewWindow<R>,
    mini: State<'_, MiniPlayer>,
) -> Result<(), IpcError> {
    if acts(window.label(), mini.is_on()) {
        window.minimize()?;
    }
    Ok(())
}

#[tauri::command]
pub fn toggle_maximize_window<R: Runtime>(
    window: WebviewWindow<R>,
    mini: State<'_, MiniPlayer>,
    state: State<'_, Maximized>,
) -> Result<(), IpcError> {
    if acts(window.label(), mini.is_on()) {
        let was_maximized = window.is_maximized()?;
        state.sync(was_maximized);
        if was_maximized {
            window.unmaximize()?;
        } else {
            window.maximize()?;
        }
        emit_if_changed(
            window.app_handle(),
            &state,
            window.is_maximized().unwrap_or(!was_maximized),
        );
    }
    Ok(())
}

/// Asks the window to close as the system's button would, so `CloseRequested`
/// still fires and close-to-tray keeps working.
#[tauri::command]
pub fn close_window<R: Runtime>(
    window: WebviewWindow<R>,
    mini: State<'_, MiniPlayer>,
) -> Result<(), IpcError> {
    if acts(window.label(), mini.is_on()) {
        window.close()?;
    }
    Ok(())
}

/// Moves the window with the mouse, from a press on a drag area.
#[tauri::command]
pub fn start_window_drag<R: Runtime>(
    window: WebviewWindow<R>,
    mini: State<'_, MiniPlayer>,
) -> Result<(), IpcError> {
    if acts(window.label(), mini.is_on()) {
        window.start_dragging()?;
    }
    Ok(())
}

/// Enters or leaves fullscreen. The saved window place is never touched by it:
/// see `window_state`.
#[tauri::command]
pub fn set_window_fullscreen<R: Runtime>(
    window: WebviewWindow<R>,
    mini: State<'_, MiniPlayer>,
    state: State<'_, Fullscreen>,
    fullscreen: bool,
) -> Result<(), IpcError> {
    if acts(window.label(), mini.is_on()) {
        window.set_fullscreen(fullscreen)?;
        if let Some(now) = state.changed(window.is_fullscreen().unwrap_or(fullscreen)) {
            emit_fullscreen(window.app_handle(), now);
        }
    }
    Ok(())
}

#[tauri::command]
pub fn is_window_fullscreen<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, Fullscreen>,
) -> Result<bool, IpcError> {
    if window.label() != MAIN_WINDOW {
        return Ok(false);
    }
    let fullscreen = window.is_fullscreen()?;
    state.sync(fullscreen);
    Ok(fullscreen)
}

#[tauri::command]
pub fn is_window_maximized<R: Runtime>(
    window: WebviewWindow<R>,
    state: State<'_, Maximized>,
) -> Result<bool, IpcError> {
    if window.label() != MAIN_WINDOW {
        return Ok(false);
    }
    let maximized = window.is_maximized()?;
    state.sync(maximized);
    Ok(maximized)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_change_of_the_maximized_state_is_told() {
        let state = Maximized::default();
        assert_eq!(state.changed(false), None);
        assert_eq!(state.changed(true), Some(true));
        assert_eq!(state.changed(true), None);
        assert_eq!(state.changed(false), Some(false));
    }

    #[test]
    fn only_a_change_of_the_fullscreen_state_is_told() {
        let state = Fullscreen::default();
        assert_eq!(state.changed(false), None);
        assert_eq!(state.changed(true), Some(true));
        assert_eq!(state.changed(true), None);
        assert_eq!(state.changed(false), Some(false));
    }

    #[test]
    fn syncing_fullscreen_reports_the_next_change_only() {
        let state = Fullscreen::default();
        state.sync(true);
        assert_eq!(state.changed(true), None);
        assert_eq!(state.changed(false), Some(false));
    }

    /// A window that records what was asked of it.
    struct FakeWindow {
        fullscreen: std::cell::Cell<bool>,
        fails: bool,
    }

    impl FullscreenControl for FakeWindow {
        fn fullscreen(&self) -> tauri::Result<bool> {
            Ok(self.fullscreen.get())
        }

        fn set_fullscreen_to(&self, on: bool) -> tauri::Result<()> {
            if self.fails {
                return Err(tauri::Error::WindowNotFound);
            }
            self.fullscreen.set(on);
            Ok(())
        }
    }

    #[test]
    fn leaving_fullscreen_for_the_mini_player_syncs_the_state_and_asks_to_tell_the_ui() {
        let window = FakeWindow {
            fullscreen: std::cell::Cell::new(true),
            fails: false,
        };
        let state = Fullscreen::default();
        state.sync(true);

        assert!(exit_fullscreen(&window, &state));
        assert!(!window.fullscreen.get());
        // The UI is told once by the caller, so the state already says "not
        // fullscreen" and a later resize event stays quiet.
        assert_eq!(state.changed(false), None);
    }

    #[test]
    fn a_window_that_is_not_fullscreen_is_left_alone() {
        let window = FakeWindow {
            fullscreen: std::cell::Cell::new(false),
            fails: false,
        };
        let state = Fullscreen::default();

        assert!(!exit_fullscreen(&window, &state));
        assert!(!window.fullscreen.get());
    }

    #[test]
    fn a_failed_exit_from_fullscreen_tells_nobody() {
        let window = FakeWindow {
            fullscreen: std::cell::Cell::new(true),
            fails: true,
        };
        let state = Fullscreen::default();
        state.sync(true);

        assert!(!exit_fullscreen(&window, &state));
        assert_eq!(state.changed(true), None);
    }

    #[test]
    fn the_fullscreen_event_name_matches_the_frontend() {
        assert_eq!(FULLSCREEN_CHANGED, "window-fullscreen-changed");
        assert!(include_str!("../../../src/lib/ipc/window.ts").contains(FULLSCREEN_CHANGED));
    }

    #[test]
    fn syncing_a_startup_maximized_window_reports_the_next_restore() {
        let state = Maximized::default();
        state.sync(true);
        assert_eq!(state.changed(true), None);
        assert_eq!(state.changed(false), Some(false));
    }

    #[test]
    fn minimizing_a_maximized_window_keeps_it_maximized_for_the_ui() {
        let state = Maximized::default();
        state.sync(true);
        // Windows calls a minimized window not maximized.
        assert_eq!(state.resized(true, false), None);
        assert_eq!(state.resized(false, true), None);
        assert_eq!(state.resized(false, false), Some(false));
    }

    #[test]
    fn only_the_normal_main_window_is_controlled() {
        assert!(acts(MAIN_WINDOW, false));
        assert!(!acts(MAIN_WINDOW, true));
        assert!(!acts("login", false));
    }

    #[test]
    fn the_main_window_is_borderless_and_gets_no_window_permission() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
        let main = &config["app"]["windows"][0];
        assert_eq!(main["decorations"], false);
        assert_eq!(main["shadow"], true);
        assert_eq!(main["minWidth"], 880);
        assert_eq!(main["minHeight"], 560);

        let capability: serde_json::Value =
            serde_json::from_str(include_str!("../../capabilities/default.json")).unwrap();
        assert_eq!(
            capability["permissions"],
            serde_json::json!(["core:event:allow-listen", "core:event:allow-unlisten"])
        );
    }
}
