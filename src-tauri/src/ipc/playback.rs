//! Playing a live song: the player shows it at once, the resolver of its
//! service finds its stream, and the player loads it if it is still wanted.

use std::sync::Arc;

use tauri::{AppHandle, Manager, Runtime};

use super::account::AccountHandle;
#[cfg(debug_assertions)]
use super::break_url::BreakUrl;
use super::player::{Pending, PlayerHandle};
use super::soundcloud::SoundCloudHandle;
use super::{EventSink, IpcError};
use crate::catalog::{SourceRef, TrackRow};
use crate::resolver::{ByService, Resolver, Sidecars, SoundCloudResolver, YtDlpResolver, jar_dir};
use crate::secrets::WindowsStore;
use crate::sources::youtube::{HttpTransport, SystemClock};

/// yt-dlp's cache, in the app's local data folder.
const CACHE_FOLDER: &str = "yt-dlp-cache";

type YouTubeResolver =
    YtDlpResolver<Sidecars, SystemClock, WindowsStore, HttpTransport, SystemClock>;

/// The resolver as the app runs it.
pub type AppResolver =
    ByService<YouTubeResolver, SoundCloudResolver<WindowsStore, HttpTransport, SystemClock>>;

/// Sets the resolver up, which sweeps leftover cookie files. Runs nothing.
pub fn start<R: Runtime>(app: &AppHandle<R>) -> anyhow::Result<()> {
    let cache = app.path().app_local_data_dir()?.join(CACHE_FOLDER);
    let youtube = Arc::clone(app.state::<AccountHandle>().youtube());
    let mut youtube_resolver = YouTubeResolver::new(
        Sidecars::bundled(),
        SystemClock::default(),
        youtube,
        jar_dir(),
        cache,
    );
    let soundcloud = Arc::clone(app.state::<SoundCloudHandle>().service());
    let mut soundcloud_resolver = SoundCloudResolver::new(soundcloud, SystemClock::default());
    if let Some(library) = super::library::open_shared(app) {
        youtube_resolver = youtube_resolver.keeping_in(Arc::clone(&library));
        soundcloud_resolver = soundcloud_resolver.clearing_marks_in(library);
    }
    app.manage(Arc::new(AppResolver {
        youtube: youtube_resolver,
        soundcloud: soundcloud_resolver,
    }));
    #[cfg(debug_assertions)]
    app.manage(BreakUrl::from_args(std::env::args_os()));
    Ok(())
}

/// Ends a resolve in progress, so no yt-dlp or Deno outlives the app.
pub fn stop<R: Runtime>(app: &AppHandle<R>) {
    if let Some(resolver) = app.try_state::<Arc<AppResolver>>() {
        resolver.youtube.shut_down();
    }
}

/// Drops every YouTube Music stream, as that account has changed. The library
/// is written on a blocking thread, never under the caller's lock. SoundCloud's
/// streams follow its own login.
pub fn forget_all<R: Runtime>(app: &AppHandle<R>) {
    if let Some(resolver) = app.try_state::<Arc<AppResolver>>() {
        let resolver = Arc::clone(resolver.inner());
        tauri::async_runtime::spawn_blocking(move || resolver.youtube.forget_all());
    }
}

/// Shows the song of the play command `press` as loading, then resolves and
/// plays it in the background. Nothing if a later play command has been made.
pub fn play_stream<R: Runtime>(
    app: &AppHandle<R>,
    player: &PlayerHandle,
    press: u64,
    source: SourceRef,
    row: TrackRow,
) -> Result<(), IpcError> {
    if let Some(pending) = player.begin_stream(app, press, source.clone(), row)? {
        resolve_in_background(app, pending, source);
    }
    Ok(())
}

/// Resolves `source` for the song that waits for it, and plays it.
pub fn resolve_in_background<R: Runtime>(app: &AppHandle<R>, pending: Pending, source: SourceRef) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let resolver = Arc::clone(app.state::<Arc<AppResolver>>().inner());
        let outcome = resolver
            .resolve(&source, || pending.wanted())
            .await
            .map(|stream| stream.media())
            .map_err(|error| error.to_string());
        #[cfg(debug_assertions)]
        let outcome = outcome.map(|media| match pending.wanted() {
            true => app.state::<BreakUrl>().apply(media),
            false => media,
        });
        if let Some(state) = pending.finish(outcome) {
            // A failure means the window is gone: nobody is left to tell.
            let _ = app.player_changed(&state);
        }
    });
}
