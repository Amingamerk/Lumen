//! The SoundCloud login window, the account and import commands and their
//! events.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::webview::NewWindowResponse;
use tauri::{
    AppHandle, Emitter, Manager, Runtime, State, Url, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

use super::library::{self, LibraryHandle};
use super::{IpcError, MAIN_WINDOW, lock, login_window, playlists, search};
use crate::catalog::TrackSlice;
use crate::secrets::WindowsStore;
use crate::sources::soundcloud::{
    CREDENTIAL_SERVICE, Import, ImportStatus, LIST_CREDENTIAL_SERVICE, LoginAttempt, PageIdentity,
    Session, SoundCloud, Status, token_cookie,
};
use crate::sources::youtube::{HttpTransport, SystemClock};
use crate::state::Service;

/// Sent on every change of the account or its gate. Mirrored in `src/lib/ipc.ts`.
pub const SOUNDCLOUD_CHANGED: &str = "soundcloud-changed";

/// Sent on every step of an import. Mirrored in `src/lib/ipc.ts`.
pub const SOUNDCLOUD_IMPORT_CHANGED: &str = "soundcloud-import-changed";

/// Where the SoundCloud gate's state is kept, in the app's local data folder.
const GATE_FILE: &str = "soundcloud-gate.json";
/// The login window's label. No capability may name it, so the remote pages it
/// shows cannot call into Rust.
const LOGIN_WINDOW: &str = "soundcloud-login";
const LOGIN_URL: &str = "https://soundcloud.com/signin";
/// The login window's title after its page asked for a popup.
const POPUP_HINT: &str = "Use email and password. Popups stay blocked, so ignore any popup warning (no Google or Apple sign-in)";
/// Cookies are read for this address.
const COOKIE_URL: &str = "https://soundcloud.com/";
/// Evaluated in the login page. The origin comes back with the values, so they
/// are known to belong to it.
const IDENTITY_SCRIPT: &str = "[location.origin, navigator.userAgent, navigator.languages]";
/// How often the login window's cookie jar is read. Local, no network. Reading
/// it closes the window soon after the sign-in.
const COOKIE_CHECK: Duration = Duration::from_secs(1);
const LOGIN_TIMEOUT: Duration = Duration::from_secs(600);

// Fixed texts: an error from the webview or the store is never passed on.
const TIMED_OUT: &str = "The SoundCloud sign-in took too long";
const SAVE_FAILED: &str = "Lumen could not save the SoundCloud sign-in";

/// SoundCloud as the app runs it.
pub type Client = SoundCloud<WindowsStore, HttpTransport, SystemClock>;

type Importer = Import<WindowsStore, HttpTransport, SystemClock>;

/// The SoundCloud account behind the commands.
pub struct SoundCloudHandle {
    service: Arc<Client>,
    /// There is none without a library to import into.
    import: Option<Arc<Importer>>,
    /// Held while the login window is looked up and built, so there is one.
    opening: Mutex<()>,
}

/// Where the session of this run is stored.
fn credential_service(list: bool) -> &'static str {
    if list {
        LIST_CREDENTIAL_SERVICE
    } else {
        CREDENTIAL_SERVICE
    }
}

impl SoundCloudHandle {
    pub fn service(&self) -> &Arc<Client> {
        &self.service
    }

    fn import(&self) -> Result<&Arc<Importer>, IpcError> {
        let problem = || "there is no library to import into".to_owned();
        self.import
            .as_ref()
            .ok_or_else(|| IpcError::LibraryUnavailable(problem()))
    }
}

/// Takes up the stored session and the saved gate state. Sends nothing to
/// SoundCloud. A `--list` run has a stored session of its own, so it never
/// touches the user's.
pub fn start<R: Runtime>(app: &AppHandle<R>, list: bool) -> anyhow::Result<()> {
    let gate_file = app.path().app_local_data_dir()?.join(GATE_FILE);
    let sink = app.clone();
    let service = Arc::new(Client::new(
        WindowsStore::new(credential_service(list)),
        HttpTransport::default(),
        SystemClock::default(),
        gate_file,
        move |status| {
            // A failure means the window is gone: nobody is left to tell.
            let _ = sink.emit_to(MAIN_WINDOW, SOUNDCLOUD_CHANGED, status);
        },
    ));
    let waiting = Arc::clone(&service);
    tauri::async_runtime::spawn(async move { waiting.follow_cooldowns().await });
    // Nothing is read until the user asks, also for an unfinished import.
    let import = library::open_shared(app).map(|library| {
        let sink = app.clone();
        let written = app.clone();
        let import = Import::new(Arc::clone(&service), library, move |status| {
            // A failure means the window is gone: nobody is left to tell.
            let _ = sink.emit_to(MAIN_WINDOW, SOUNDCLOUD_IMPORT_CHANGED, status);
        });
        Arc::new(import.on_playlist(move |id| {
            // The sidebar and an open page follow. As above, a failure means
            // there is no window left to tell.
            if let Some(library) = written.try_state::<LibraryHandle>() {
                let _ = playlists::announce(&library, id, &written);
            }
        }))
    });
    app.manage(SoundCloudHandle {
        service,
        import,
        opening: Mutex::default(),
    });
    Ok(())
}

// The commands are `async` because building a window or reading cookies in a
// synchronous command deadlocks on Windows (wry#583).

#[tauri::command]
pub async fn get_soundcloud_status(
    handle: State<'_, SoundCloudHandle>,
) -> Result<Status, IpcError> {
    Ok(handle.service.status())
}

/// Opens the login window, or focuses the one already open. The stored session
/// stays until a new sign-in completes.
#[tauri::command]
pub async fn connect_soundcloud<R: Runtime>(
    app: AppHandle<R>,
    handle: State<'_, SoundCloudHandle>,
) -> Result<(), IpcError> {
    let _opening = lock(&handle.opening);
    if let Some(window) = app.get_webview_window(LOGIN_WINDOW) {
        window.unminimize()?;
        return Ok(window.set_focus()?);
    }
    let attempt = handle.service.begin_login();
    open_login(&app)?;
    let service = Arc::clone(&handle.service);
    tauri::async_runtime::spawn(watch_login(app, service, attempt));
    Ok(())
}

/// Forgets the sign-in.
#[tauri::command]
pub async fn disconnect_soundcloud<R: Runtime>(
    app: AppHandle<R>,
    handle: State<'_, SoundCloudHandle>,
) -> Result<(), IpcError> {
    // This also cancels the open window's attempt, so it cannot save again.
    let cleared = handle.service.disconnect();
    search::account_changed(&app, Service::SoundCloud);
    // The window goes even if clearing failed: it can no longer sign in.
    close_login(&app)?;
    Ok(cleared?)
}

/// Asks SoundCloud once more who is signed in. The outcome arrives as events.
#[tauri::command]
pub async fn check_soundcloud(handle: State<'_, SoundCloudHandle>) -> Result<(), IpcError> {
    tauri::async_runtime::spawn(check(Arc::clone(&handle.service)));
    Ok(())
}

/// Ends a pause. Sends nothing to SoundCloud.
#[tauri::command]
pub async fn resume_soundcloud(handle: State<'_, SoundCloudHandle>) -> Result<(), IpcError> {
    handle.service.resume();
    let service = Arc::clone(&handle.service);
    tauri::async_runtime::spawn(async move { service.watch_cooldown().await });
    Ok(())
}

#[tauri::command]
pub async fn get_soundcloud_import(
    handle: State<'_, SoundCloudHandle>,
) -> Result<ImportStatus, IpcError> {
    Ok(handle.import()?.status())
}

/// Starts an import of the likes and playlists, or goes on with the unfinished
/// one. The outcome arrives as events.
#[tauri::command]
pub async fn import_from_soundcloud(handle: State<'_, SoundCloudHandle>) -> Result<(), IpcError> {
    let import = Arc::clone(handle.import()?);
    tauri::async_runtime::spawn(async move { import.run().await });
    Ok(())
}

/// Gives up on the import. The sign-in stays.
#[tauri::command]
pub async fn cancel_soundcloud_import(handle: State<'_, SoundCloudHandle>) -> Result<(), IpcError> {
    handle.import()?.cancel();
    Ok(())
}

/// The visible window of the imported liked songs.
#[tauri::command]
pub async fn get_soundcloud_slice(
    library: State<'_, LibraryHandle>,
    offset: usize,
    limit: usize,
) -> Result<TrackSlice, IpcError> {
    let handle = library.inner().clone();
    library::blocking(move || Ok(handle.library()?.soundcloud_slice(offset, limit)?)).await
}

/// Closes the login window, if one is open.
pub fn close_login<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    login_window::close(app, LOGIN_WINDOW)
}

async fn check(service: Arc<Client>) {
    service.check().await;
    // A cool-down the check ran into ends with an announcement.
    service.watch_cooldown().await;
}

/// Where Lumen can say something without touching the sign-in page.
trait TitleBar {
    fn show(&self, title: &str);
}

impl<R: Runtime> TitleBar for AppHandle<R> {
    fn show(&self, title: &str) {
        if let Some(window) = self.get_webview_window(LOGIN_WINDOW) {
            // The window keeps its first title, which names the way in too.
            let _ = window.set_title(title);
        }
    }
}

/// No new window opens, so none can outlive the login. The page may then warn
/// that popups are blocked: the title says what to use instead. The address
/// asked for is never looked at, as it may carry a token.
fn refuse_popup<R: Runtime>(bar: &impl TitleBar) -> NewWindowResponse<R> {
    bar.show(POPUP_HINT);
    NewWindowResponse::Deny
}

/// SoundCloud in an InPrivate window of its own: nothing of the login stays in
/// the WebView2 profile, so Credential Manager holds the only copy.
fn open_login<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let url = Url::parse(LOGIN_URL).map_err(tauri::Error::InvalidUrl)?;
    let titled = app.clone();
    WebviewWindowBuilder::new(app, LOGIN_WINDOW, WebviewUrl::External(url))
        .title("Log in to SoundCloud with email and password")
        // soundcloud.com scrolls sideways below about 1000 px.
        .inner_size(1040.0, 760.0)
        .incognito(true)
        .on_navigation(login_window::allows_navigation)
        .on_new_window(move |_, _| refuse_popup(&titled))
        .build()?;
    Ok(())
}

/// Waits for the token cookie, stores the session, destroys the window and
/// checks the session. Ends quietly when the user closes the window.
async fn watch_login<R: Runtime>(app: AppHandle<R>, service: Arc<Client>, attempt: LoginAttempt) {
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
        // If this fails, the user can still close the window by hand.
        let _ = close_login(&app);
    }
    if stored {
        search::account_changed(&app, Service::SoundCloud);
        check(service).await;
    }
}

/// The session in the login window, once sign-in is complete.
async fn look<R: Runtime>(window: WebviewWindow<R>) -> Option<Session> {
    let cookies = login_window::cookies(window.clone(), COOKIE_URL).await?;
    token_cookie(&cookies)?;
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
    use std::mem::ManuallyDrop;

    use serde_json::json;

    use super::*;
    use crate::sources::soundcloud::{ImportState, PlaylistProgress};
    use crate::sources::youtube::{AccountStatus, GateView};

    #[test]
    fn a_list_run_keeps_its_sign_in_away_from_the_users() {
        assert_eq!(credential_service(false), "lumen-soundcloud");
        assert_eq!(credential_service(true), "lumen-soundcloud-list");
    }

    #[test]
    fn the_login_window_is_not_the_main_one_and_may_load_its_page() {
        assert_ne!(LOGIN_WINDOW, MAIN_WINDOW);
        assert!(login_window::allows_navigation(
            &Url::parse(LOGIN_URL).unwrap()
        ));
    }

    #[derive(Default)]
    struct FakeTitleBar(Mutex<Vec<String>>);

    impl TitleBar for FakeTitleBar {
        fn show(&self, title: &str) {
            lock(&self.0).push(title.to_owned());
        }
    }

    #[test]
    fn a_new_window_is_refused_and_the_title_says_what_to_use() {
        let bar = FakeTitleBar::default();

        // Never dropped: dropping a Tauri type links the menu library, which the
        // test binary cannot load. A refusal holds nothing, so nothing leaks.
        let response = ManuallyDrop::new(refuse_popup::<tauri::Wry>(&bar));

        assert!(matches!(*response, NewWindowResponse::Deny));
        assert_eq!(*lock(&bar.0), [POPUP_HINT]);
        assert!(POPUP_HINT.contains("email and password"));
    }

    #[test]
    fn reads_the_page_identity_from_a_script_result() {
        let result = r#"["https://soundcloud.com","Mozilla/5.0 Fake",["da-DK","da"]]"#;

        assert_eq!(
            page_identity_from(result),
            Some(PageIdentity {
                origin: "https://soundcloud.com".to_owned(),
                user_agent: "Mozilla/5.0 Fake".to_owned(),
                languages: vec!["da-DK".to_owned(), "da".to_owned()],
            })
        );
        for other in ["", "null", "{}", r#"["https://soundcloud.com","agent"]"#] {
            assert_eq!(page_identity_from(other), None, "{other:?}");
        }
    }

    /// Mirrored in `src/lib/ipc.ts`.
    #[test]
    fn the_import_status_has_the_shape_the_ui_expects() {
        let status = ImportStatus {
            revision: 2,
            state: ImportState::Stopped {
                message: "why".to_owned(),
            },
            imported: 3,
            read: 4,
            playlists: Some(PlaylistProgress { done: 1, total: 2 }),
        };

        assert_eq!(
            serde_json::to_value(status).unwrap(),
            json!({
                "revision": 2,
                "state": "stopped",
                "message": "why",
                "imported": 3,
                "read": 4,
                "playlists": { "done": 1, "total": 2 }
            })
        );
    }

    /// Mirrored in `src/lib/ipc.ts`.
    #[test]
    fn the_status_has_the_shape_the_ui_expects() {
        let status = Status {
            revision: 3,
            account: AccountStatus::Connected,
            name: Some("Test Listener".to_owned()),
            checking: false,
            problem: None,
            gate: GateView::CoolingDown { until_ms: 5 },
        };

        assert_eq!(
            serde_json::to_value(status).unwrap(),
            json!({
                "revision": 3,
                "account": "connected",
                "name": "Test Listener",
                "checking": false,
                "problem": null,
                "gate": { "state": "coolingDown", "untilMs": 5 }
            })
        );
    }
}
