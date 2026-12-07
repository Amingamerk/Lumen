//! Disconnects every connected service while collecting independent failures.

use std::future::Future;
use std::pin::Pin;

use serde::Serialize;
use tauri::{AppHandle, Runtime, State};

use super::{IpcError, account, soundcloud, spotify, spotify_playback};

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct DisconnectFailure {
    pub service: String,
    pub message: String,
}

type DisconnectFuture<'a> = Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>>;
type DisconnectAction<'a> = Box<dyn FnOnce() -> DisconnectFuture<'a> + Send + 'a>;

#[tauri::command]
pub async fn disconnect_all_services<R: Runtime>(
    app: AppHandle<R>,
    youtube_handle: State<'_, account::AccountHandle>,
    soundcloud_handle: State<'_, soundcloud::SoundCloudHandle>,
    spotify_import_handle: State<'_, spotify::SpotifyHandle>,
    spotify_playback_handle: State<'_, spotify_playback::SpotifyPlaybackHandle>,
) -> Result<Vec<DisconnectFailure>, IpcError> {
    let actions: [(&str, DisconnectAction<'_>); 4] = [
        (
            "YouTube Music",
            Box::new(|| {
                Box::pin(async {
                    account::disconnect_account(&app, youtube_handle.inner())
                        .await
                        .map_err(|error| error.to_string())
                }) as DisconnectFuture<'_>
            }),
        ),
        (
            "SoundCloud",
            Box::new(|| {
                Box::pin(async {
                    soundcloud::disconnect_account(&app, soundcloud_handle.inner())
                        .await
                        .map_err(|error| error.to_string())
                }) as DisconnectFuture<'_>
            }),
        ),
        (
            "Spotify import",
            Box::new(|| {
                Box::pin(async {
                    spotify::disconnect_import(&app, spotify_import_handle.inner())
                        .await
                        .map_err(|error| error.to_string())
                }) as DisconnectFuture<'_>
            }),
        ),
        (
            "Spotify playback",
            Box::new(|| {
                Box::pin(async {
                    spotify_playback::disconnect_account(&app, spotify_playback_handle.inner())
                        .await
                        .map_err(|error| error.to_string())
                }) as DisconnectFuture<'_>
            }),
        ),
    ];

    // Tauri needs a Result from an async command that borrows state.
    Ok(run_disconnects(actions).await)
}

async fn run_disconnects<'a>(
    actions: [(&'static str, DisconnectAction<'a>); 4],
) -> Vec<DisconnectFailure> {
    let mut failures = Vec::new();
    for (service, disconnect) in actions {
        if let Err(message) = disconnect().await {
            failures.push(DisconnectFailure {
                service: service.to_owned(),
                message,
            });
        }
    }
    failures
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::{DisconnectAction, DisconnectFailure, DisconnectFuture, run_disconnects};

    #[tokio::test]
    async fn calls_every_disconnect_once_and_reports_all_failures() {
        let youtube_calls = AtomicUsize::new(0);
        let soundcloud_calls = AtomicUsize::new(0);
        let spotify_import_calls = AtomicUsize::new(0);
        let spotify_playback_calls = AtomicUsize::new(0);

        let actions: [(&str, DisconnectAction<'_>); 4] = [
            (
                "YouTube Music",
                Box::new(|| {
                    youtube_calls.fetch_add(1, Ordering::Relaxed);
                    Box::pin(async { Err("credential store unavailable".to_owned()) })
                        as DisconnectFuture<'_>
                }),
            ),
            (
                "SoundCloud",
                Box::new(|| {
                    soundcloud_calls.fetch_add(1, Ordering::Relaxed);
                    Box::pin(async { Ok(()) }) as DisconnectFuture<'_>
                }),
            ),
            (
                "Spotify import",
                Box::new(|| {
                    spotify_import_calls.fetch_add(1, Ordering::Relaxed);
                    Box::pin(async { Err("library unavailable".to_owned()) })
                        as DisconnectFuture<'_>
                }),
            ),
            (
                "Spotify playback",
                Box::new(|| {
                    spotify_playback_calls.fetch_add(1, Ordering::Relaxed);
                    Box::pin(async { Err("profile is in use".to_owned()) }) as DisconnectFuture<'_>
                }),
            ),
        ];

        let failures = run_disconnects(actions).await;

        assert_eq!(youtube_calls.load(Ordering::Relaxed), 1);
        assert_eq!(soundcloud_calls.load(Ordering::Relaxed), 1);
        assert_eq!(spotify_import_calls.load(Ordering::Relaxed), 1);
        assert_eq!(spotify_playback_calls.load(Ordering::Relaxed), 1);
        assert_eq!(
            failures,
            [
                DisconnectFailure {
                    service: "YouTube Music".to_owned(),
                    message: "credential store unavailable".to_owned(),
                },
                DisconnectFailure {
                    service: "Spotify import".to_owned(),
                    message: "library unavailable".to_owned(),
                },
                DisconnectFailure {
                    service: "Spotify playback".to_owned(),
                    message: "profile is in use".to_owned(),
                },
            ]
        );
    }
}
