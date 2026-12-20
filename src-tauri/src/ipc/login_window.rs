//! What a service's login window takes: building, watching, reading and closing
//! it. The callers are `async`, because building a window or reading cookies in a
//! synchronous command deadlocks on Windows (wry#583). What a window may load,
//! and what keeps its session apart, is each service's own choice.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, Runtime, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tokio::sync::oneshot;
use tokio::time::Instant;

use super::lock;
use crate::sources::youtube::Cookie;

const SCRIPT_TIMEOUT: Duration = Duration::from_secs(10);
/// How often a watched login window is looked at. Local, no network. Looking
/// often closes the window soon after the sign-in, before a heavy web player
/// has loaded.
const LOOK_EVERY: Duration = Duration::from_secs(1);
const LOGIN_TIMEOUT: Duration = Duration::from_secs(600);

/// A service's login window: its label, its title, the page it starts on and its
/// size. No capability may name the label, so the remote pages it shows cannot
/// call into Rust.
pub struct LoginWindow {
    pub label: &'static str,
    pub title: &'static str,
    pub url: &'static str,
    pub size: (f64, f64),
}

/// Where a login window keeps what the sign-in leaves behind. Never the app's
/// own profile.
pub enum Profile {
    /// InPrivate: nothing of the login stays in the WebView2 profile.
    Private,
    /// A WebView2 data folder of the login's own, which keeps its cookies.
    Folder(PathBuf),
}

impl LoginWindow {
    /// What every login window is built from. The caller adds its own guards.
    pub fn builder<'a, R: Runtime, M: Manager<R>>(
        &self,
        app: &'a M,
        profile: Profile,
    ) -> tauri::Result<WebviewWindowBuilder<'a, R, M>> {
        let url = Url::parse(self.url).map_err(tauri::Error::InvalidUrl)?;
        let builder = WebviewWindowBuilder::new(app, self.label, WebviewUrl::External(url))
            .title(self.title)
            .inner_size(self.size.0, self.size.1);
        Ok(match profile {
            Profile::Private => builder.incognito(true),
            Profile::Folder(folder) => builder.data_directory(folder),
        })
    }
}

/// Brings an open login window forward.
pub fn focus<R: Runtime>(window: &WebviewWindow<R>) -> tauri::Result<()> {
    window.unminimize()?;
    window.set_focus()
}

/// The answer of a window that opens no other.
pub fn refuse_new_window<R: Runtime>() -> NewWindowResponse<R> {
    NewWindowResponse::Deny
}

/// How watching a login window ends.
#[derive(Debug, PartialEq, Eq)]
pub enum Watched<T> {
    Found(T),
    /// The window is gone, or is no longer the watcher's to read.
    Closed,
    TimedOut,
}

/// Looks at the window every second until `look` finds something, `window` has
/// none to give or ten minutes have passed.
pub async fn watch<W, T, F>(
    window: impl Fn() -> Option<W>,
    mut look: impl FnMut(W) -> F,
) -> Watched<T>
where
    F: Future<Output = Option<T>>,
{
    let started = Instant::now();
    loop {
        tokio::time::sleep(LOOK_EVERY).await;
        let Some(window) = window() else {
            return Watched::Closed;
        };
        if let Some(found) = look(window).await {
            return Watched::Found(found);
        }
        if started.elapsed() > LOGIN_TIMEOUT {
            return Watched::TimedOut;
        }
    }
}

/// What became of a watched login's attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settled {
    /// Whether the attempt still owns the window: a replaced or cancelled one
    /// leaves it to the attempt that came after.
    pub ours: bool,
    pub stored: bool,
}

/// Stores the session the watch found, or says why there is none to keep:
/// `complete` stores it, `fail` takes `save_failed` or `timed_out`, and both
/// answer whether the attempt was still the current one.
pub fn settle<S, E>(
    session: Option<S>,
    complete: impl FnOnce(&S) -> Result<bool, E>,
    fail: impl FnOnce(&'static str) -> bool,
    save_failed: &'static str,
    timed_out: &'static str,
) -> Settled {
    let (ours, stored) = match &session {
        Some(session) => match complete(session) {
            Ok(stored) => (stored, stored),
            Err(_) => (fail(save_failed), false),
        },
        None => (fail(timed_out), false),
    };
    Settled { ours, stored }
}

/// Closes the login window with this label, if it is open. Destroyed, not
/// closed: the page gets no say, and the memory comes back.
pub fn close<R: Runtime>(app: &AppHandle<R>, label: &str) -> tauri::Result<()> {
    match app.get_webview_window(label) {
        Some(window) => window.destroy(),
        None => Ok(()),
    }
}

/// Social sign-ins leave the service's site and come back, so any HTTPS page may
/// load.
pub fn allows_navigation(url: &Url) -> bool {
    url.scheme() == "https" || url.as_str() == "about:blank"
}

/// The cookies a request to `url` carries, `HttpOnly` ones included.
pub fn cookies<R: Runtime>(
    window: WebviewWindow<R>,
    url: &str,
) -> impl Future<Output = Option<Vec<Cookie>>> + use<R> {
    // Parsed first: the future then borrows nothing, which a watched look needs
    // to move between threads.
    let url = Url::parse(url).ok();
    async move {
        let url = url?;
        // Reading cookies on the main thread deadlocks on Windows.
        let cookies = tauri::async_runtime::spawn_blocking(move || window.cookies_for_url(url))
            .await
            .ok()?
            .ok()?;
        Some(cookies.iter().map(Cookie::from).collect())
    }
}

/// The JSON that evaluating `script` in the window's page hands back.
pub async fn evaluate<R: Runtime>(window: &WebviewWindow<R>, script: &str) -> Option<String> {
    let (sender, receiver) = oneshot::channel();
    let sender = Mutex::new(Some(sender));
    window
        .eval_with_callback(script, move |result| {
            if let Some(sender) = lock(&sender).take() {
                // Nobody listens once the wait below has timed out.
                let _ = sender.send(result);
            }
        })
        .ok()?;
    tokio::time::timeout(SCRIPT_TIMEOUT, receiver)
        .await
        .ok()?
        .ok()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    fn a_login_window_stays_on_https() {
        let allowed = |url: &str| allows_navigation(&Url::parse(url).unwrap());

        assert!(allowed("https://accounts.google.com/o/oauth2/auth"));
        assert!(allowed("about:blank"));
        assert!(!allowed("http://accounts.spotify.com/login"));
        assert!(!allowed("spotify:track:1"));
        assert!(!allowed("file:///C:/secret"));
    }

    /// Looks until the `found_at`th look, with a window that is open for the
    /// first `open_for` asks. Returns how it ended, and the looks made.
    async fn watched(open_for: u32, found_at: u32) -> (Watched<u32>, u32) {
        let asks = Cell::new(0);
        let mut looks = 0;
        let end = watch(
            || {
                asks.set(asks.get() + 1);
                (asks.get() <= open_for).then_some(())
            },
            |()| {
                looks += 1;
                std::future::ready((looks == found_at).then_some(looks))
            },
        )
        .await;
        (end, looks)
    }

    #[tokio::test(start_paused = true)]
    async fn a_login_is_watched_until_something_is_found() {
        let started = tokio::time::Instant::now();

        assert_eq!(watched(10, 3).await, (Watched::Found(3), 3));
        assert_eq!(started.elapsed(), LOOK_EVERY * 3);
    }

    #[tokio::test(start_paused = true)]
    async fn a_closed_window_ends_the_watch() {
        assert_eq!(watched(2, 10).await, (Watched::Closed, 2));
    }

    #[tokio::test(start_paused = true)]
    async fn a_login_nobody_finishes_times_out() {
        let started = tokio::time::Instant::now();

        let (end, _) = watched(u32::MAX, u32::MAX).await;

        assert_eq!(end, Watched::TimedOut);
        assert_eq!(started.elapsed(), LOGIN_TIMEOUT + LOOK_EVERY);
    }

    fn settled(
        session: Option<()>,
        completed: Result<bool, ()>,
        fail_is_ours: bool,
    ) -> (Settled, Option<&'static str>) {
        let mut failed = None;
        let settled = settle(
            session,
            |()| completed,
            |problem| {
                failed = Some(problem);
                fail_is_ours
            },
            "save",
            "slow",
        );
        (settled, failed)
    }

    #[test]
    fn a_stored_login_owns_its_window() {
        let ours = Settled {
            ours: true,
            stored: true,
        };
        assert_eq!(settled(Some(()), Ok(true), false), (ours, None));
    }

    #[test]
    fn a_replaced_login_leaves_the_window_alone() {
        let not_ours = Settled {
            ours: false,
            stored: false,
        };
        assert_eq!(settled(Some(()), Ok(false), true), (not_ours, None));
    }

    #[test]
    fn a_login_that_was_not_saved_or_took_too_long_says_why() {
        for ours in [true, false] {
            let failed = Settled {
                ours,
                stored: false,
            };
            assert_eq!(settled(Some(()), Err(()), ours), (failed, Some("save")));
            assert_eq!(settled(None, Ok(true), ours), (failed, Some("slow")));
        }
    }
}
