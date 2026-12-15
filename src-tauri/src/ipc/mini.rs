//! The mini player: the main window shrunk into a small always-on-top player
//! (cover, title and artists, previous/play/next, seek) and back again. It is
//! the same window and webview, so it costs no memory. The tray menu turns it
//! on and off; the mini player's own button gives the normal window back.
//!
//! It is never remembered: a launch always starts with the normal window, and
//! the saved window geometry stays the normal one (`window_state` ignores the
//! window's moves and sizes while the mini player is on).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, PhysicalSize, Runtime, State,
    WebviewWindow,
};

use super::window_state::Rect;
use super::{IpcError, MAIN_WINDOW};

/// Event sent when the window turns into the mini player (`true`) or back.
/// Mirrored in `src/lib/ipc/core.ts`.
pub const MINI_PLAYER_CHANGED: &str = "mini-player-changed";

/// The mini player's inner size, in logical pixels.
const MINI_WIDTH: f64 = 360.0;
const MINI_HEIGHT: f64 = 120.0;
/// The normal window's smallest size when `tauri.conf.json` names none.
const NORMAL_MIN_WIDTH: f64 = 880.0;
const NORMAL_MIN_HEIGHT: f64 = 560.0;
/// The normal window's size when there is no place to go back to.
const NORMAL_WIDTH: f64 = 1200.0;
const NORMAL_HEIGHT: f64 = 800.0;
/// The gap between the mini player and the screen's edges, in logical pixels.
const MARGIN: f64 = 24.0;

/// Where and how large the normal window was, to go back to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Normal {
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
    maximized: bool,
}

/// Whether the mini player is on, and the normal window it came from.
#[derive(Default)]
pub struct MiniPlayer {
    /// Read on every move and resize of the window, so it is not behind the lock.
    on: AtomicBool,
    normal: Mutex<Option<Normal>>,
}

impl MiniPlayer {
    pub fn is_on(&self) -> bool {
        self.on.load(Ordering::SeqCst)
    }

    /// Turns the mini player on. Answers `false` when it already was.
    fn begin(&self) -> bool {
        !self.on.swap(true, Ordering::SeqCst)
    }

    /// Keeps the normal window to go back to.
    fn remember(&self, normal: Normal) {
        *self.normal.lock().unwrap_or_else(PoisonError::into_inner) = Some(normal);
    }

    /// The normal window to go back to, while the mini player is on.
    fn normal(&self) -> Option<Normal> {
        if !self.is_on() {
            return None;
        }
        *self.normal.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Turns the mini player off and forgets the normal window. Answers
    /// `false` when it was not on.
    fn end(&self) -> bool {
        let was_on = self.on.swap(false, Ordering::SeqCst);
        self.normal
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        was_on
    }
}

/// Whether the main window is the mini player now.
pub fn is_on<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.try_state::<MiniPlayer>()
        .is_some_and(|mini| mini.is_on())
}

/// The outer position that puts a window of `width` x `height` in the
/// bottom-right corner of a screen's work area, `margin` from its edges. A
/// work area too small for that keeps the window at its top-left corner.
fn corner(work_area: Rect, width: u32, height: u32, margin: u32) -> (i32, i32) {
    let axis = |start: i32, space: u32, length: u32| {
        let free = i64::from(space) - i64::from(length) - i64::from(margin);
        let position = i64::from(start) + free.max(0);
        position.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    };
    (
        axis(work_area.x, work_area.width, width),
        axis(work_area.y, work_area.height, height),
    )
}

/// Logical pixels in physical ones, for a screen's scale.
fn physical(logical: f64, scale: f64) -> u32 {
    (logical * scale).round().clamp(0.0, f64::from(u32::MAX)) as u32
}

/// Runs one window change; a failure is logged and the rest go on.
fn try_to(what: &str, result: tauri::Result<()>) {
    if let Err(error) = result {
        tracing::warn!("mini player: could not {what}: {error}");
    }
}

/// Turns the main window into the mini player, or back, and tells the UI.
/// Answers with the mode as it now is.
pub fn set<R: Runtime>(app: &AppHandle<R>, on: bool) -> Result<bool, IpcError> {
    let (Some(window), Some(mini)) = (
        app.get_webview_window(MAIN_WINDOW),
        app.try_state::<MiniPlayer>(),
    ) else {
        return Ok(false);
    };
    if on {
        turn_on(&window, &mini)?;
    } else {
        turn_off(&window, &mini);
    }
    let now = mini.is_on();
    super::tray::mini_player_changed(app, now);
    app.emit(MINI_PLAYER_CHANGED, now)?;
    Ok(now)
}

/// Turns the mini player on when it is off, and off when it is on. The
/// window is shown first, so the tray can call it while Lumen is hidden.
pub fn toggle<R: Runtime>(app: &AppHandle<R>) -> Result<bool, IpcError> {
    super::focus_main_window(app);
    set(app, !is_on(app))
}

fn turn_on<R: Runtime>(window: &WebviewWindow<R>, mini: &MiniPlayer) -> Result<(), IpcError> {
    // From here on the window's moves and sizes are not saved.
    if !mini.begin() {
        return Ok(());
    }
    let maximized = window.is_maximized().unwrap_or(false);
    if maximized {
        try_to("unmaximize", window.unmaximize());
    }
    let normal = match (window.outer_position(), window.inner_size()) {
        (Ok(position), Ok(size)) => Normal {
            position,
            size,
            maximized,
        },
        (Err(error), _) | (_, Err(error)) => {
            mini.end();
            if maximized {
                try_to("maximize again", window.maximize());
            }
            return Err(error.into());
        }
    };
    mini.remember(normal);

    try_to("drop the title bar", window.set_decorations(false));
    try_to(
        "drop the smallest size",
        window.set_min_size(None::<LogicalSize<f64>>),
    );
    try_to("stop resizing", window.set_resizable(false));
    try_to("stop maximizing", window.set_maximizable(false));
    try_to(
        "shrink",
        window.set_size(LogicalSize::new(MINI_WIDTH, MINI_HEIGHT)),
    );
    if let Ok(Some(monitor)) = window.current_monitor() {
        let area = monitor.work_area();
        let scale = monitor.scale_factor();
        let (x, y) = corner(
            Rect {
                x: area.position.x,
                y: area.position.y,
                width: area.size.width,
                height: area.size.height,
            },
            physical(MINI_WIDTH, scale),
            physical(MINI_HEIGHT, scale),
            physical(MARGIN, scale),
        );
        try_to(
            "move to the corner",
            window.set_position(PhysicalPosition::new(x, y)),
        );
    }
    try_to("stay on top", window.set_always_on_top(true));
    Ok(())
}

/// The normal window's smallest size, as `tauri.conf.json` sets it.
fn normal_min_size<R: Runtime>(window: &WebviewWindow<R>) -> LogicalSize<f64> {
    let (width, height) = window
        .config()
        .app
        .windows
        .iter()
        .find(|config| config.label == window.label())
        .and_then(|config| config.min_width.zip(config.min_height))
        .unwrap_or((NORMAL_MIN_WIDTH, NORMAL_MIN_HEIGHT));
    LogicalSize::new(width, height)
}

fn turn_off<R: Runtime>(window: &WebviewWindow<R>, mini: &MiniPlayer) {
    if !mini.is_on() {
        return;
    }
    let normal = mini.normal();
    try_to("stop staying on top", window.set_always_on_top(false));
    try_to("bring the title bar back", window.set_decorations(true));
    try_to("allow resizing", window.set_resizable(true));
    try_to("allow maximizing", window.set_maximizable(true));
    try_to(
        "bring the smallest size back",
        window.set_min_size(Some(normal_min_size(window))),
    );
    match normal {
        Some(normal) => {
            // Place first: arriving on a screen with another scale resizes the
            // window, so the size is set where it will stay.
            try_to("restore the place", window.set_position(normal.position));
            try_to("restore the size", window.set_size(normal.size));
            if normal.maximized {
                try_to("maximize", window.maximize());
            }
        }
        None => {
            try_to(
                "restore the size",
                window.set_size(LogicalSize::new(NORMAL_WIDTH, NORMAL_HEIGHT)),
            );
            try_to("center", window.center());
        }
    }
    // Only now are the window's moves and sizes saved again.
    mini.end();
}

/// Whether the window is the mini player.
#[tauri::command]
pub fn get_mini_player(mini: State<'_, MiniPlayer>) -> bool {
    mini.is_on()
}

/// Turns the window into the mini player or back. Answers with the mode as it
/// now is. Not async, so the window changes run on the main thread.
#[tauri::command]
pub fn set_mini_player<R: Runtime>(app: AppHandle<R>, on: bool) -> Result<bool, IpcError> {
    set(&app, on)
}

/// Moves the mini player with the mouse: it has no title bar to hold.
#[tauri::command]
pub fn drag_mini_player<R: Runtime>(
    window: WebviewWindow<R>,
    mini: State<'_, MiniPlayer>,
) -> Result<(), IpcError> {
    if mini.is_on() && window.label() == MAIN_WINDOW {
        window.start_dragging()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn normal(x: i32, maximized: bool) -> Normal {
        Normal {
            position: PhysicalPosition::new(x, 40),
            size: PhysicalSize::new(1200, 800),
            maximized,
        }
    }

    #[test]
    fn it_starts_off() {
        let mini = MiniPlayer::default();
        assert!(!mini.is_on());
        assert_eq!(mini.normal(), None);
    }

    #[test]
    fn turning_it_on_keeps_the_normal_window_to_go_back_to() {
        let mini = MiniPlayer::default();
        assert!(mini.begin());
        mini.remember(normal(100, true));

        assert!(mini.is_on());
        assert_eq!(mini.normal(), Some(normal(100, true)));
    }

    #[test]
    fn turning_it_on_twice_keeps_the_first_normal_window() {
        let mini = MiniPlayer::default();
        assert!(mini.begin());
        mini.remember(normal(100, false));

        assert!(!mini.begin());
        assert_eq!(mini.normal(), Some(normal(100, false)));
    }

    #[test]
    fn turning_it_off_forgets_the_normal_window() {
        let mini = MiniPlayer::default();
        mini.begin();
        mini.remember(normal(100, false));

        assert!(mini.end());
        assert!(!mini.is_on());
        assert_eq!(mini.normal(), None);
        assert!(!mini.end());
    }

    #[test]
    fn it_can_be_turned_on_again_after_it_was_turned_off() {
        let mini = MiniPlayer::default();
        mini.begin();
        mini.remember(normal(100, false));
        mini.end();

        assert!(mini.begin());
        mini.remember(normal(300, true));
        assert_eq!(mini.normal(), Some(normal(300, true)));
    }

    const SCREEN: Rect = Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1040,
    };

    #[test]
    fn it_goes_to_the_bottom_right_corner_of_the_work_area() {
        assert_eq!(corner(SCREEN, 360, 120, 24), (1536, 896));
    }

    #[test]
    fn the_corner_is_found_on_a_screen_left_of_the_primary_one() {
        let left = Rect {
            x: -2560,
            y: -200,
            width: 2560,
            height: 1400,
        };
        assert_eq!(corner(left, 720, 240, 48), (-768, 912));
    }

    #[test]
    fn a_work_area_too_small_keeps_it_at_the_top_left() {
        let tiny = Rect {
            x: 10,
            y: 20,
            width: 300,
            height: 100,
        };
        assert_eq!(corner(tiny, 360, 120, 24), (10, 20));
    }

    #[test]
    fn logical_pixels_follow_the_screen_scale() {
        assert_eq!(physical(MINI_WIDTH, 1.0), 360);
        assert_eq!(physical(MINI_WIDTH, 1.5), 540);
        assert_eq!(physical(MINI_HEIGHT, 1.25), 150);
    }
}
