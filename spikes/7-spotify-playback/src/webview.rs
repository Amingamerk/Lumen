//! The one WebView2 window: creating it, asking the page, watching response
//! statuses.

use std::{path::PathBuf, sync::Mutex, time::Duration};

use anyhow::{Context, anyhow};
use serde::de::DeserializeOwned;
use tauri::{AppHandle, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tokio::sync::{mpsc, oneshot};
use webview2_com::{
    Microsoft::Web::WebView2::Win32::ICoreWebView2_2, WebResourceResponseReceivedEventHandler,
    take_pwstr,
};
use windows_core::{Interface, PWSTR, w};

use crate::safety::{self, Seen};

const SCRIPT: &str = include_str!("../js/player.js");
pub const LOGIN_URL: &str =
    "https://accounts.spotify.com/login?continue=https%3A%2F%2Fopen.spotify.com%2F";
pub const PLAYER_URL: &str = "https://open.spotify.com/";

/// Opens a window on its own profile folder. It is in no capability, so the
/// page cannot call into Rust. `fake` loads the bundled stand-in page.
pub fn open(
    app: &AppHandle,
    profile: PathBuf,
    visible: bool,
    fake: bool,
) -> anyhow::Result<WebviewWindow> {
    let url = if fake {
        WebviewUrl::App("fake.html".into())
    } else {
        WebviewUrl::External(Url::parse("about:blank")?)
    };
    let window = WebviewWindowBuilder::new(app, "spotify", url)
        .title("Spike: use the SEPARATE FREE Spotify account only. Do not click during a run")
        .inner_size(1280.0, 800.0)
        .visible(visible)
        .focused(visible)
        .skip_taskbar(!visible)
        .data_directory(profile)
        .initialization_script(SCRIPT)
        .on_navigation(|url| {
            matches!(url.scheme(), "https" | "about") || url.host_str() == Some("tauri.localhost")
        })
        .build()?;
    Ok(window)
}

/// Reports every Spotify response as endpoint kind and status. Must be set up
/// before the first real navigation.
pub async fn watch_responses(
    window: &WebviewWindow,
) -> anyhow::Result<mpsc::UnboundedReceiver<Seen>> {
    let (seen_tx, seen_rx) = mpsc::unbounded_channel();
    let (done_tx, done_rx) = oneshot::channel();
    window.with_webview(move |platform| {
        let register = || -> windows_core::Result<()> {
            // SAFETY: COM calls on the thread that owns the webview.
            unsafe {
                let core: ICoreWebView2_2 = platform.controller().CoreWebView2()?.cast()?;
                let handler =
                    WebResourceResponseReceivedEventHandler::create(Box::new(move |_, args| {
                        let Some(args) = args else { return Ok(()) };
                        let request = args.Request()?;
                        let (mut uri, mut method) = (PWSTR::null(), PWSTR::null());
                        request.Uri(&mut uri)?;
                        let uri = take_pwstr(uri);
                        request.Method(&mut method)?;
                        let method = take_pwstr(method);
                        let response = args.Response()?;
                        let mut status = 0;
                        response.StatusCode(&mut status)?;
                        let mut retry_after = None;
                        if status == 429 {
                            let mut value = PWSTR::null();
                            let headers = response.Headers()?;
                            if headers.GetHeader(w!("Retry-After"), &mut value).is_ok() {
                                retry_after = Some(take_pwstr(value));
                            }
                        }
                        let status = u16::try_from(status).unwrap_or(0);
                        if let Some(seen) =
                            safety::classify(&method, &uri, status, retry_after.as_deref())
                        {
                            let _ = seen_tx.send(seen);
                        }
                        Ok(())
                    }));
                let mut token = 0;
                core.add_WebResourceResponseReceived(&handler, &mut token)
            }
        };
        let _ = done_tx.send(register().map_err(|e| e.to_string()));
    })?;
    done_rx
        .await
        .context("the webview closed")?
        .map_err(|e| anyhow!("cannot watch responses, so nothing is played: {e}"))?;
    Ok(seen_rx)
}

/// Runs a script in the page and reads its result.
pub async fn eval<T: DeserializeOwned>(window: &WebviewWindow, script: &str) -> anyhow::Result<T> {
    let (tx, rx) = oneshot::channel();
    let tx = Mutex::new(Some(tx));
    window.eval_with_callback(script, move |result| {
        if let Some(tx) = tx.lock().ok().and_then(|mut tx| tx.take()) {
            let _ = tx.send(result);
        }
    })?;
    let raw = tokio::time::timeout(Duration::from_secs(10), rx)
        .await
        .context("the page did not answer")??;
    // The error is dropped: it can quote page content.
    serde_json::from_str(&raw).map_err(|_| anyhow!("unexpected answer from the page"))
}

/// Calls a function of the injected script. `None` until the script is there.
pub async fn call<T: DeserializeOwned>(
    window: &WebviewWindow,
    call: &str,
) -> anyhow::Result<Option<T>> {
    eval(window, &format!("window.__lumenSpike?.{call} ?? null")).await
}

/// The login cookie in this window's profile.
pub fn sp_dc(window: &WebviewWindow) -> anyhow::Result<Option<String>> {
    let cookies = window.cookies_for_url(Url::parse(PLAYER_URL)?)?;
    Ok(cookies
        .iter()
        .find(|cookie| {
            let domain = cookie.domain().unwrap_or("").trim_start_matches('.');
            cookie.name() == "sp_dc"
                && safety::is_spotify_host(domain)
                && !cookie.value().is_empty()
        })
        .map(|cookie| cookie.value().to_owned()))
}
