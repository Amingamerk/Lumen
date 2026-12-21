//! Playing a live song: the player shows it at once, the resolver of its
//! service finds its stream, and the player loads it if it is still wanted.

use std::sync::Arc;

use tauri::{AppHandle, Manager, Runtime};
use tokio::sync::oneshot;

use super::account::AccountHandle;
#[cfg(debug_assertions)]
use super::break_url::BreakUrl;
use super::player::{Pending, PlayerHandle};
use super::soundcloud::SoundCloudHandle;
use super::{EventSink, IpcError};
use crate::audio::Media;
use crate::catalog::{SourceRef, TrackRow};
use crate::guard;
use crate::paths::AppPaths;
use crate::resolver::{ByService, Resolver, Sidecars, SoundCloudResolver, YtDlpResolver, jar_dir};
use crate::secrets::WindowsStore;
use crate::sources::youtube::{HttpTransport, SystemClock};

type YouTubeResolver =
    YtDlpResolver<Sidecars, SystemClock, WindowsStore, HttpTransport, SystemClock>;

/// The resolver as the app runs it.
pub type AppResolver =
    ByService<YouTubeResolver, SoundCloudResolver<WindowsStore, HttpTransport, SystemClock>>;

/// Sets the resolver up, which sweeps leftover cookie files. Runs nothing.
pub fn start<R: Runtime>(app: &AppHandle<R>, paths: &AppPaths) -> anyhow::Result<()> {
    let cache = paths.cache_dir.clone();
    let youtube = Arc::clone(app.state::<AccountHandle>().youtube());
    let mut youtube_resolver = YouTubeResolver::new(
        // A development build also looks in the source tree's sidecar folder.
        Sidecars::bundled(
            cfg!(debug_assertions)
                .then(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("binaries")),
        ),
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
        #[cfg(debug_assertions)]
        let loaded = |media| match pending.wanted() {
            true => app.state::<BreakUrl>().apply(media),
            false => media,
        };
        #[cfg(not(debug_assertions))]
        let loaded = |media| media;
        resolve_for(&pending, resolver.as_ref(), &source, &app, loaded).await;
    });
}

/// Resolves `source` and hands `pending` the outcome, also when resolving
/// panics, so that the song does not stay loading for good.
async fn resolve_for(
    pending: &Pending,
    resolver: &impl Resolver,
    source: &SourceRef,
    sink: &impl EventSink,
    loaded: impl FnOnce(Media) -> Media,
) {
    let finish = |outcome| {
        if let Some(state) = pending.finish(outcome) {
            // A failure means the window is gone: nobody is left to tell.
            let _ = sink.player_changed(&state);
        }
    };
    let give_up = || finish(Err(super::recovery::TASK_PANICKED.to_owned()));
    let task = async {
        let (tell, told) = oneshot::channel();
        let resolve = resolver.resolve_telling(source, || pending.wanted(), tell);
        let report = async {
            if let Ok(ready_at_ms) = told.await
                && let Some(state) = pending.waits(ready_at_ms)
            {
                let _ = sink.player_changed(&state);
            }
        };
        let (outcome, ()) = tokio::join!(resolve, report);
        let outcome = outcome
            .map(|stream| stream.media())
            .map_err(|error| error.to_string());
        finish(outcome.map(loaded));
    };
    guard::finishing(give_up, task).await;
}

#[cfg(test)]
mod tests {

    use super::super::tests::RecordingSink;
    use super::*;
    use crate::audio::{FakeEngine, LoadingStage, PlaybackStatus};
    use crate::resolver::{ResolveError, StreamInfo};

    /// Falls over instead of resolving.
    struct FallsOver;

    impl Resolver for FallsOver {
        async fn resolve(
            &self,
            _: &SourceRef,
            _: impl Fn() -> bool + Send + Sync,
        ) -> Result<StreamInfo, ResolveError> {
            panic!("the resolver fell over")
        }

        fn forget(&self, _: &SourceRef) {}

        fn forget_all(&self) {}
    }

    /// Waits for its URL to work, and says so.
    struct Waits;

    impl Resolver for Waits {
        async fn resolve(
            &self,
            _: &SourceRef,
            _: impl Fn() -> bool + Send + Sync,
        ) -> Result<StreamInfo, ResolveError> {
            unreachable!("the song that is shown is asked for by telling")
        }

        async fn resolve_telling(
            &self,
            _: &SourceRef,
            _: impl Fn() -> bool + Send + Sync,
            waiting: oneshot::Sender<u64>,
        ) -> Result<StreamInfo, ResolveError> {
            let _ = waiting.send(7_000);
            // The wait itself.
            tokio::task::yield_now().await;
            Err(ResolveError::Failed)
        }

        fn forget(&self, _: &SourceRef) {}

        fn forget_all(&self) {}
    }

    #[tokio::test]
    async fn each_stage_of_a_resolve_is_announced() {
        let player = PlayerHandle::with_tracks(
            Box::new(FakeEngine::default()),
            Box::new(crate::audio::FakeTracks::of(0)),
        );
        let sink = RecordingSink::default();
        let source = SourceRef::youtube("dQw4w9WgXcQ");
        let press = player.claim_press();
        let row = TrackRow::untagged("Paper".to_owned());
        let pending = player.begin_stream(&sink, press, source.clone(), row);
        let pending = pending.unwrap().unwrap();

        resolve_for(&pending, &Waits, &source, &sink, |media| media).await;

        let stages: Vec<_> = sink
            .states
            .borrow()
            .iter()
            .map(|s| s.loading_stage)
            .collect();
        assert_eq!(
            stages,
            [
                Some(LoadingStage::Resolving),
                Some(LoadingStage::Waiting { ready_at_ms: 7_000 }),
                None,
            ]
        );
    }

    #[tokio::test]
    async fn a_resolve_that_panics_does_not_leave_its_song_loading() {
        let player = PlayerHandle::with_tracks(
            Box::new(FakeEngine::default()),
            Box::new(crate::audio::FakeTracks::of(0)),
        );
        let sink = RecordingSink::default();
        let source = SourceRef::youtube("dQw4w9WgXcQ");
        let press = player.claim_press();
        let row = TrackRow::untagged("Paper".to_owned());
        let pending = player.begin_stream(&sink, press, source.clone(), row);
        let pending = pending.unwrap().unwrap();

        resolve_for(&pending, &FallsOver, &source, &sink, |media| media).await;

        let state = player.state();
        assert_eq!(state.status, PlaybackStatus::Error);
        assert!(state.error.unwrap().contains("Lumen ran into an error"));
        assert_eq!(sink.states.borrow().len(), 2);
    }
}
