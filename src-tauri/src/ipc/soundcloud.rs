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
    Session, SoundCloud, Status, refresh_token_cookie, token_cookie,
};
use crate::sources::youtube::{Cookie, HttpTransport, SystemClock, in_background};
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
/// The provider's sign-in popup (Google, Apple, Facebook). No capability may
/// name it either. There is at most one, and only while the login window is open.
const POPUP_WINDOW: &str = "soundcloud-login-popup";
const POPUP_TITLE: &str = "Sign in to SoundCloud";
/// Cookies are read for this address.
const COOKIE_URL: &str = "https://soundcloud.com/";
/// The host that hands out tokens. Its own cookies are not read for the address
/// above.
const SECURE_COOKIE_URL: &str = "https://secure.soundcloud.com/";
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

impl SoundCloudHandle {
    pub(super) fn shared(&self) -> Arc<Client> {
        Arc::clone(&self.service)
    }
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
    let service = Client::new(
        WindowsStore::new(credential_service(list)),
        HttpTransport::default(),
        SystemClock::default(),
        gate_file,
        move |status| {
            // A failure means the window is gone: nobody is left to tell.
            let _ = sink.emit_to(MAIN_WINDOW, SOUNDCLOUD_CHANGED, status);
        },
    );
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
    let service = Arc::clone(&handle.service);
    super::blocking(move || Ok(service.status())).await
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
    disconnect_account(&app, handle.inner()).await
}

pub(super) async fn disconnect_account<R: Runtime>(
    app: &AppHandle<R>,
    handle: &SoundCloudHandle,
) -> Result<(), IpcError> {
    // This also cancels the open window's attempt, so it cannot save again.
    let cleared = handle.service.disconnect();
    search::account_changed(app, Service::SoundCloud);
    // The window goes even if clearing failed: it can no longer sign in.
    close_login(app)?;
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
    let import = Arc::clone(handle.import()?);
    super::blocking(move || Ok(import.status())).await
}

/// Starts an import of the likes and playlists, or goes on with the unfinished
/// one. The outcome arrives as events.
#[tauri::command]
pub async fn import_from_soundcloud(handle: State<'_, SoundCloudHandle>) -> Result<(), IpcError> {
    let import = Arc::clone(handle.import()?);
    tauri::async_runtime::spawn(in_background(async move { import.run().await }));
    Ok(())
}

/// Reads only what is new since the last import. The outcome arrives as events.
#[tauri::command]
pub async fn update_from_soundcloud(handle: State<'_, SoundCloudHandle>) -> Result<(), IpcError> {
    let import = Arc::clone(handle.import()?);
    tauri::async_runtime::spawn(in_background(async move { import.update().await }));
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
    super::blocking(move || Ok(handle.library()?.soundcloud_slice(offset, limit)?)).await
}

/// Closes the login window and its popup, if they are open.
pub fn close_login<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    close_login_windows(&Windows(app))
}

/// What closing the login takes from the app's windows.
trait LoginWindows {
    fn close(&self, label: &str) -> tauri::Result<()>;
}

struct Windows<'a, R: Runtime>(&'a AppHandle<R>);

impl<R: Runtime> LoginWindows for Windows<'_, R> {
    fn close(&self, label: &str) -> tauri::Result<()> {
        login_window::close(self.0, label)
    }
}

/// The popup never outlives the login window, so it goes first. A failure to
/// close it does not keep the login window open.
fn close_login_windows(windows: &impl LoginWindows) -> tauri::Result<()> {
    let popup = windows.close(POPUP_WINDOW);
    windows.close(LOGIN_WINDOW)?;
    popup
}

async fn check(service: Arc<Client>) {
    service.check().await;
    // A cool-down the check ran into ends with an announcement.
    service.watch_cooldown().await;
}

/// Opens the popup the login page asked for, unless one is already open. The
/// address asked for is never logged, as it may carry a token. `open` builds the
/// window and is not called when the popup is not granted.
fn grant_popup<P>(
    login_open: bool,
    popup_open: bool,
    allowed: bool,
    open: impl FnOnce() -> Option<P>,
) -> Option<P> {
    if !login_open || popup_open || !allowed {
        return None;
    }
    open()
}

/// The popup shares the login window's WebView2 environment, so the provider's
/// sign-in can hand its result back to SoundCloud. It is InPrivate like the
/// login window (that is set per window, not per environment), follows the same
/// navigation rule and opens no window of its own.
fn open_popup<R: Runtime>(
    app: &AppHandle<R>,
    features: tauri::webview::NewWindowFeatures,
) -> Option<WebviewWindow<R>> {
    let url = Url::parse("about:blank").ok()?;
    WebviewWindowBuilder::new(app, POPUP_WINDOW, WebviewUrl::External(url))
        .window_features(features)
        .title(POPUP_TITLE)
        .incognito(true)
        .on_navigation(login_window::allows_navigation)
        .on_new_window(|_, _| refuse_new_window())
        .build()
        .ok()
}

fn refuse_new_window<R: Runtime>() -> NewWindowResponse<R> {
    NewWindowResponse::Deny
}

/// Whether a login window event means the window is gone, and the popup with it.
fn closes_popup(event: &tauri::WindowEvent) -> bool {
    matches!(event, tauri::WindowEvent::Destroyed)
}

fn answer_popup<R: Runtime>(
    app: &AppHandle<R>,
    url: &Url,
    features: tauri::webview::NewWindowFeatures,
) -> NewWindowResponse<R> {
    let granted = grant_popup(
        app.get_webview_window(LOGIN_WINDOW).is_some(),
        app.get_webview_window(POPUP_WINDOW).is_some(),
        login_window::allows_navigation(url),
        || open_popup(app, features),
    );
    match granted {
        Some(window) => NewWindowResponse::Create { window },
        None => NewWindowResponse::Deny,
    }
}

/// SoundCloud in an InPrivate window of its own: nothing of the login stays in
/// the WebView2 profile, so Credential Manager holds the only copy.
fn open_login<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let url = Url::parse(LOGIN_URL).map_err(tauri::Error::InvalidUrl)?;
    let opener = app.clone();
    let login = WebviewWindowBuilder::new(app, LOGIN_WINDOW, WebviewUrl::External(url))
        .title("Log in to SoundCloud")
        // soundcloud.com scrolls sideways below about 1000 px.
        .inner_size(1040.0, 760.0)
        .incognito(true)
        .on_navigation(login_window::allows_navigation)
        .on_new_window(move |url, features| answer_popup(&opener, &url, features))
        .build()?;
    // However the login window goes (by hand too), its popup goes at once. The
    // popup is destroyed off the event handler, which must not touch windows.
    let gone = app.clone();
    login.on_window_event(move |event| {
        if closes_popup(event) {
            let app = gone.clone();
            tauri::async_runtime::spawn(async move {
                // If this fails, the user can still close the popup by hand.
                let _ = login_window::close(&app, POPUP_WINDOW);
            });
        }
    });
    Ok(())
}

/// Waits for the token cookie, stores the session, destroys the window and
/// checks the session. Ends quietly when the user closes the window.
async fn watch_login<R: Runtime>(app: AppHandle<R>, service: Arc<Client>, attempt: LoginAttempt) {
    let started = Instant::now();
    let session = loop {
        tokio::time::sleep(COOKIE_CHECK).await;
        let Some(window) = app.get_webview_window(LOGIN_WINDOW) else {
            // The user closed the login window: its popup goes with it.
            let _ = login_window::close(&app, POPUP_WINDOW);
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
    let cookies = gather_cookies(|url| login_window::cookies(window.clone(), url)).await?;
    let identity = login_window::evaluate(&window, IDENTITY_SCRIPT).await?;
    Session::capture(page_identity_from(&identity)?, &cookies)
}

/// The login's cookies, once the token is among them. The refresh token may be
/// the secure host's alone; a login without one is still a login.
async fn gather_cookies<F, Fut>(read: F) -> Option<Vec<Cookie>>
where
    F: Fn(&'static str) -> Fut,
    Fut: Future<Output = Option<Vec<Cookie>>>,
{
    let mut cookies = read(COOKIE_URL).await?;
    token_cookie(&cookies)?;
    if refresh_token_cookie(&cookies).is_none()
        && let Some(secure) = read(SECURE_COOKIE_URL).await
    {
        cookies.extend(secure);
    }
    Some(cookies)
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

    #[test]
    fn a_popup_request_from_the_login_opens_one_popup() {
        let mut opened = 0;

        let popup = grant_popup(true, false, true, || {
            opened += 1;
            Some("popup")
        });

        assert_eq!(popup, Some("popup"));
        assert_eq!(opened, 1);
    }

    #[test]
    fn a_second_request_while_a_popup_is_open_opens_none() {
        let mut opened = 0;

        let popup = grant_popup(true, true, true, || {
            opened += 1;
            Some("second")
        });

        assert_eq!(popup, None);
        assert_eq!(opened, 0);
    }

    #[test]
    fn no_popup_opens_without_the_login_window_or_for_a_page_that_is_not_https() {
        for (login_open, allowed) in [(false, true), (true, false)] {
            let mut opened = 0;

            let popup = grant_popup(login_open, false, allowed, || {
                opened += 1;
                Some("popup")
            });

            assert_eq!(popup, None);
            assert_eq!(opened, 0);
        }
    }

    #[test]
    fn only_the_main_window_is_granted_ipc_so_the_popup_gets_none() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities");
        let mut files = 0;
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|extension| extension != "json") {
                continue;
            }
            files += 1;
            let capability: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(capability["windows"], json!([MAIN_WINDOW]), "{path:?}");
            assert!(capability.get("webviews").is_none(), "{path:?}");
            assert!(capability.get("remote").is_none(), "{path:?}");
        }
        assert!(files > 0);
        assert_ne!(POPUP_WINDOW, MAIN_WINDOW);
    }

    #[test]
    fn the_popup_opens_no_window_of_its_own() {
        // Never dropped: dropping a Tauri type links the menu library, which the
        // test binary cannot load. A refusal holds nothing, so nothing leaks.
        let response = ManuallyDrop::new(refuse_new_window::<tauri::Wry>());

        assert!(matches!(*response, NewWindowResponse::Deny));
    }

    #[test]
    fn only_the_login_windows_destruction_takes_the_popup_with_it() {
        assert!(closes_popup(&tauri::WindowEvent::Destroyed));
        assert!(!closes_popup(&tauri::WindowEvent::Focused(true)));
    }

    #[derive(Default)]
    struct FakeWindows(Mutex<Vec<String>>);

    impl LoginWindows for FakeWindows {
        fn close(&self, label: &str) -> tauri::Result<()> {
            lock(&self.0).push(label.to_owned());
            Ok(())
        }
    }

    #[test]
    fn closing_the_login_destroys_the_popup_first() {
        let windows = FakeWindows::default();

        close_login_windows(&windows).unwrap();

        assert_eq!(*lock(&windows.0), [POPUP_WINDOW, LOGIN_WINDOW]);
    }

    /// Gathers from a jar that holds these cookies per address, and says which
    /// addresses were read.
    async fn gathered(
        jars: &[(&str, &[(&str, &str)])],
    ) -> (Option<Vec<(String, String)>>, Vec<String>) {
        let read = Mutex::new(Vec::new());
        let found = gather_cookies(|url| {
            lock(&read).push(url.to_owned());
            let jar = jars.iter().find(|(address, _)| *address == url);
            let cookies = jar.map(|(_, cookies)| {
                let cookie = |&(name, value): &(&str, &str)| Cookie {
                    name: name.to_owned(),
                    value: value.to_owned(),
                    domain: ".soundcloud.com".to_owned(),
                    path: "/".to_owned(),
                    secure: true,
                    http_only: false,
                    expires: None,
                };
                cookies.iter().map(cookie).collect::<Vec<_>>()
            });
            async move { cookies }
        })
        .await;
        let found = found.map(|cookies| {
            let pair = |cookie: Cookie| (cookie.name, cookie.value);
            cookies.into_iter().map(pair).collect()
        });
        (found, read.into_inner().unwrap())
    }

    fn pairs(cookies: &[(&str, &str)]) -> Option<Vec<(String, String)>> {
        let owned = |&(name, value): &(&str, &str)| (name.to_owned(), value.to_owned());
        Some(cookies.iter().map(owned).collect())
    }

    const BOTH: &[(&str, &str)] = &[
        ("oauth_token", "FAKEtoken"),
        ("oauth_refresh_token", "FAKErefresh"),
    ];

    #[tokio::test]
    async fn nothing_is_gathered_before_the_token_cookie_is_there() {
        let jars = [(COOKIE_URL, &[("sc_anonymous_id", "1")][..])];
        assert_eq!(gathered(&jars).await, (None, vec![COOKIE_URL.to_owned()]));
        assert_eq!(gathered(&[]).await, (None, vec![COOKIE_URL.to_owned()]));
    }

    #[tokio::test]
    async fn a_refresh_cookie_on_the_first_address_needs_no_second_read() {
        let jars = [(COOKIE_URL, BOTH)];
        assert_eq!(
            gathered(&jars).await,
            (pairs(BOTH), vec![COOKIE_URL.to_owned()])
        );
    }

    #[tokio::test]
    async fn a_missing_refresh_cookie_is_looked_for_on_the_secure_host() {
        let jars = [(COOKIE_URL, &BOTH[..1]), (SECURE_COOKIE_URL, &BOTH[1..])];
        assert_eq!(
            gathered(&jars).await,
            (
                pairs(BOTH),
                vec![COOKIE_URL.to_owned(), SECURE_COOKIE_URL.to_owned()]
            )
        );
    }

    #[tokio::test]
    async fn a_secure_host_that_cannot_be_read_still_gives_the_token() {
        let jars = [(COOKIE_URL, &BOTH[..1])];
        assert_eq!(
            gathered(&jars).await,
            (
                pairs(&BOTH[..1]),
                vec![COOKIE_URL.to_owned(), SECURE_COOKIE_URL.to_owned()]
            )
        );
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
            update: false,
            updatable: false,
            changes: None,
        };

        assert_eq!(
            serde_json::to_value(status).unwrap(),
            json!({
                "revision": 2,
                "state": "stopped",
                "message": "why",
                "imported": 3,
                "read": 4,
                "playlists": { "done": 1, "total": 2 },
                "update": false,
                "updatable": false,
                "changes": null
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
