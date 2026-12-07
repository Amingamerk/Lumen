//! Keeping yt-dlp current, on by default with a switch in Settings. The
//! webview only reads and flips the switch; Rust alone talks to GitHub.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::{AppHandle, Manager, Runtime, State};

use super::IpcError;
use super::library::{LibraryHandle, blocking};
use super::playback::AppResolver;
use crate::library::Library;
use crate::resolver::Sidecars;
use crate::resolver::update::{GitHub, Outcome, Updater, bundled_version};
use crate::sources::youtube::SystemClock;

/// The switch is kept in the library under this setting.
const SETTING: &str = "ytdlp_auto_update";
/// The updated copy and its record, in the app's local data folder.
pub(super) const FOLDER: &str = "yt-dlp-update";
/// The check waits this long after start, so it never slows the start down.
const START_DELAY: Duration = Duration::from_secs(30);

/// Whether the update is on, and whether a check is running.
#[derive(Clone)]
pub struct UpdateHandle {
    enabled: Arc<AtomicBool>,
    checking: Arc<AtomicBool>,
}

/// On unless the user turned it off.
fn enabled_in(library: Option<&Library>) -> bool {
    library
        .and_then(|library| library.setting(SETTING).ok().flatten())
        .is_none_or(|value| value != "off")
}

fn keep(library: &Library, enabled: bool) -> Result<(), IpcError> {
    library.set_setting(SETTING, if enabled { "on" } else { "off" })?;
    Ok(())
}

/// Takes up an earlier update at once, then checks for a newer one a little
/// later. Never fails the start.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    let library = super::library::open_shared(app);
    let handle = UpdateHandle {
        enabled: Arc::new(AtomicBool::new(enabled_in(library.as_deref()))),
        checking: Arc::new(AtomicBool::new(false)),
    };
    app.manage(handle.clone());
    run(app, handle, true);
}

/// Runs `take_up` on a blocking thread, releasing `hold` when it ends, panics
/// or is never run. Whether it ran to its end.
fn taken_up<H: Send + 'static>(
    hold: H,
    take_up: impl FnOnce() + Send + 'static,
) -> impl Future<Output = bool> {
    let task = tauri::async_runtime::spawn_blocking(move || {
        let _hold = hold;
        take_up();
    });
    async { task.await.is_ok() }
}

/// An updater over the resolver's yt-dlp copies.
fn updater(
    github: GitHub,
    resolver: &AppResolver,
    dir: PathBuf,
) -> Updater<GitHub, &Sidecars, SystemClock> {
    Updater::new(
        github,
        resolver.youtube.ytdlp(),
        SystemClock::default(),
        dir,
        bundled_version(),
    )
}

/// One check in the background, unless one is running already. At start an
/// earlier update is taken up first, and resolves wait for that.
fn run<R: Runtime>(app: &AppHandle<R>, handle: UpdateHandle, at_start: bool) {
    let Ok(dir) = app.path().app_local_data_dir().map(|dir| dir.join(FOLDER)) else {
        return;
    };
    let Some(resolver) = app.try_state::<Arc<AppResolver>>() else {
        return;
    };
    let resolver = Arc::clone(resolver.inner());
    if handle.checking.swap(true, Ordering::SeqCst) {
        return;
    }
    // Held from here, before any command can ask for the resolver's copy.
    let taking_up = at_start.then(|| {
        let hold = resolver.youtube.ytdlp().hold();
        let (resolver, dir) = (Arc::clone(&resolver), dir.clone());
        taken_up(hold, move || {
            if let Ok(github) = GitHub::new() {
                updater(github, &resolver, dir).take_up();
            }
        })
    });
    tauri::async_runtime::spawn(async move {
        if let Some(taking_up) = taking_up {
            if !taking_up.await {
                tracing::warn!("yt-dlp update: the earlier copy could not be checked");
            }
            tokio::time::sleep(START_DELAY).await;
        }
        if let Ok(github) = GitHub::new() {
            let updater = updater(github, &resolver, dir);
            let outcome = updater
                .check(|| handle.enabled.load(Ordering::SeqCst))
                .await;
            // A fixed text, nothing else.
            match &outcome {
                Outcome::Off | Outcome::NotDue => {}
                Outcome::Failed(_) => tracing::warn!("yt-dlp update: {}", describe(&outcome)),
                _ => tracing::info!("yt-dlp update: {}", describe(&outcome)),
            }
        }
        handle.checking.store(false, Ordering::SeqCst);
    });
}

fn describe(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Off => "off".into(),
        Outcome::NotDue => "checked today".into(),
        Outcome::UpToDate => "up to date".into(),
        Outcome::Updated(version) => format!("updated to {version}"),
        Outcome::Failed(error) => format!("failed: {error}"),
    }
}

#[tauri::command]
pub fn get_ytdlp_auto_update(handle: State<'_, UpdateHandle>) -> bool {
    handle.enabled.load(Ordering::SeqCst)
}

/// Turns the update on or off and keeps the choice. Turned on, a check runs
/// if none ran today. Answers with the switch as it now is.
#[tauri::command]
pub async fn set_ytdlp_auto_update<R: Runtime>(
    app: AppHandle<R>,
    handle: State<'_, UpdateHandle>,
    library: State<'_, LibraryHandle>,
    enabled: bool,
) -> Result<bool, IpcError> {
    let library = library.inner().clone();
    blocking(move || keep(library.library()?, enabled)).await?;
    let handle = handle.inner().clone();
    handle.enabled.store(enabled, Ordering::SeqCst);
    if enabled {
        run(&app, handle, false);
    }
    Ok(enabled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::testing::memory;

    #[tokio::test]
    async fn the_update_is_taken_up_off_the_async_thread_before_the_choice_is_given() {
        let sidecars = Sidecars::default();
        let caller = std::thread::current().id();
        let done = Arc::new(AtomicBool::new(false));
        let finished = Arc::clone(&done);

        let taking_up = taken_up(sidecars.hold(), move || {
            assert_ne!(std::thread::current().id(), caller);
            std::thread::sleep(Duration::from_millis(100));
            finished.store(true, Ordering::SeqCst);
        });
        let choice = async {
            sidecars.chosen_is_updated().await;
            done.load(Ordering::SeqCst)
        };
        let (taken, done_first) = tokio::join!(taking_up, choice);

        assert!(taken);
        assert!(done_first);
    }

    #[tokio::test]
    async fn a_take_up_that_fails_or_never_runs_holds_nothing() {
        let sidecars = Sidecars::default();

        assert!(!taken_up(sidecars.hold(), || panic!("broken record")).await);
        sidecars.chosen_is_updated().await;

        drop(taken_up(sidecars.hold(), || {}));
        sidecars.chosen_is_updated().await;
    }

    #[test]
    fn the_update_is_on_until_it_is_turned_off() {
        let (library, _) = memory();
        assert!(enabled_in(None));
        assert!(enabled_in(Some(&library)));

        keep(&library, false).unwrap();
        assert!(!enabled_in(Some(&library)));

        keep(&library, true).unwrap();
        assert!(enabled_in(Some(&library)));
    }
}
