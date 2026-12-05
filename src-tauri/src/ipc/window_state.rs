//! Remember and restore the main window's placement without writing on the UI thread.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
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
}

fn restore_plan(saved: Option<Geometry>, monitors: &[Rect]) -> RestorePlan {
    saved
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

#[derive(Clone, Copy, Debug)]
struct WindowSnapshot {
    rect: Rect,
    maximized: bool,
    minimized: bool,
}

#[derive(Default)]
struct GeometryTracker {
    restored: Option<Geometry>,
}

impl GeometryTracker {
    fn seeded(geometry: Geometry) -> Self {
        Self {
            restored: Some(geometry),
        }
    }

    /// Tracks the normal rectangle separately so maximizing never replaces its size.
    fn observe(&mut self, snapshot: WindowSnapshot) -> Option<Geometry> {
        if snapshot.minimized {
            return None;
        }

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
        self.restored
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
        if let Some(snapshot) = snapshot {
            let _ = tracker.observe(snapshot);
        }
        if let Some(geometry) = tracker.current() {
            let (reply, result) = mpsc::channel();
            if self.commands.send(Command::Flush(geometry, reply)).is_ok()
                && result.recv_timeout(CLOSE_SAVE_TIMEOUT).is_err()
            {
                tracing::warn!("saving the window geometry on close timed out");
            }
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Restores the hidden main window, starts its settings writer, then shows it.
pub fn restore_and_start<R: Runtime>(app: &AppHandle<R>) -> Result<(), tauri::Error> {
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
        .into_iter()
        .map(|monitor| {
            let position = monitor.position();
            let size = monitor.size();
            Rect {
                x: position.x,
                y: position.y,
                width: size.width,
                height: size.height,
            }
        })
        .collect::<Vec<_>>();

    let restored = match restore_plan(saved, &monitors) {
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
            snapshot_webview(&window).map(|snapshot| Geometry {
                x: snapshot.rect.x,
                y: snapshot.rect.y,
                width: snapshot.rect.width,
                height: snapshot.rect.height,
                maximized: false,
            })
        }
    };

    if let (Some(library), Some(initial)) = (library, restored)
        && let Some(commands) = start_writer(library)
    {
        app.manage(WindowStateWriter {
            commands,
            tracker: Mutex::new(GeometryTracker::seeded(initial)),
        });
    }

    window.show()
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
    Some(make_snapshot(
        position,
        size,
        window.is_maximized().unwrap_or(false),
        window.is_minimized().unwrap_or(false),
    ))
}

fn snapshot_webview<R: Runtime>(window: &WebviewWindow<R>) -> Option<WindowSnapshot> {
    let position = window.outer_position().ok()?;
    let size = window.inner_size().ok()?;
    Some(make_snapshot(
        position,
        size,
        window.is_maximized().unwrap_or(false),
        window.is_minimized().unwrap_or(false),
    ))
}

fn make_snapshot(
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
    maximized: bool,
    minimized: bool,
) -> WindowSnapshot {
    WindowSnapshot {
        rect: Rect {
            x: position.x,
            y: position.y,
            width: size.width,
            height: size.height,
        },
        maximized,
        minimized,
    }
}

/// Records move/resize events and synchronously flushes the latest geometry on close.
pub fn on_window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    if window.label() != MAIN_WINDOW {
        return;
    }

    match event {
        WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
            if let Some(writer) = window.app_handle().try_state::<WindowStateWriter>()
                && let Some(snapshot) = snapshot(window)
            {
                writer.record(snapshot);
            }
        }
        WindowEvent::CloseRequested { .. } => {
            if let Some(writer) = window.app_handle().try_state::<WindowStateWriter>() {
                writer.flush(snapshot(window));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Debouncer, Geometry, GeometryTracker, Rect, RestorePlan, WindowSnapshot, parse,
        restore_plan, serialize,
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
            restore_plan(Some(saved), &[monitor]),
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
            })
            .unwrap();

        assert_eq!(saved, geometry(100, 150, 1000, 700, true));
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
            }),
            None
        );
        assert_eq!(tracker.current(), Some(restored));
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
}
