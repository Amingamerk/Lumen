//! Ending the player window, and waiting until WebView2 has let it go.

use std::future::Future;
use std::time::Duration;

use tauri::{AppHandle, Manager, Runtime};

use super::SpotifyPlayer;
use super::window::PLAYER_WINDOW;

/// How often, and how many times, a closing window is looked for.
const GONE_PAUSE: Duration = Duration::from_millis(50);
const GONE_TRIES: u32 = 100;
/// Give a forced destroy another short chance to finish.
const FORCE_GONE_PAUSE: Duration = Duration::from_millis(50);
const FORCE_GONE_TRIES: u32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ShutdownLog {
    Started,
    ForceDestroy,
    Gone,
    StillOpen,
}

#[derive(Clone, Copy)]
pub(super) struct ShutdownWaits {
    gone_tries: u32,
    gone_pause: Duration,
    force_tries: u32,
    force_pause: Duration,
}

pub(super) const SHUTDOWN_WAITS: ShutdownWaits = ShutdownWaits {
    gone_tries: GONE_TRIES,
    gone_pause: GONE_PAUSE,
    force_tries: FORCE_GONE_TRIES,
    force_pause: FORCE_GONE_PAUSE,
};

pub(super) trait ShutdownWindow {
    fn exists(&self) -> bool;
    fn destroy(&mut self);
    fn log(&mut self, event: ShutdownLog);
}

/// Destroys the window, retries once if it outlives the bounded wait, and logs
/// whether it was released. The wait callback keeps this testable without
/// sleeping in fake-window tests.
pub(super) async fn shutdown_with<W, Wait, WaitFuture>(
    window: &mut W,
    mut wait: Wait,
    waits: ShutdownWaits,
) where
    W: ShutdownWindow,
    Wait: FnMut(Duration) -> WaitFuture,
    WaitFuture: Future<Output = ()>,
{
    if !window.exists() {
        return;
    }

    window.log(ShutdownLog::Started);
    window.destroy();
    for _ in 0..waits.gone_tries {
        if !window.exists() {
            window.log(ShutdownLog::Gone);
            return;
        }
        wait(waits.gone_pause).await;
    }
    if !window.exists() {
        window.log(ShutdownLog::Gone);
        return;
    }

    window.log(ShutdownLog::ForceDestroy);
    window.destroy();
    for _ in 0..waits.force_tries {
        if !window.exists() {
            window.log(ShutdownLog::Gone);
            return;
        }
        wait(waits.force_pause).await;
    }
    if window.exists() {
        window.log(ShutdownLog::StillOpen);
    } else {
        window.log(ShutdownLog::Gone);
    }
}

/// Force-destroys the player window during app exit, if one is still present.
pub fn close_window<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let Some(window) = app.get_webview_window(PLAYER_WINDOW) else {
        return Ok(());
    };
    tracing::info!("Spotify playback window shutdown started");
    tracing::info!("destroying Spotify playback window during app shutdown");
    let result = window.destroy();
    if app.get_webview_window(PLAYER_WINDOW).is_none() {
        tracing::info!("Spotify playback window is gone");
    }
    result
}

/// Shuts down the hidden player and waits for WebView2 to release its profile.
pub async fn shutdown<R: Runtime>(app: &AppHandle<R>) {
    let Some(player) = app.try_state::<SpotifyPlayer>() else {
        let _ = close_window(app);
        return;
    };
    let _shutdown = player.shutdown.lock().await;
    let mut window = PlayerWindowShutdown { app };
    shutdown_with(&mut window, tokio::time::sleep, SHUTDOWN_WAITS).await;
}

pub(super) struct PlayerWindowShutdown<'a, R: Runtime> {
    pub app: &'a AppHandle<R>,
}

impl<R: Runtime> ShutdownWindow for PlayerWindowShutdown<'_, R> {
    fn exists(&self) -> bool {
        self.app.get_webview_window(PLAYER_WINDOW).is_some()
    }

    fn destroy(&mut self) {
        if let Some(window) = self.app.get_webview_window(PLAYER_WINDOW) {
            let _ = window.destroy();
        }
    }

    fn log(&mut self, event: ShutdownLog) {
        match event {
            ShutdownLog::Started => tracing::info!("Spotify playback window shutdown started"),
            ShutdownLog::ForceDestroy => {
                tracing::warn!("Spotify playback window did not close; destroying it")
            }
            ShutdownLog::Gone => tracing::info!("Spotify playback window is gone"),
            ShutdownLog::StillOpen => {
                tracing::warn!("Spotify playback window is still present after destroy")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeShutdownWindow {
        open: bool,
        destroy_closes_on: Option<u32>,
        destroy_calls: u32,
        logs: Vec<ShutdownLog>,
    }

    impl ShutdownWindow for FakeShutdownWindow {
        fn exists(&self) -> bool {
            self.open
        }

        fn destroy(&mut self) {
            self.destroy_calls += 1;
            if self.destroy_closes_on == Some(self.destroy_calls) {
                self.open = false;
            }
        }

        fn log(&mut self, event: ShutdownLog) {
            self.logs.push(event);
        }
    }

    fn test_waits(gone_tries: u32) -> ShutdownWaits {
        ShutdownWaits {
            gone_tries,
            gone_pause: Duration::ZERO,
            force_tries: 2,
            force_pause: Duration::ZERO,
        }
    }

    #[tokio::test]
    async fn a_window_gone_after_the_first_destroy_is_logged_once() {
        let mut window = FakeShutdownWindow {
            open: true,
            destroy_closes_on: Some(1),
            destroy_calls: 0,
            logs: Vec::new(),
        };

        shutdown_with(&mut window, |_| std::future::ready(()), test_waits(3)).await;

        assert_eq!(window.destroy_calls, 1);
        assert_eq!(window.logs, [ShutdownLog::Started, ShutdownLog::Gone]);
    }

    #[tokio::test]
    async fn a_stuck_window_is_destroyed_again_and_then_gone() {
        let mut window = FakeShutdownWindow {
            open: true,
            destroy_closes_on: Some(2),
            destroy_calls: 0,
            logs: Vec::new(),
        };
        let mut waits = 0;

        shutdown_with(
            &mut window,
            |_| {
                waits += 1;
                std::future::ready(())
            },
            test_waits(3),
        )
        .await;

        assert_eq!(window.destroy_calls, 2);
        assert_eq!(waits, 3);
        assert!(!window.open);
        assert_eq!(
            window.logs,
            [
                ShutdownLog::Started,
                ShutdownLog::ForceDestroy,
                ShutdownLog::Gone
            ]
        );
    }

    #[tokio::test]
    async fn a_window_still_stuck_after_the_second_destroy_is_logged() {
        let mut window = FakeShutdownWindow {
            open: true,
            destroy_closes_on: None,
            destroy_calls: 0,
            logs: Vec::new(),
        };
        let mut waits = 0;

        shutdown_with(
            &mut window,
            |_| {
                waits += 1;
                std::future::ready(())
            },
            test_waits(3),
        )
        .await;

        assert_eq!(window.destroy_calls, 2);
        assert_eq!(waits, 5);
        assert!(window.open);
        assert_eq!(
            window.logs,
            [
                ShutdownLog::Started,
                ShutdownLog::ForceDestroy,
                ShutdownLog::StillOpen
            ]
        );
    }

    #[tokio::test]
    async fn an_already_gone_window_does_nothing() {
        let mut window = FakeShutdownWindow {
            open: false,
            destroy_closes_on: Some(1),
            destroy_calls: 0,
            logs: Vec::new(),
        };

        shutdown_with(&mut window, |_| std::future::ready(()), test_waits(3)).await;

        assert_eq!(window.destroy_calls, 0);
        assert!(window.logs.is_empty());
    }
}
