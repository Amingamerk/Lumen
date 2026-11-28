//! The Spotify login window, the import commands and their event.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::{
    AppHandle, Emitter, Manager, Runtime, State, Url, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};
use tokio::sync::oneshot;

use super::library::{self, LibraryHandle};
use super::{IpcError, MAIN_WINDOW, lock, matching, playlists};
use crate::catalog::TrackSlice;
use crate::secrets::WindowsStore;
use crate::sources::spotify::{
    CREDENTIAL_SERVICE, ImportState, ImportStatus, LIST_CREDENTIAL_SERVICE, LoginAttempt,
    PageIdentity, Session, Spotify, session_cookie,
};
use crate::sources::youtube::{Cookie, HttpTransport, SystemClock};

/// Sent on every step of an import. Mirrored in `src/lib/ipc.ts`.
pub const SPOTIFY_IMPORT_CHANGED: &str = "spotify-import-changed";

/// Where the Spotify gate's state is kept, in the app's local data folder.
const GATE_FILE: &str = "spotify-gate.json";
/// The login window's label. No capability may name it, so the remote pages it
/// shows cannot call into Rust.
const LOGIN_WINDOW: &str = "spotify-login";
/// Spotify's own login page, returning to the web player.
const LOGIN_URL: &str =
    "https://accounts.spotify.com/login?continue=https%3A%2F%2Fopen.spotify.com%2F";
/// Cookies are read for this address.
const COOKIE_URL: &str = "https://open.spotify.com/";
/// Evaluated in the login page. The origin comes back with the values, so they
/// are known to belong to it.
const IDENTITY_SCRIPT: &str = "[location.origin, navigator.userAgent, navigator.languages]";
const SCRIPT_TIMEOUT: Duration = Duration::from_secs(10);
/// How often the login window's cookie jar is read. Local, no network. Reading
/// it closes the window before the heavy web player has loaded.
const COOKIE_CHECK: Duration = Duration::from_secs(1);
const LOGIN_TIMEOUT: Duration = Duration::from_secs(600);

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

    pub(super) fn service(&self) -> Result<&Arc<Service>, IpcError> {
        let problem = || "there is no library to import into".to_owned();
        self.service
            .as_ref()
            .ok_or_else(|| IpcError::LibraryUnavailable(problem()))
    }
}

/// Sets the import up and goes on with one an earlier run left unfinished. A
/// `--list` run has a throwaway library and a stored session of its own, so it
/// never touches the user's.
pub fn start<R: Runtime>(app: &AppHandle<R>, list: bool) -> anyhow::Result<()> {
    let gate_file = app.path().app_local_data_dir()?.join(GATE_FILE);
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
    Ok(handle.service()?.status())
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
        tauri::async_runtime::spawn(async move { service.run().await });
        matching::go_on(&app);
        return Ok(());
    }
    let _opening = lock(&handle.opening);
    if let Some(window) = app.get_webview_window(LOGIN_WINDOW) {
        window.unminimize()?;
        return Ok(window.set_focus()?);
    }
    let attempt = service.begin_login();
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
    // This also cancels the open window's attempt, so it cannot save again.
    let cancelled = handle.service()?.cancel();
    // The window goes even if cancelling failed: it can no longer sign in.
    close_login(&app)?;
    // What waited for the sign-in goes on without it.
    matching::go_on(&app);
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
    library::blocking(move || Ok(handle.library()?.spotify_slice(offset, limit)?)).await
}

/// Closes the login window, if one is open.
pub fn close_login<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    match app.get_webview_window(LOGIN_WINDOW) {
        Some(window) => window.destroy(),
        None => Ok(()),
    }
}

/// Spotify in an InPrivate window of its own: nothing of the login stays in the
/// WebView2 profile.
fn open_login<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let url = Url::parse(LOGIN_URL).map_err(tauri::Error::InvalidUrl)?;
    WebviewWindowBuilder::new(app, LOGIN_WINDOW, WebviewUrl::External(url))
        .title("Log in to Spotify")
        .inner_size(520.0, 760.0)
        .incognito(true)
        .on_navigation(allows_navigation)
        .build()?;
    Ok(())
}

/// Social sign-ins leave spotify.com and come back, so any HTTPS page may load.
fn allows_navigation(url: &Url) -> bool {
    url.scheme() == "https" || url.as_str() == "about:blank"
}

/// Waits for the session cookie, stores the session, destroys the window and
/// starts the import. Ends quietly when the user closes the window.
async fn watch_login<R: Runtime>(app: AppHandle<R>, service: Arc<Service>, attempt: LoginAttempt) {
    let started = Instant::now();
    let session = loop {
        tokio::time::sleep(COOKIE_CHECK).await;
        let Some(window) = app.get_webview_window(LOGIN_WINDOW) else {
            return;
        };
        if let Some(session) = look(window).await {
            break Some(session);
        }
        if started.elapsed() > LOGIN_TIMEOUT {
            break None;
        }
    };
    // Whether this attempt still owns the window: a replaced or cancelled one
    // leaves it to the attempt that came after.
    let (ours, stored) = match &session {
        Some(session) => match service.complete_login(attempt, session) {
            Ok(stored) => (stored, stored),
            Err(_) => (service.fail_login(attempt, SAVE_FAILED), false),
        },
        None => (service.fail_login(attempt, TIMED_OUT), false),
    };
    if ours {
        // Destroyed, not closed: the page gets no say, and the memory comes
        // back. If that fails, the user can still close the window by hand.
        let _ = close_login(&app);
    }
    if stored {
        // A new sign-in is what an expired one waited for.
        matching::go_on(&app);
        service.run().await;
    }
}

/// The session in the login window, once sign-in is complete.
async fn look<R: Runtime>(window: WebviewWindow<R>) -> Option<Session> {
    let url = Url::parse(COOKIE_URL).ok()?;
    let reader = window.clone();
    // Reading cookies on the main thread deadlocks on Windows.
    let cookies = tauri::async_runtime::spawn_blocking(move || reader.cookies_for_url(url))
        .await
        .ok()?
        .ok()?;
    let cookies: Vec<Cookie> = cookies.iter().map(Cookie::from).collect();
    session_cookie(&cookies)?;
    Session::capture(page_identity(&window).await?, &cookies)
}

/// Asked of the page itself, as for YouTube Music.
async fn page_identity<R: Runtime>(window: &WebviewWindow<R>) -> Option<PageIdentity> {
    let (sender, receiver) = oneshot::channel();
    let sender = Mutex::new(Some(sender));
    window
        .eval_with_callback(IDENTITY_SCRIPT, move |result| {
            if let Some(sender) = lock(&sender).take() {
                // Nobody listens once the wait below has timed out.
                let _ = sender.send(result);
            }
        })
        .ok()?;
    let result = tokio::time::timeout(SCRIPT_TIMEOUT, receiver)
        .await
        .ok()?
        .ok()?;
    page_identity_from(&result)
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
    use super::*;

    #[test]
    fn a_list_run_keeps_its_sign_in_away_from_the_users() {
        assert_eq!(credential_service(false), "lumen-spotify");
        assert_eq!(credential_service(true), "lumen-spotify-list");
    }

    #[test]
    fn the_login_window_stays_on_https() {
        let allowed = |url: &str| allows_navigation(&Url::parse(url).unwrap());

        assert!(allowed(LOGIN_URL));
        assert!(allowed("https://accounts.google.com/o/oauth2/auth"));
        assert!(allowed("about:blank"));
        assert!(!allowed("http://accounts.spotify.com/login"));
        assert!(!allowed("spotify:track:1"));
        assert!(!allowed("file:///C:/secret"));
        assert_ne!(LOGIN_WINDOW, MAIN_WINDOW);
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
