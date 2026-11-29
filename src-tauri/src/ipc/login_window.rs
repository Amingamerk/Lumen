//! What watching a service's login window takes: reading it and closing it. The
//! callers are `async`, because reading cookies in a synchronous command
//! deadlocks on Windows (wry#583).

use std::sync::Mutex;
use std::time::Duration;

use tauri::{AppHandle, Manager, Runtime, Url, WebviewWindow};
use tokio::sync::oneshot;

use super::lock;
use crate::sources::youtube::Cookie;

const SCRIPT_TIMEOUT: Duration = Duration::from_secs(10);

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
pub async fn cookies<R: Runtime>(window: WebviewWindow<R>, url: &str) -> Option<Vec<Cookie>> {
    let url = Url::parse(url).ok()?;
    // Reading cookies on the main thread deadlocks on Windows.
    let cookies = tauri::async_runtime::spawn_blocking(move || window.cookies_for_url(url))
        .await
        .ok()?
        .ok()?;
    Some(cookies.iter().map(Cookie::from).collect())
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
}
