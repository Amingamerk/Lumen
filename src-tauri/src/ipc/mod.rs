//! Tauri commands in, events out. No business logic lives here.

use std::sync::Mutex;

use crate::sync::lock;

pub mod about;
pub mod account;
pub mod art;
pub mod audio_settings;
pub mod auto_update;
pub mod backups;
#[cfg(debug_assertions)]
mod break_url;
pub mod diagnostics;
pub mod disconnect_all;
pub mod discover;
pub mod hidden;
pub mod home;
pub mod library;
mod login_window;
pub mod lyrics;
pub mod matching;
pub mod media;
pub mod mini;
pub mod panels;
pub mod playback;
pub mod player;
pub mod playlists;
pub mod private_session;
pub mod radio;
mod recovery;
pub mod release;
pub mod review;
pub mod search;
pub mod sleep_timer;
pub mod soundcloud;
pub mod spotify;
pub mod spotify_playback;
pub mod spotify_player;
pub mod spotify_search;
mod switch;
pub mod tray;
pub mod window_controls;
pub mod window_state;
pub mod youtube;
pub mod youtube_import;
pub mod ytdlp_update;

use serde::{Serialize, Serializer};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};

use crate::audio::{PlayerError, PlayerPosition, PlayerState};
use crate::catalog::{SearchView, SourceKind};
use crate::library::HomeView;
use crate::library::LibraryError;
use crate::logging::start::{self, StartTimer};
use crate::secrets::SecretError;
use crate::sources::spotify::{ImportError, PlaybackError};
use crate::sources::youtube::ServiceError;
use crate::state::{AppSnapshot, AppState, NavigationState, Route, StateError, Step};

/// The label of the app's own window, set in `tauri.conf.json`.
pub const MAIN_WINDOW: &str = "main";

/// Event sent after the route changes. Mirrored in `src/lib/ipc.ts`.
pub const NAVIGATION_CHANGED: &str = "navigation-changed";

pub type SharedState = Mutex<AppState>;

#[derive(Debug, thiserror::Error)]
pub enum IpcError {
    #[error(transparent)]
    State(#[from] StateError),
    #[error(transparent)]
    Player(#[from] PlayerError),
    #[error(transparent)]
    Secret(#[from] SecretError),
    #[error("{0}")]
    LibraryUnavailable(String),
    #[error(transparent)]
    Library(#[from] LibraryError),
    #[error(transparent)]
    Spotify(#[from] ImportError),
    #[error(transparent)]
    Playback(#[from] PlaybackError),
    #[error("that song is not on offer any more; search again")]
    NotOffered,
    #[error(transparent)]
    YouTube(#[from] ServiceError),
    #[error(transparent)]
    Backup(#[from] crate::library::BackupError),
    #[error("the window failed: {0}")]
    Window(#[from] tauri::Error),
    #[error("the logs folder could not be opened: {0}")]
    Logs(#[from] std::io::Error),
    #[error("the licences folder could not be opened: {0}")]
    Licenses(String),
    #[error("the release page could not be opened: {0}")]
    ReleasePage(String),
    #[error("{0}")]
    AudioDevice(String),
    #[error("{0}")]
    SleepTimer(String),
    #[error(transparent)]
    Lyrics(#[from] crate::lyrics::LyricsError),
    /// Why a pull of an imported playlist's new songs gave nothing: a fixed text.
    #[error("{0}")]
    Pull(String),
}

/// The webview receives the message as a plain string.
impl Serialize for IpcError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// Where state changes are announced. A seam so tests need no running window.
pub trait EventSink {
    fn navigation_changed(&self, navigation: &NavigationState) -> Result<(), IpcError>;
    fn player_changed(&self, state: &PlayerState) -> Result<(), IpcError>;
    fn player_position(&self, position: &PlayerPosition) -> Result<(), IpcError>;
    fn search_changed(&self, view: &SearchView) -> Result<(), IpcError>;
    fn likes_changed(&self, change: &library::LikesChanged) -> Result<(), IpcError>;
    fn history_changed(&self, change: &library::HistoryChanged) -> Result<(), IpcError>;
    fn playlists_changed(&self, change: &playlists::PlaylistsChanged) -> Result<(), IpcError>;
    fn sleep_timer_ended(&self) {}
}

impl<R: Runtime> EventSink for AppHandle<R> {
    fn navigation_changed(&self, navigation: &NavigationState) -> Result<(), IpcError> {
        Ok(self.emit(NAVIGATION_CHANGED, navigation)?)
    }

    fn player_changed(&self, state: &PlayerState) -> Result<(), IpcError> {
        media::changed(self, state);
        tray::playing_changed(self, state);
        auto_update::player_changed(self, state);
        Ok(self.emit(player::PLAYER_CHANGED, state)?)
    }

    fn player_position(&self, position: &PlayerPosition) -> Result<(), IpcError> {
        // The overlay always hears the time; the window only while it is seen.
        media::position(self, *position);
        if !hidden::ui_wants_positions(self) {
            return Ok(());
        }
        Ok(self.emit(player::PLAYER_POSITION, position)?)
    }

    fn search_changed(&self, view: &SearchView) -> Result<(), IpcError> {
        Ok(self.emit_to(MAIN_WINDOW, search::SEARCH_CHANGED, view)?)
    }

    fn likes_changed(&self, change: &library::LikesChanged) -> Result<(), IpcError> {
        Ok(self.emit(library::LIKES_CHANGED, change)?)
    }

    fn history_changed(&self, change: &library::HistoryChanged) -> Result<(), IpcError> {
        Ok(self.emit(library::HISTORY_CHANGED, change)?)
    }

    fn playlists_changed(&self, change: &playlists::PlaylistsChanged) -> Result<(), IpcError> {
        Ok(self.emit(playlists::PLAYLISTS_CHANGED, change)?)
    }

    fn sleep_timer_ended(&self) {
        sleep_timer::on_track_ended(self);
    }
}

/// Brings the app's window to the front, as a second launch asks for.
pub fn focus_main_window<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        // Best effort: the second launch has already exited either way.
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        hidden::window_shown(app);
    }
}

/// Runs database work on a blocking thread. Commands that wait for the library
/// must never wait on the thread that serves the window.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, IpcError> + Send + 'static,
) -> Result<T, IpcError> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|_| IpcError::LibraryUnavailable("the library work was cut short".to_owned()))?
}

/// Applies a route change and announces it if anything changed.
fn navigate_and_notify(
    state: &SharedState,
    route: Route,
    sink: &impl EventSink,
) -> Result<(), IpcError> {
    // The lock is released before the event goes out. The revision keeps order.
    let changed = lock(state).navigate(route)?;
    if let Some(navigation) = changed {
        sink.navigation_changed(&navigation)?;
    }
    Ok(())
}

fn toggle_queue_and_notify(state: &SharedState, sink: &impl EventSink) -> Result<(), IpcError> {
    let navigation = lock(state).toggle_queue();
    sink.navigation_changed(&navigation)
}

#[tauri::command]
pub fn toggle_queue<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, SharedState>,
) -> Result<(), IpcError> {
    toggle_queue_and_notify(&state, &app)
}

fn step_and_notify(state: &SharedState, way: Step, sink: &impl EventSink) -> Result<(), IpcError> {
    let changed = lock(state).step(way);
    if let Some(navigation) = changed {
        sink.navigation_changed(&navigation)?;
    }
    Ok(())
}

#[tauri::command]
pub fn go_back<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, SharedState>,
) -> Result<(), IpcError> {
    step_and_notify(&state, Step::Back, &app)
}

#[tauri::command]
pub fn go_forward<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, SharedState>,
) -> Result<(), IpcError> {
    step_and_notify(&state, Step::Forward, &app)
}

#[tauri::command]
pub fn get_app_state(state: State<'_, SharedState>, timer: State<'_, StartTimer>) -> AppSnapshot {
    // The frontend asks for this as soon as it can hear Rust.
    timer.mark(start::CONNECTED);
    lock(&state).snapshot()
}

/// A playlist page is opened only if the library holds the playlist, so that
/// route waits for the library on a thread of its own.
#[tauri::command]
pub async fn navigate<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, SharedState>,
    library: State<'_, library::LibraryHandle>,
    route: Route,
) -> Result<(), IpcError> {
    let Route::Playlist { id } = route else {
        return navigate_and_notify(&state, route, &app);
    };
    let handle = library.inner().clone();
    blocking(move || {
        let state = app.state::<SharedState>();
        playlists::open_and_notify(&handle, &state, &id, &app)
    })
    .await
}

#[tauri::command]
pub async fn get_home(
    library: State<'_, library::LibraryHandle>,
    timer: State<'_, StartTimer>,
    source: Option<SourceKind>,
) -> Result<HomeView, IpcError> {
    let handle = library.inner().clone();
    let home = blocking(move || Ok(handle.library()?.home(source)?)).await?;
    timer.mark(start::HOME);
    Ok(home)
}

#[tauri::command]
pub fn get_search(state: State<'_, SharedState>) -> SearchView {
    lock(&state).search_view()
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use serde_json::json;

    use super::*;

    /// Keeps what would have gone to the window.
    #[derive(Default)]
    pub(super) struct RecordingSink {
        pub(super) navigations: RefCell<Vec<NavigationState>>,
        pub(super) states: RefCell<Vec<PlayerState>>,
        pub(super) positions: RefCell<Vec<PlayerPosition>>,
        pub(super) searches: RefCell<Vec<SearchView>>,
        pub(super) likes: RefCell<Vec<library::LikesChanged>>,
        pub(super) histories: RefCell<Vec<library::HistoryChanged>>,
        pub(super) playlists: RefCell<Vec<playlists::PlaylistsChanged>>,
    }

    impl EventSink for RecordingSink {
        fn navigation_changed(&self, navigation: &NavigationState) -> Result<(), IpcError> {
            self.navigations.borrow_mut().push(navigation.clone());
            Ok(())
        }

        fn player_changed(&self, state: &PlayerState) -> Result<(), IpcError> {
            self.states.borrow_mut().push(state.clone());
            Ok(())
        }

        fn player_position(&self, position: &PlayerPosition) -> Result<(), IpcError> {
            self.positions.borrow_mut().push(*position);
            Ok(())
        }

        fn search_changed(&self, view: &SearchView) -> Result<(), IpcError> {
            self.searches.borrow_mut().push(view.clone());
            Ok(())
        }

        fn likes_changed(&self, change: &library::LikesChanged) -> Result<(), IpcError> {
            self.likes.borrow_mut().push(*change);
            Ok(())
        }

        fn history_changed(&self, change: &library::HistoryChanged) -> Result<(), IpcError> {
            self.histories.borrow_mut().push(*change);
            Ok(())
        }

        fn playlists_changed(&self, change: &playlists::PlaylistsChanged) -> Result<(), IpcError> {
            self.playlists.borrow_mut().push(change.clone());
            Ok(())
        }
    }

    #[test]
    fn announces_a_route_change_once_with_the_new_state() {
        let state = SharedState::default();
        let sink = RecordingSink::default();

        navigate_and_notify(&state, Route::Search, &sink).unwrap();

        assert_eq!(
            *sink.navigations.borrow(),
            [NavigationState {
                route: Route::Search,
                queue_open: false,
                can_go_back: true,
                can_go_forward: false,
                entry: 1,
                revision: 1
            }]
        );
    }

    #[test]
    fn stays_quiet_when_the_route_does_not_change() {
        let state = SharedState::default();
        let sink = RecordingSink::default();

        navigate_and_notify(&state, Route::Home, &sink).unwrap();

        assert!(sink.navigations.borrow().is_empty());
    }

    #[test]
    fn reports_an_unknown_playlist_without_announcing() {
        let state = SharedState::default();
        let sink = RecordingSink::default();

        let result = navigate_and_notify(
            &state,
            Route::Playlist {
                id: "nope".to_owned(),
            },
            &sink,
        );

        assert!(matches!(result, Err(IpcError::State(_))));
        assert!(sink.navigations.borrow().is_empty());
    }

    #[test]
    fn toggling_the_queue_is_announced_as_navigation() {
        let state = SharedState::default();
        let sink = RecordingSink::default();

        toggle_queue_and_notify(&state, &sink).unwrap();

        assert_eq!(
            *sink.navigations.borrow(),
            [NavigationState {
                route: Route::Home,
                queue_open: true,
                can_go_back: false,
                can_go_forward: false,
                entry: 0,
                revision: 1
            }]
        );
    }

    #[test]
    fn a_step_back_is_announced_and_a_step_to_nowhere_is_not() {
        let state = SharedState::default();
        let sink = RecordingSink::default();

        step_and_notify(&state, Step::Back, &sink).unwrap();
        assert!(sink.navigations.borrow().is_empty());

        navigate_and_notify(&state, Route::Search, &sink).unwrap();
        step_and_notify(&state, Step::Back, &sink).unwrap();

        let routes: Vec<_> = sink
            .navigations
            .borrow()
            .iter()
            .map(|navigation| navigation.route.clone())
            .collect();
        assert_eq!(routes, [Route::Search, Route::Home]);
    }

    #[test]
    fn errors_serialize_as_their_message() {
        let error = IpcError::from(StateError::UnknownCollection {
            id: "nope".to_owned(),
        });

        assert_eq!(
            serde_json::to_value(&error).unwrap(),
            json!("no playlist or album has the id “nope”")
        );
    }

    #[test]
    fn navigation_event_payload_has_route_and_revision() {
        let navigation = NavigationState {
            route: Route::Playlist {
                id: "p1".to_owned(),
            },
            queue_open: true,
            can_go_back: true,
            can_go_forward: false,
            entry: 2,
            revision: 3,
        };

        assert_eq!(
            serde_json::to_value(&navigation).unwrap(),
            json!({
                "route": { "view": "playlist", "id": "p1" },
                "queueOpen": true,
                "canGoBack": true,
                "canGoForward": false,
                "entry": 2,
                "revision": 3
            })
        );
    }
}
