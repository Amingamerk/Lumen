//! The login window of the separate Spotify playback account, its commands and
//! its event. Nothing here reads the import's session; what plays on the account
//! is `spotify_player.rs`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use tauri::webview::NewWindowResponse;
use tauri::{
    AppHandle, Emitter, Manager, Runtime, State, Url, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};
use tokio::sync::Mutex;

use super::spotify::{COOKIE_URL, LOGIN_URL};
use super::{IpcError, MAIN_WINDOW, login_window, search, spotify_player};
use crate::secrets::WindowsStore;
use crate::sources::spotify::{
    AccountCheck, FreeCheck, Login, PLAYBACK_CREDENTIAL_SERVICE, PLAYBACK_LIST_CREDENTIAL_SERVICE,
    PLAYBACK_LIST_PROFILE, PLAYBACK_PROFILE, PlaybackAccount, PlaybackAttempt, PlaybackStatus,
    PlayerPage, session_cookie, web_player::Paused,
};
use crate::state::Service;

/// Sent on every change of the playback account. Mirrored in `src/lib/ipc.ts`.
pub const SPOTIFY_PLAYBACK_CHANGED: &str = "spotify-playback-changed";

/// The login window's label. No capability may name it, so the remote pages it
/// shows cannot call into Rust.
const LOGIN_WINDOW: &str = "spotify-playback-login";
const TITLE: &str = "Log in with your separate free Spotify account";
/// Evaluated in the login page. The origin comes back with the values, so they
/// are known to belong to it. It reads which of the player's parts exist, and
/// nothing about the account itself.
const PAGE_SCRIPT: &str = r#"(() => {
  const has = (id) => document.querySelector(`[data-testid="${id}"]`) !== null;
  return [
    location.origin,
    document.readyState === 'complete',
    has('login-button'),
    has('now-playing-bar') || has('user-widget-link'),
    has('upgrade-button'),
  ];
})()"#;
/// How often the login window is looked at. Local, no network.
const LOOK_EVERY: Duration = Duration::from_secs(1);
const LOGIN_TIMEOUT: Duration = Duration::from_secs(600);

// Fixed texts: an error from the webview or the store is never passed on.
const TIMED_OUT: &str = "The Spotify playback sign-in took too long.";
const LOOKS_PREMIUM: &str = "That account looks like Spotify Premium. Lumen only plays through a \
                             separate free account, so nothing was saved.";

/// The playback account as the app runs it.
pub type Account = PlaybackAccount<WindowsStore>;

/// The playback account behind the commands.
pub struct SpotifyPlaybackHandle {
    account: Arc<Account>,
    /// Held while the login window or the profile is changed, so there is one
    /// window, and no profile is deleted under a newer one.
    turn: Arc<Mutex<()>>,
}

impl SpotifyPlaybackHandle {
    pub(super) fn shared(&self) -> Arc<Account> {
        Arc::clone(&self.account)
    }

    /// Whether songs may play on the account now: it is connected, and no sign-in
    /// or sign-out is changing it.
    pub fn usable(&self) -> bool {
        self.turn.try_lock().is_ok() && self.account.status().connected
    }

    /// The sign-in a search goes out with, from a browser that says this about
    /// itself.
    pub fn search_login(&self, user_agent: &str, languages: &[String]) -> Option<Login> {
        self.account.search_login(user_agent, languages)
    }

    /// Rises with every login and disconnect.
    pub fn generation(&self) -> u64 {
        self.account.generation()
    }

    /// The account's WebView2 data folder.
    pub fn profile(&self) -> std::path::PathBuf {
        self.account.profile().clone()
    }

    /// Puts what the safety gate says on the account's row. Whether that was
    /// news.
    pub fn show_paused(&self, paused: Option<Paused>) -> bool {
        self.account.set_paused(paused)
    }
}

/// Where this run keeps the account's cookie and profile. A `--list` run has
/// both of its own, so it never touches the user's.
fn names(list: bool) -> (&'static str, &'static str) {
    if list {
        (PLAYBACK_LIST_CREDENTIAL_SERVICE, PLAYBACK_LIST_PROFILE)
    } else {
        (PLAYBACK_CREDENTIAL_SERVICE, PLAYBACK_PROFILE)
    }
}

/// Takes up the stored account and deletes what an unfinished login left.
/// Sends nothing to Spotify.
pub fn start<R: Runtime>(app: &AppHandle<R>, list: bool) -> anyhow::Result<()> {
    let (credential, folder) = names(list);
    let profile = app.path().app_local_data_dir()?.join(folder);
    let sink = app.clone();
    let account = Arc::new(Account::new(
        WindowsStore::new(credential),
        profile,
        move |status| {
            // A failure means the window is gone: nobody is left to tell.
            let _ = sink.emit_to(MAIN_WINDOW, SPOTIFY_PLAYBACK_CHANGED, status);
        },
    ));
    let turn = Arc::new(Mutex::new(()));
    let (leftover, waiting) = (Arc::clone(&account), Arc::clone(&turn));
    tauri::async_runtime::spawn(async move {
        let _turn = waiting.lock().await;
        leftover.remove_leftovers().await;
    });
    app.manage(SpotifyPlaybackHandle { account, turn });
    Ok(())
}

// The commands are `async` because building a window or reading cookies in a
// synchronous command deadlocks on Windows (wry#583).

fn needs_relogin(status: &PlaybackStatus) -> bool {
    status.connected && status.paused == Some(Paused::Login)
}

#[tauri::command]
pub async fn get_spotify_playback(
    handle: State<'_, SpotifyPlaybackHandle>,
) -> Result<PlaybackStatus, IpcError> {
    Ok(handle.account.status())
}

/// Opens the login window, or focuses the one already open. Replaces an
/// account paused because Spotify needs a fresh login.
#[tauri::command]
pub async fn connect_spotify_playback<R: Runtime>(
    app: AppHandle<R>,
    handle: State<'_, SpotifyPlaybackHandle>,
) -> Result<(), IpcError> {
    let _turn = handle.turn.lock().await;
    let status = handle.account.status();
    if needs_relogin(&status) {
        // Release the profile before `begin_login` removes it. This account is
        // separate from Spotify import and never changes the import session.
        spotify_player::leave(&app);
        spotify_player::shutdown(&app).await;
        close_login(&app)?;
    } else if status.connected {
        return Ok(());
    }
    if let Some(window) = app.get_webview_window(LOGIN_WINDOW) {
        window.unminimize()?;
        return Ok(window.set_focus()?);
    }
    let attempt = handle.account.begin_login().await?;
    if let Err(error) = open_login(&app, handle.account.profile().clone()) {
        handle.account.abandon(attempt, None).await;
        return Err(error.into());
    }
    let account = Arc::clone(&handle.account);
    tauri::async_runtime::spawn(watch_login(app, account, attempt));
    Ok(())
}

/// Forgets the playback account: its cookie and its profile folder.
#[tauri::command]
pub async fn disconnect_spotify_playback<R: Runtime>(
    app: AppHandle<R>,
    handle: State<'_, SpotifyPlaybackHandle>,
) -> Result<(), IpcError> {
    disconnect_account(&app, handle.inner()).await
}

pub(super) async fn disconnect_account<R: Runtime>(
    app: &AppHandle<R>,
    handle: &SpotifyPlaybackHandle,
) -> Result<(), IpcError> {
    let turn = handle.turn.lock().await;
    // A song playing on the account goes on from its match. Wait for the hidden
    // player window to release the profile before deleting it below.
    spotify_player::leave(app);
    spotify_player::shutdown(app).await;
    // First, so the login window lets go of the profile too.
    let closed = close_login(app);
    // This also cancels the window's attempt, so it cannot save again.
    let disconnected = handle.account.disconnect().await;
    drop(turn);
    // What its searches found goes with it.
    search::account_changed(app, Service::Spotify);
    disconnected?;
    Ok(closed?)
}

/// Closes the login window, if one is open.
pub fn close_login<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    login_window::close(app, LOGIN_WINDOW)
}

/// The web player in a window on the playback account's own profile, which
/// keeps its cookies: the player will need them.
fn open_login<R: Runtime>(app: &AppHandle<R>, profile: std::path::PathBuf) -> tauri::Result<()> {
    let url = Url::parse(LOGIN_URL).map_err(tauri::Error::InvalidUrl)?;
    WebviewWindowBuilder::new(app, LOGIN_WINDOW, WebviewUrl::External(url))
        .title(TITLE)
        // Wide enough for the web player to show its upgrade button.
        .inner_size(1280.0, 800.0)
        // Kept from shrinking, or the button could hide and a free account be refused.
        .min_inner_size(1280.0, 600.0)
        .data_directory(profile)
        .additional_browser_args(spotify_player::BROWSER_ARGS)
        .on_navigation(login_window::allows_navigation)
        // A second window would hold the profile after this one is destroyed.
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .build()?;
    Ok(())
}

/// How a login window's attempt ends.
enum End {
    /// A free account is signed in: its `sp_dc`.
    SignedIn(String),
    /// Nothing is saved, for this reason if there is one to give.
    Nothing(Option<&'static str>),
}

/// Waits until the account can be judged, then destroys the window and stores
/// the session or deletes the profile. Closing the window cancels the login.
async fn watch_login<R: Runtime>(
    app: AppHandle<R>,
    account: Arc<Account>,
    attempt: PlaybackAttempt,
) {
    let started = Instant::now();
    let mut check = FreeCheck::default();
    let end = loop {
        tokio::time::sleep(LOOK_EVERY).await;
        if !account.is_current(attempt) {
            return;
        }
        let Some(window) = app.get_webview_window(LOGIN_WINDOW) else {
            break End::Nothing(None);
        };
        if let Some(end) = look(window, &mut check).await {
            break end;
        }
        if started.elapsed() > LOGIN_TIMEOUT {
            break End::Nothing(Some(TIMED_OUT));
        }
    };
    let handle = app.state::<SpotifyPlaybackHandle>();
    let turn = handle.turn.lock().await;
    // A replaced or cancelled attempt leaves the window to the one after it.
    if !account.is_current(attempt) {
        return;
    }
    // If this fails, the user can still close the window by hand.
    let _ = close_login(&app);
    match end {
        End::SignedIn(sp_dc) => match account.complete_login(attempt, &sp_dc) {
            Ok(true) => spotify_player::signed_in(&app),
            Ok(false) => {}
            Err(_) => account.save_failed(attempt).await,
        },
        End::Nothing(problem) => account.abandon(attempt, problem).await,
    }
    drop(turn);
    search::account_changed(&app, Service::Spotify);
}

/// What one look at the login window settles, if anything.
async fn look<R: Runtime>(window: WebviewWindow<R>, check: &mut FreeCheck) -> Option<End> {
    let page = login_window::evaluate(&window, PAGE_SCRIPT)
        .await
        .and_then(|result| page_from(&result));
    match check.look(page.as_ref(), Instant::now()) {
        AccountCheck::NotYet => None,
        AccountCheck::NoUpgradeButton => Some(End::Nothing(Some(LOOKS_PREMIUM))),
        AccountCheck::Free => {
            let cookies = login_window::cookies(window, COOKIE_URL).await?;
            Some(End::SignedIn(session_cookie(&cookies)?.to_owned()))
        }
    }
}

/// Decodes the JSON that evaluating [`PAGE_SCRIPT`] hands back.
fn page_from(result: &str) -> Option<PlayerPage> {
    let (origin, ready, login_button, player, upgrade_button) =
        serde_json::from_str(result).ok()?;
    Some(PlayerPage {
        origin,
        ready,
        login_button,
        player,
        upgrade_button,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_run_keeps_its_playback_account_away_from_the_users() {
        assert_eq!(
            names(false),
            ("lumen-spotify-playback", "spotify-playback-profile")
        );
        assert_eq!(
            names(true),
            (
                "lumen-spotify-playback-list",
                "spotify-playback-profile-list"
            )
        );
    }

    #[test]
    fn only_a_connected_login_pause_replaces_the_playback_account_login() {
        let paused_login = PlaybackStatus {
            revision: 1,
            connected: true,
            problem: None,
            paused: Some(Paused::Login),
        };
        let connected = PlaybackStatus {
            paused: None,
            ..paused_login.clone()
        };
        let disconnected = PlaybackStatus {
            connected: false,
            ..paused_login.clone()
        };

        assert!(needs_relogin(&paused_login));
        assert!(!needs_relogin(&connected));
        assert!(!needs_relogin(&disconnected));
    }

    #[test]
    fn the_login_window_is_its_own_and_may_load_its_page() {
        assert_ne!(LOGIN_WINDOW, MAIN_WINDOW);
        // Apart from the import's window, so one login never reads the other's.
        assert_ne!(LOGIN_WINDOW, "spotify-login");
        assert!(login_window::allows_navigation(
            &Url::parse(LOGIN_URL).unwrap()
        ));
    }

    #[test]
    fn reads_the_player_page_from_a_script_result() {
        let result = r#"["https://open.spotify.com",true,false,true,false]"#;

        assert_eq!(
            page_from(result),
            Some(PlayerPage {
                origin: "https://open.spotify.com".to_owned(),
                ready: true,
                login_button: false,
                player: true,
                upgrade_button: false,
            })
        );
        for other in ["", "null", "{}", r#"["https://open.spotify.com",true]"#] {
            assert_eq!(page_from(other), None, "{other:?}");
        }
    }
}
