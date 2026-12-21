//! Remember and restore the main window's placement without writing on the UI thread.

use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};

use super::lock;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::Monitor;
use tauri::PhysicalPosition;
use tauri::PhysicalSize;
use tauri::{AppHandle, Manager, Runtime, WebviewWindow, Window, WindowEvent};

use super::MAIN_WINDOW;
use super::library::LibraryHandle;
use crate::library::Library;

const SETTING: &str = "window_geometry";
const SAVE_DELAY: Duration = Duration::from_millis(500);
const CLOSE_SAVE_TIMEOUT: Duration = Duration::from_secs(2);

/// The saved outer position and inner size, in physical pixels.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Geometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

impl Geometry {
    fn is_valid(self) -> bool {
        self.width > 0 && self.height > 0
    }

    fn rect(self) -> Rect {
        Rect {
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
        }
    }
}

/// A physical-pixel rectangle, used for both windows and monitors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    fn intersects(self, other: Self) -> bool {
        let left = i64::from(self.x);
        let top = i64::from(self.y);
        let right = left + i64::from(self.width);
        let bottom = top + i64::from(self.height);
        let other_left = i64::from(other.x);
        let other_top = i64::from(other.y);
        let other_right = other_left + i64::from(other.width);
        let other_bottom = other_top + i64::from(other.height);

        self.width > 0
            && self.height > 0
            && other.width > 0
            && other.height > 0
            && left < other_right
            && other_left < right
            && top < other_bottom
            && other_top < bottom
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RestorePlan {
    Saved(Geometry),
    DefaultCentered,
    CenteredOn(Rect),
}

/// Names the monitor a test run opens on, so it leaves the primary screen alone.
const TEST_SCREEN_VAR: &str = "LUMEN_TEST_SCREEN";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Launch {
    Normal,
    /// `--list`: a secondary monitor until a place has been saved.
    List,
    /// `LUMEN_TEST_SCREEN=secondary`: always a secondary monitor, nothing saved.
    TestScreen,
}

impl Launch {
    fn new(list: bool, test_screen: Option<&str>) -> Self {
        if test_screen.is_some_and(|value| value.eq_ignore_ascii_case("secondary")) {
            Self::TestScreen
        } else if list {
            Self::List
        } else {
            Self::Normal
        }
    }

    fn saves_geometry(self) -> bool {
        self != Self::TestScreen
    }
}

/// The outer position that centers a window on a monitor, which may lie at
/// negative coordinates or be smaller than the window.
fn centered_on(monitor: Rect, width: u32, height: u32) -> (i32, i32) {
    let axis = |start: i32, space: u32, length: u32| {
        let offset = (i64::from(space) - i64::from(length)) / 2;
        let position = i64::from(start) + offset;
        position.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    };
    (
        axis(monitor.x, monitor.width, width),
        axis(monitor.y, monitor.height, height),
    )
}

fn restore_plan(
    launch: Launch,
    saved: Option<Geometry>,
    monitors: &[Rect],
    primary: Option<Rect>,
) -> RestorePlan {
    let wants_secondary = match launch {
        Launch::Normal => false,
        Launch::List => saved.is_none(),
        Launch::TestScreen => true,
    };
    if wants_secondary
        && let Some(primary) = primary
        && let Some(secondary) = monitors.iter().find(|monitor| **monitor != primary)
    {
        return RestorePlan::CenteredOn(*secondary);
    }
    saved
        .filter(|_| launch != Launch::TestScreen)
        .filter(|geometry| {
            geometry.is_valid()
                && monitors
                    .iter()
                    .any(|monitor| geometry.rect().intersects(*monitor))
        })
        .map_or(RestorePlan::DefaultCentered, RestorePlan::Saved)
}

fn serialize(geometry: Geometry) -> Result<String, serde_json::Error> {
    serde_json::to_string(&geometry)
}

fn parse(value: &str) -> Option<Geometry> {
    serde_json::from_str::<Geometry>(value)
        .ok()
        .filter(|geometry| geometry.is_valid())
}

#[derive(Default)]
struct Debouncer {
    deadline: Option<Duration>,
}

impl Debouncer {
    fn record(&mut self, now: Duration) {
        self.deadline = Some(now + SAVE_DELAY);
    }

    fn should_save(&mut self, now: Duration) -> bool {
        if self.deadline.is_some_and(|deadline| now >= deadline) {
            self.deadline = None;
            true
        } else {
            false
        }
    }

    fn wait_for(&self, now: Duration) -> Option<Duration> {
        self.deadline.map(|deadline| deadline.saturating_sub(now))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct WindowSnapshot {
    rect: Rect,
    maximized: bool,
    minimized: bool,
    /// Fullscreen bounds are the monitor's, never the window's own place.
    fullscreen: bool,
}

#[derive(Default)]
struct GeometryTracker {
    restored: Option<Geometry>,
    /// Whether the window was maximized when last seen in a normal state, so a
    /// close during fullscreen still opens maximized again.
    maximized: bool,
}

impl GeometryTracker {
    fn seeded(geometry: Geometry) -> Self {
        Self {
            restored: Some(geometry),
            maximized: geometry.maximized,
        }
    }

    /// Tracks the normal rectangle separately so maximizing never replaces its size.
    fn observe(&mut self, snapshot: WindowSnapshot) -> Option<Geometry> {
        // A minimized or fullscreen window has no place of its own to save.
        if snapshot.minimized || snapshot.fullscreen {
            return None;
        }
        self.maximized = snapshot.maximized;

        if snapshot.maximized {
            return self.restored.map(|mut geometry| {
                geometry.maximized = true;
                geometry
            });
        }

        let geometry = Geometry {
            x: snapshot.rect.x,
            y: snapshot.rect.y,
            width: snapshot.rect.width,
            height: snapshot.rect.height,
            maximized: false,
        };
        if geometry.is_valid() {
            self.restored = Some(geometry);
            Some(geometry)
        } else {
            None
        }
    }

    fn current(&self) -> Option<Geometry> {
        self.restored.map(|mut geometry| {
            geometry.maximized = self.maximized;
            geometry
        })
    }
}

#[derive(Debug)]
enum Command {
    Update(Geometry),
    Flush(Geometry, Sender<()>),
}

struct WindowStateWriter {
    commands: Sender<Command>,
    tracker: Mutex<GeometryTracker>,
}

impl WindowStateWriter {
    fn record(&self, snapshot: WindowSnapshot) {
        let geometry = lock(&self.tracker).observe(snapshot);
        if let Some(geometry) = geometry {
            let _ = self.commands.send(Command::Update(geometry));
        }
    }

    fn flush(&self, snapshot: Option<WindowSnapshot>) {
        let mut tracker = lock(&self.tracker);
        // What was seen says whether the window is maximized; the tracker
        // alone holds only the normal rectangle.
        let observed = snapshot.and_then(|snapshot| tracker.observe(snapshot));
        if let Some(geometry) = observed.or_else(|| tracker.current()) {
            let (reply, result) = mpsc::channel();
            if self.commands.send(Command::Flush(geometry, reply)).is_ok()
                && result.recv_timeout(CLOSE_SAVE_TIMEOUT).is_err()
            {
                tracing::warn!("saving the window geometry on close timed out");
            }
        }
    }
}

/// Restores the hidden main window, starts its settings writer, then shows it.
pub fn restore_and_start<R: Runtime>(app: &AppHandle<R>, list: bool) -> Result<(), tauri::Error> {
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return Ok(());
    };

    let library = app
        .try_state::<LibraryHandle>()
        .and_then(|handle| handle.library().ok().cloned());
    let saved = library
        .as_ref()
        .and_then(|library| match library.setting(SETTING) {
            Ok(value) => value.as_deref().and_then(parse),
            Err(error) => {
                tracing::warn!("could not read saved window geometry: {error}");
                None
            }
        });
    let monitors = window
        .available_monitors()
        .unwrap_or_default()
        .iter()
        .map(monitor_rect)
        .collect::<Vec<_>>();
    let primary = window
        .primary_monitor()
        .ok()
        .flatten()
        .map(|monitor| monitor_rect(&monitor));
    let test_screen = std::env::var(TEST_SCREEN_VAR).ok();
    let launch = Launch::new(list, test_screen.as_deref());

    let restored = match restore_plan(launch, saved, &monitors, primary) {
        RestorePlan::Saved(geometry) => {
            if let Err(error) = window.set_size(PhysicalSize::new(geometry.width, geometry.height))
            {
                tracing::warn!("could not restore the window size: {error}");
            }
            if let Err(error) = window.set_position(PhysicalPosition::new(geometry.x, geometry.y)) {
                tracing::warn!("could not restore the window position: {error}");
            }
            if geometry.maximized
                && let Err(error) = window.maximize()
            {
                tracing::warn!("could not restore the maximized window state: {error}");
            }
            Some(geometry)
        }
        RestorePlan::DefaultCentered => {
            if let Err(error) = window.center() {
                tracing::warn!("could not center the default window: {error}");
            }
            unmaximized_geometry(&window)
        }
        RestorePlan::CenteredOn(monitor) => {
            // Twice: a monitor with another scale resizes the window on arrival.
            for _ in 0..2 {
                center_on(&window, monitor);
            }
            unmaximized_geometry(&window)
        }
    };

    if launch.saves_geometry()
        && let (Some(library), Some(initial)) = (library, restored)
        && let Some(commands) = start_writer(library)
    {
        app.manage(WindowStateWriter {
            commands,
            tracker: Mutex::new(GeometryTracker::seeded(initial)),
        });
    }

    window.show()
}

fn monitor_rect(monitor: &Monitor) -> Rect {
    let position = monitor.position();
    let size = monitor.size();
    Rect {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
    }
}

fn center_on<R: Runtime>(window: &WebviewWindow<R>, monitor: Rect) {
    let result = window.outer_size().and_then(|size| {
        let (x, y) = centered_on(monitor, size.width, size.height);
        window.set_position(PhysicalPosition::new(x, y))
    });
    if let Err(error) = result {
        tracing::warn!("could not center the window on the test monitor: {error}");
    }
}

fn unmaximized_geometry<R: Runtime>(window: &WebviewWindow<R>) -> Option<Geometry> {
    snapshot(&window.as_ref().window()).map(|snapshot| Geometry {
        x: snapshot.rect.x,
        y: snapshot.rect.y,
        width: snapshot.rect.width,
        height: snapshot.rect.height,
        maximized: false,
    })
}

fn start_writer(library: std::sync::Arc<Library>) -> Option<Sender<Command>> {
    let (commands, receiver) = mpsc::channel();
    std::thread::Builder::new()
        .name("lumen-window-state".to_owned())
        .spawn(move || writer_loop(library, receiver))
        .map(|_| commands)
        .map_err(|error| tracing::warn!("could not start the window geometry writer: {error}"))
        .ok()
}

fn writer_loop(library: std::sync::Arc<Library>, receiver: Receiver<Command>) {
    let started = Instant::now();
    let mut pending = None;
    let mut debounce = Debouncer::default();

    loop {
        let message = match debounce.wait_for(started.elapsed()) {
            Some(wait) => match receiver.recv_timeout(wait) {
                Ok(command) => Some(command),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => {
                    if let Some(geometry) = pending.take() {
                        save(&library, geometry);
                    }
                    return;
                }
            },
            None => match receiver.recv() {
                Ok(command) => Some(command),
                Err(_) => return,
            },
        };

        if let Some(command) = message {
            match command {
                Command::Update(geometry) => {
                    pending = Some(geometry);
                    debounce.record(started.elapsed());
                }
                Command::Flush(geometry, reply) => {
                    pending = Some(geometry);
                    if let Some(geometry) = pending.take() {
                        save(&library, geometry);
                    }
                    debounce = Debouncer::default();
                    let _ = reply.send(());
                }
            }
        } else if debounce.should_save(started.elapsed())
            && let Some(geometry) = pending.take()
        {
            save(&library, geometry);
        }
    }
}

fn save(library: &Library, geometry: Geometry) {
    match serialize(geometry) {
        Ok(value) => {
            if let Err(error) = library.set_setting(SETTING, &value) {
                tracing::warn!("could not save window geometry: {error}");
            }
        }
        Err(error) => tracing::warn!("could not serialize window geometry: {error}"),
    }
}

fn snapshot<R: Runtime>(window: &Window<R>) -> Option<WindowSnapshot> {
    let position = window.outer_position().ok()?;
    let size = window.inner_size().ok()?;
    Some(WindowSnapshot {
        rect: Rect {
            x: position.x,
            y: position.y,
            width: size.width,
            height: size.height,
        },
        maximized: window.is_maximized().unwrap_or(false),
        minimized: window.is_minimized().unwrap_or(false),
        fullscreen: window.is_fullscreen().unwrap_or(false),
    })
}

/// The geometry worth saving: none while the window is the mini player, so the
/// saved geometry stays the normal window's.
fn normal_only(mini: bool, snapshot: Option<WindowSnapshot>) -> Option<WindowSnapshot> {
    snapshot.filter(|_| !mini)
}

/// Synchronously saves the main window's latest geometry, for an exit that
/// sends no `CloseRequested` (Quit from the tray menu).
pub fn flush_main<R: Runtime>(app: &AppHandle<R>) {
    if let Some(writer) = app.try_state::<WindowStateWriter>() {
        // The mini player's place is never saved: the last normal one is.
        let snapshot = app
            .get_webview_window(MAIN_WINDOW)
            .and_then(|window| snapshot(&window.as_ref().window()));
        writer.flush(normal_only(super::mini::is_on(app), snapshot));
    }
}

/// Records move/resize events and synchronously flushes the latest geometry on close.
/// While the window is the mini player, its place and size are not recorded,
/// so the saved geometry stays the normal window's.
pub fn on_window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    if window.label() != MAIN_WINDOW {
        return;
    }
    let mini = super::mini::is_on(window.app_handle());

    match event {
        WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
            if let Some(writer) = window.app_handle().try_state::<WindowStateWriter>()
                && let Some(snapshot) = normal_only(mini, snapshot(window))
            {
                writer.record(snapshot);
            }
        }
        WindowEvent::CloseRequested { .. } => {
            if let Some(writer) = window.app_handle().try_state::<WindowStateWriter>() {
                writer.flush(normal_only(mini, snapshot(window)));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Debouncer, Geometry, GeometryTracker, Launch, Rect, RestorePlan, WindowSnapshot,
        centered_on, normal_only, parse, restore_plan, serialize,
    };
    use std::time::Duration;

    fn geometry(x: i32, y: i32, width: u32, height: u32, maximized: bool) -> Geometry {
        Geometry {
            x,
            y,
            width,
            height,
            maximized,
        }
    }

    #[test]
    fn a_burst_of_events_collapses_into_one_debounced_save() {
        let mut debounce = Debouncer::default();
        let mut saves = 0;
        for event_at in [0, 100, 300, 450].map(Duration::from_millis) {
            debounce.record(event_at);
            assert!(!debounce.should_save(event_at));
        }

        assert!(!debounce.should_save(Duration::from_millis(949)));
        if debounce.should_save(Duration::from_millis(950)) {
            saves += 1;
        }
        if debounce.should_save(Duration::from_millis(1450)) {
            saves += 1;
        }
        assert_eq!(saves, 1);
    }

    #[test]
    fn an_off_screen_saved_rectangle_falls_back_to_the_default_centered_window() {
        let saved = geometry(-3000, 80, 1200, 800, false);
        let monitor = Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        };

        assert_eq!(
            restore_plan(Launch::Normal, Some(saved), &[monitor], Some(monitor)),
            RestorePlan::DefaultCentered
        );
    }

    #[test]
    fn maximizing_keeps_the_restored_size_and_position() {
        let restored = geometry(100, 150, 1000, 700, false);
        let mut tracker = GeometryTracker::seeded(restored);
        let saved = tracker
            .observe(WindowSnapshot {
                rect: Rect {
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080,
                },
                maximized: true,
                minimized: false,
                fullscreen: false,
            })
            .unwrap();

        assert_eq!(saved, geometry(100, 150, 1000, 700, true));
    }

    #[test]
    fn a_window_quit_while_maximized_opens_maximized_again() {
        let (library, _) = crate::library::testing::memory();
        let library = std::sync::Arc::new(library);
        let restored = geometry(100, 150, 1000, 700, false);
        let writer = super::WindowStateWriter {
            commands: super::start_writer(std::sync::Arc::clone(&library)).unwrap(),
            tracker: std::sync::Mutex::new(GeometryTracker::seeded(restored)),
        };
        let maximized = WindowSnapshot {
            rect: PRIMARY,
            maximized: true,
            minimized: false,
            fullscreen: false,
        };

        writer.record(maximized);
        writer.flush(Some(maximized));

        let reloaded = parse(&library.setting(super::SETTING).unwrap().unwrap());
        assert_eq!(
            restore_plan(Launch::Normal, reloaded, &[PRIMARY], Some(PRIMARY)),
            RestorePlan::Saved(geometry(100, 150, 1000, 700, true))
        );
    }

    #[test]
    fn minimized_windows_are_not_saved_or_allowed_to_replace_the_restored_geometry() {
        let restored = geometry(100, 150, 1000, 700, false);
        let mut tracker = GeometryTracker::seeded(restored);
        assert_eq!(
            tracker.observe(WindowSnapshot {
                rect: Rect {
                    x: -32000,
                    y: -32000,
                    width: 0,
                    height: 0,
                },
                maximized: false,
                minimized: true,
                fullscreen: false,
            }),
            None
        );
        assert_eq!(tracker.current(), Some(restored));
    }

    #[test]
    fn fullscreen_bounds_never_replace_the_normal_geometry() {
        let restored = geometry(100, 150, 1000, 700, false);
        let mut tracker = GeometryTracker::seeded(restored);
        let fullscreen = WindowSnapshot {
            rect: PRIMARY,
            maximized: false,
            minimized: false,
            fullscreen: true,
        };

        assert_eq!(tracker.observe(fullscreen), None);
        assert_eq!(tracker.current(), Some(restored));
        // Leaving fullscreen records the normal rectangle again.
        let back = WindowSnapshot {
            rect: Rect {
                x: 120,
                y: 160,
                width: 900,
                height: 600,
            },
            fullscreen: false,
            ..fullscreen
        };
        assert_eq!(
            tracker.observe(back),
            Some(geometry(120, 160, 900, 600, false))
        );
    }

    #[test]
    fn a_window_quit_in_fullscreen_saves_the_normal_geometry_and_keeps_maximized() {
        let (library, _) = crate::library::testing::memory();
        let library = std::sync::Arc::new(library);
        let restored = geometry(100, 150, 1000, 700, false);
        let writer = super::WindowStateWriter {
            commands: super::start_writer(std::sync::Arc::clone(&library)).unwrap(),
            tracker: std::sync::Mutex::new(GeometryTracker::seeded(restored)),
        };
        let maximized = WindowSnapshot {
            rect: PRIMARY,
            maximized: true,
            minimized: false,
            fullscreen: false,
        };
        let fullscreen = WindowSnapshot {
            fullscreen: true,
            ..maximized
        };

        writer.record(maximized);
        writer.record(fullscreen);
        writer.flush(Some(fullscreen));

        let saved = parse(&library.setting(super::SETTING).unwrap().unwrap());
        assert_eq!(saved, Some(geometry(100, 150, 1000, 700, true)));
    }

    #[test]
    fn geometry_settings_round_trip_and_reject_empty_sizes() {
        let original = geometry(-100, 20, 1280, 720, true);
        assert_eq!(parse(&serialize(original).unwrap()), Some(original));
        assert_eq!(
            parse(r#"{"x":0,"y":0,"width":0,"height":720,"maximized":false}"#),
            None
        );
    }

    const PRIMARY: Rect = Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };
    const LEFT: Rect = Rect {
        x: -1920,
        y: 3,
        width: 1920,
        height: 1080,
    };
    const RIGHT: Rect = Rect {
        x: 1920,
        y: 0,
        width: 2560,
        height: 1440,
    };

    #[test]
    fn a_list_run_without_saved_geometry_opens_on_a_secondary_monitor_left_of_the_primary() {
        assert_eq!(
            restore_plan(Launch::List, None, &[PRIMARY, LEFT], Some(PRIMARY)),
            RestorePlan::CenteredOn(LEFT)
        );
        assert_eq!(centered_on(LEFT, 1200, 800), (-1560, 143));
    }

    #[test]
    fn a_secondary_monitor_right_of_the_primary_is_used_even_when_listed_first() {
        assert_eq!(
            restore_plan(Launch::List, None, &[RIGHT, PRIMARY], Some(PRIMARY)),
            RestorePlan::CenteredOn(RIGHT)
        );
        assert_eq!(centered_on(RIGHT, 1200, 800), (2600, 320));
    }

    #[test]
    fn a_window_larger_than_the_monitor_overhangs_both_sides_without_underflow() {
        assert_eq!(centered_on(LEFT, 2020, 1180), (-1970, -47));
    }

    #[test]
    fn one_monitor_or_an_unknown_primary_falls_back_to_the_default_centered_window() {
        for launch in [Launch::List, Launch::TestScreen] {
            assert_eq!(
                restore_plan(launch, None, &[PRIMARY], Some(PRIMARY)),
                RestorePlan::DefaultCentered
            );
            assert_eq!(
                restore_plan(launch, None, &[PRIMARY, LEFT], None),
                RestorePlan::DefaultCentered
            );
        }
    }

    #[test]
    fn a_list_run_with_saved_geometry_restores_it() {
        let saved = geometry(100, 150, 1000, 700, false);
        assert_eq!(
            restore_plan(Launch::List, Some(saved), &[PRIMARY, LEFT], Some(PRIMARY)),
            RestorePlan::Saved(saved)
        );
    }

    #[test]
    fn the_test_screen_override_ignores_saved_geometry_and_never_saves() {
        let saved = geometry(100, 150, 1000, 700, true);
        assert_eq!(
            restore_plan(
                Launch::TestScreen,
                Some(saved),
                &[PRIMARY, LEFT],
                Some(PRIMARY)
            ),
            RestorePlan::CenteredOn(LEFT)
        );
        assert_eq!(
            restore_plan(Launch::TestScreen, Some(saved), &[PRIMARY], Some(PRIMARY)),
            RestorePlan::DefaultCentered
        );
        assert!(!Launch::TestScreen.saves_geometry());
        assert!(Launch::List.saves_geometry());
        assert!(Launch::Normal.saves_geometry());
    }

    #[test]
    fn the_environment_variable_selects_the_test_screen_in_any_case() {
        assert_eq!(Launch::new(false, Some("secondary")), Launch::TestScreen);
        assert_eq!(Launch::new(true, Some("SeCoNdArY")), Launch::TestScreen);
        assert_eq!(Launch::new(true, Some("primary")), Launch::List);
        assert_eq!(Launch::new(true, None), Launch::List);
        assert_eq!(Launch::new(false, Some("")), Launch::Normal);
        assert_eq!(Launch::new(false, None), Launch::Normal);
    }

    #[test]
    fn a_normal_launch_is_unchanged_with_a_second_monitor() {
        let saved = geometry(100, 150, 1000, 700, false);
        let monitors = [PRIMARY, LEFT];
        assert_eq!(
            restore_plan(Launch::Normal, None, &monitors, Some(PRIMARY)),
            RestorePlan::DefaultCentered
        );
        assert_eq!(
            restore_plan(Launch::Normal, Some(saved), &monitors, Some(PRIMARY)),
            RestorePlan::Saved(saved)
        );
    }

    #[test]
    fn the_mini_player_geometry_is_never_saved() {
        let snapshot = WindowSnapshot {
            rect: Rect {
                x: 10,
                y: 20,
                width: 360,
                height: 120,
            },
            maximized: false,
            minimized: false,
            fullscreen: false,
        };
        assert_eq!(normal_only(true, Some(snapshot)), None);
        assert_eq!(normal_only(false, Some(snapshot)), Some(snapshot));
        assert_eq!(normal_only(false, None), None);
    }
}
