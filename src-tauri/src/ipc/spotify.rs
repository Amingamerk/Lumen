//! The Spotify login window, the import commands and their event.

use std::sync::{Arc, Mutex};

use tauri::{AppHandle, Emitter, Manager, Runtime, State, WebviewWindow};

use super::library::{self, LibraryHandle};
use super::login_window::{LoginWindow, Profile, Settled, Watched};
use super::{IpcError, MAIN_WINDOW, lock, login_window, matching, playlists};
use crate::catalog::TrackSlice;
use crate::paths::AppPaths;
use crate::secrets::WindowsStore;
use crate::sources::spotify::{
    CREDENTIAL_SERVICE, ImportState, ImportStatus, LIST_CREDENTIAL_SERVICE, LoginAttempt,
    PageIdentity, Session, Spotify, session_cookie,
};
use crate::sources::youtube::{HttpTransport, SystemClock, in_background};

/// Sent on every step of an import. Mirrored in `src/lib/ipc.ts`.
pub const SPOTIFY_IMPORT_CHANGED: &str = "spotify-import-changed";

/// Where the Spotify gate's state is kept, in the app's local data folder.
const GATE_FILE: &str = "spotify-gate.json";
/// The login window's label. No capability may name it, so the remote pages it
/// shows cannot call into Rust.
const LOGIN_WINDOW: &str = "spotify-login";
/// Spotify's own login page, returning to the web player.
pub(super) const LOGIN_URL: &str =
    "https://accounts.spotify.com/login?continue=https%3A%2F%2Fopen.spotify.com%2F";
/// Cookies are read for this address.
pub(super) const COOKIE_URL: &str = "https://open.spotify.com/";
const LOGIN: LoginWindow = LoginWindow {
    label: LOGIN_WINDOW,
    title: "Log in to Spotify",
    url: LOGIN_URL,
    size: (520.0, 760.0),
};
/// Evaluated in the login page. The origin comes back with the values, so they
/// are known to belong to it.
const IDENTITY_SCRIPT: &str = "[location.origin, navigator.userAgent, navigator.languages]";

// Fixed texts: an error from the webview or the store is never passed on.
const TIMED_OUT: &str = "the Spotify sign-in took too long";
const SAVE_FAILED: &str = "Lumen could not save the Spotify sign-in";

/// Where the session of this run is stored.
fn credential_service(list: bool) -> &'static str {
    if list {
        LIST_CREDENTIAL_SERVICE
    } else {
        CREDENTIAL_SERVICE
    }
}

/// Spotify as the app runs it.
pub type Service = Spotify<WindowsStore, HttpTransport, SystemClock>;

/// The Spotify import behind the commands: there is none without a library to
/// import into.
pub struct SpotifyHandle {
    service: Option<Arc<Service>>,
    /// Held while the login window is looked up and built, so there is one.
    opening: Mutex<()>,
}

impl SpotifyHandle {
    /// The import service, if there is a library for it.
    pub(super) fn shared(&self) -> Option<Arc<Service>> {
        self.service.clone()
    }

    fn service(&self) -> Result<&Arc<Service>, IpcError> {
        let problem = || "there is no library to import into".to_owned();
        self.service
            .as_ref()
            .ok_or_else(|| IpcError::LibraryUnavailable(problem()))
    }
}

/// Sets the import up and goes on with one an earlier run left unfinished. A
/// `--list` run has a throwaway library and a stored session of its own, so it
/// never touches the user's.
pub fn start<R: Runtime>(app: &AppHandle<R>, list: bool, paths: &AppPaths) -> anyhow::Result<()> {
    let gate_file = paths.data_dir.join(GATE_FILE);
    let service = library::open_shared(app).map(|library| {
        let sink = app.clone();
        let written = app.clone();
        let service = Service::new(
            WindowsStore::new(credential_service(list)),
            HttpTransport::default(),
            SystemClock::default(),
            library,
            gate_file,
            move |status| {
                if status.state == ImportState::Done {
                    matching::songs_arrived(&sink);
                }
                // A failure means the window is gone: nobody is left to tell.
                let _ = sink.emit_to(MAIN_WINDOW, SPOTIFY_IMPORT_CHANGED, status);
            },
        );
        Arc::new(service.on_playlist(move |id| {
            // The sidebar and an open page follow. As above, a failure means
            // there is no window left to tell.
            if let Some(library) = written.try_state::<LibraryHandle>() {
                let _ = playlists::announce(&library, id, &written);
            }
        }))
    });
    if let Some(service) = service.clone() {
        tauri::async_runtime::spawn(async move {
            if service.restore() {
                service.run().await;
            }
        });
    }
    app.manage(SpotifyHandle {
        service,
        opening: Mutex::default(),
    });
    Ok(())
}

// The commands are `async` because building a window or reading cookies in a
// synchronous command deadlocks on Windows (wry#583).

#[tauri::command]
pub async fn get_spotify_import(
    handle: State<'_, SpotifyHandle>,
) -> Result<ImportStatus, IpcError> {
    let service = Arc::clone(handle.service()?);
    super::blocking(move || Ok(service.status())).await
}

/// Goes on with an unfinished import, or opens the login window for a new one.
#[tauri::command]
pub async fn import_from_spotify<R: Runtime>(
    app: AppHandle<R>,
    handle: State<'_, SpotifyHandle>,
) -> Result<(), IpcError> {
    let service = Arc::clone(handle.service()?);
    if !service.needs_login() {
        // The user asking is what ends a pause.
        service.resume();
        tauri::async_runtime::spawn(in_background(async move { service.run().await }));
        matching::go_on(&app);
        return Ok(());
    }
    sign_in(app, &handle, service, false)
}

/// Reads only what is new since the last import, after a new login if the last
/// one is forgotten.
#[tauri::command]
pub async fn update_from_spotify<R: Runtime>(
    app: AppHandle<R>,
    handle: State<'_, SpotifyHandle>,
) -> Result<(), IpcError> {
    let service = Arc::clone(handle.service()?);
    if !service.needs_login_to_update() {
        // A login an import left open would start that import when it ends.
        close_login(&app)?;
        // The user asking is what ends a pause.
        service.resume();
        tauri::async_runtime::spawn(in_background(async move { service.update().await }));
        matching::go_on(&app);
        return Ok(());
    }
    sign_in(app, &handle, service, true)
}

/// Opens the login window, or shows the one already open, which then signs in
/// for what was asked last.
fn sign_in<R: Runtime>(
    app: AppHandle<R>,
    handle: &SpotifyHandle,
    service: Arc<Service>,
    update: bool,
) -> Result<(), IpcError> {
    let _opening = lock(&handle.opening);
    if let Some(window) = app.get_webview_window(LOGIN_WINDOW) {
        service.retarget_login(update);
        return Ok(login_window::focus(&window)?);
    }
    let attempt = if update {
        service.begin_update_login()
    } else {
        service.begin_login()
    };
    open_login(&app)?;
    tauri::async_runtime::spawn(watch_login(app, service, attempt));
    Ok(())
}

/// Opens the login window, or shows the one already open, for a pull of the
/// playlist `local` that follows the sign-in.
pub(super) fn sign_in_to_pull<R: Runtime>(
    app: AppHandle<R>,
    handle: &SpotifyHandle,
    service: Arc<Service>,
    local: &str,
) -> Result<(), IpcError> {
    let _opening = lock(&handle.opening);
    if let Some(window) = app.get_webview_window(LOGIN_WINDOW) {
        service.retarget_pull_login(local);
        return Ok(login_window::focus(&window)?);
    }
    let attempt = service.begin_pull_login(local);
    open_login(&app)?;
    tauri::async_runtime::spawn(watch_login(app, service, attempt));
    Ok(())
}

/// Gives up on the import and forgets the sign-in.
#[tauri::command]
pub async fn cancel_spotify_import<R: Runtime>(
    app: AppHandle<R>,
    handle: State<'_, SpotifyHandle>,
) -> Result<(), IpcError> {
    disconnect_import(&app, handle.inner()).await
}

pub(super) async fn disconnect_import<R: Runtime>(
    app: &AppHandle<R>,
    handle: &SpotifyHandle,
) -> Result<(), IpcError> {
    // This also cancels the open window's attempt, so it cannot save again.
    let cancelled = handle.service()?.cancel();
    // The window goes even if cancelling failed: it can no longer sign in.
    close_login(app)?;
    // What waited for the sign-in goes on without it.
    matching::go_on(app);
    Ok(cancelled?)
}

/// The visible window of the imported songs.
#[tauri::command]
pub async fn get_spotify_slice(
    library: State<'_, LibraryHandle>,
    offset: usize,
    limit: usize,
) -> Result<TrackSlice, IpcError> {
    let handle = library.inner().clone();
    super::blocking(move || Ok(handle.library()?.spotify_slice(offset, limit)?)).await
}

/// Closes the login window, if one is open.
pub fn close_login<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    login_window::close(app, LOGIN_WINDOW)
}

/// Spotify in an InPrivate window of its own: nothing of the login stays in the
/// WebView2 profile.
fn open_login<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    LOGIN
        .builder(app, Profile::Private)?
        .on_navigation(login_window::allows_navigation)
        .build()?;
    Ok(())
}

/// Waits for the session cookie, stores the session, destroys the window and
/// starts the import or the update. Ends quietly when the user closes the
/// window.
async fn watch_login<R: Runtime>(app: AppHandle<R>, service: Arc<Service>, attempt: LoginAttempt) {
    let window = || app.get_webview_window(LOGIN_WINDOW);
    let session = match login_window::watch(window, look).await {
        Watched::Found(session) => Some(session),
        Watched::TimedOut => None,
        Watched::Closed => return,
    };
    let Settled { ours, stored } = login_window::settle(
        session,
        |session| service.complete_login(attempt, session),
        |problem| service.fail_login(attempt, problem),
        SAVE_FAILED,
        TIMED_OUT,
    );
    if ours {
        // If this fails, the user can still close the window by hand.
        let _ = close_login(&app);
    }
    if stored {
        // A new sign-in is what an expired one waited for.
        matching::go_on(&app);
        if let Some(local) = service.take_pull_target() {
            // How it ended is shown as the import state; the reason is logged.
            if let Err(reason) = in_background(service.pull_playlist_after_login(&local)).await {
                tracing::warn!("could not pull {local} after the sign-in: {reason}");
            }
        } else if service.updating() {
            service.update().await;
        } else {
            service.run().await;
        }
    }
}

/// The session in the login window, once sign-in is complete.
async fn look<R: Runtime>(window: WebviewWindow<R>) -> Option<Session> {
    let cookies = login_window::cookies(window.clone(), COOKIE_URL).await?;
    session_cookie(&cookies)?;
    // Asked of the page itself, as for YouTube Music.
    let identity = login_window::evaluate(&window, IDENTITY_SCRIPT).await?;
    Session::capture(page_identity_from(&identity)?, &cookies)
}

/// Decodes the JSON that evaluating [`IDENTITY_SCRIPT`] hands back.
fn page_identity_from(result: &str) -> Option<PageIdentity> {
    let (origin, user_agent, languages) = serde_json::from_str(result).ok()?;
    Some(PageIdentity {
        origin,
        user_agent,
        languages,
    })
}

#[cfg(test)]
mod tests {
    use tauri::Url;

    use super::*;

    #[test]
    fn a_list_run_keeps_its_sign_in_away_from_the_users() {
        assert_eq!(credential_service(false), "lumen-spotify");
        assert_eq!(credential_service(true), "lumen-spotify-list");
    }

    #[test]
    fn the_login_window_is_not_the_main_one_and_may_load_its_page() {
        assert_ne!(LOGIN_WINDOW, MAIN_WINDOW);
        assert!(login_window::allows_navigation(
            &Url::parse(LOGIN_URL).unwrap()
        ));
    }

    #[test]
    fn reads_the_page_identity_from_a_script_result() {
        let result = r#"["https://open.spotify.com","Mozilla/5.0 Fake",["da-DK","da"]]"#;

        assert_eq!(
            page_identity_from(result),
            Some(PageIdentity {
                origin: "https://open.spotify.com".to_owned(),
                user_agent: "Mozilla/5.0 Fake".to_owned(),
                languages: vec!["da-DK".to_owned(), "da".to_owned()],
            })
        );
        for other in ["", "null", "{}", r#"["https://open.spotify.com","agent"]"#] {
            assert_eq!(page_identity_from(other), None, "{other:?}");
        }
    }
}
