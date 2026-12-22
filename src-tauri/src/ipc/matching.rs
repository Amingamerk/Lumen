//! Matching imported songs: the commands, the progress event and what starts
//! the queue again. The rules live in `matching`.

use std::sync::Arc;

use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use uuid::Uuid;

use super::account::AccountHandle;
use super::player::PlayerHandle;
use super::soundcloud::SoundCloudHandle;
use super::spotify::SpotifyHandle;
use super::{IpcError, MAIN_WINDOW, library};
use crate::matching::{MatchStatus, Matcher};
use crate::secrets::WindowsStore;
use crate::sources::youtube::{HttpTransport, SystemClock, in_background};

/// Sent on every step of the matching queue. Mirrored in `src/lib/ipc.ts`.
pub const MATCHING_CHANGED: &str = "matching-changed";

/// The matching queue as the app runs it.
type Service = Matcher<WindowsStore, HttpTransport, SystemClock>;

/// The matching queue behind the commands: there is none without a library.
pub struct MatchingHandle(Option<Arc<Service>>);

impl MatchingHandle {
    fn service(&self) -> Result<&Arc<Service>, IpcError> {
        let problem = || "there is no library to match songs in".to_owned();
        let service = self.0.as_ref();
        service.ok_or_else(|| IpcError::LibraryUnavailable(problem()))
    }
}

/// Sets the queue up, once the library, Spotify and YouTube Music are, and goes
/// on with the songs an earlier run left waiting, after the launch wait. It also
/// goes on by itself when YouTube Music can be asked again, as after a login.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    let youtube = Arc::clone(app.state::<AccountHandle>().youtube());
    let spotify = app.state::<SpotifyHandle>().shared();
    let soundcloud = Arc::clone(app.state::<SoundCloudHandle>().service());
    let service = library::open_shared(app)
        .zip(spotify)
        .map(|(library, spotify)| {
            let (sink, matched) = (app.clone(), app.clone());
            let service = Service::new(
                library,
                spotify,
                Arc::clone(&youtube),
                Arc::clone(&soundcloud),
                SystemClock::default(),
                move |status| {
                    // A failure means the window is gone: nobody is left to tell.
                    let _ = sink.emit_to(MAIN_WINDOW, MATCHING_CHANGED, status);
                },
            );
            let service = service.waiting_after_launch();
            Arc::new(service.telling_matches(move |track| {
                if let Some(player) = matched.try_state::<PlayerHandle>() {
                    // As above.
                    let _ = player.song_matched(&matched, track);
                }
            }))
        });
    app.manage(MatchingHandle(service.clone()));
    let Some(service) = service else {
        return;
    };
    run(Arc::clone(&service));
    let mut soundcloud_statuses = soundcloud.watch();
    let searcher = Arc::clone(&service);
    tauri::async_runtime::spawn(in_background(async move {
        // Runs here, so the changes its own searches announce meanwhile make
        // one look afterwards rather than a run each.
        while soundcloud_statuses.changed().await.is_ok() {
            if searcher.soundcloud_changed() {
                searcher.run().await;
            }
        }
    }));
    let mut statuses = youtube.watch();
    tauri::async_runtime::spawn(async move {
        while statuses.changed().await.is_ok() {
            if service.youtube_changed() {
                run(Arc::clone(&service));
            }
        }
    });
}

fn run(service: Arc<Service>) {
    tauri::async_runtime::spawn(in_background(async move { service.run().await }));
}

/// Matches what waits, unless something has stopped the queue. Called when an
/// import has finished; does nothing before [`start`].
pub fn songs_arrived<R: Runtime>(app: &AppHandle<R>) {
    if let Some(service) = app
        .try_state::<MatchingHandle>()
        .and_then(|handle| handle.0.clone())
    {
        run(service);
    }
}

/// Goes on also after a stop, because the user asked or saw to its cause. That
/// does not wait out the launch.
pub fn go_on<R: Runtime>(app: &AppHandle<R>) {
    end_launch_wait(app);
    go_on_without_sign_in(app);
}

/// As [`go_on`], once a sign-in has been forgotten: that starts nothing, so the
/// launch is still waited out.
pub fn go_on_without_sign_in<R: Runtime>(app: &AppHandle<R>) {
    if let Some(service) = app
        .try_state::<MatchingHandle>()
        .and_then(|handle| handle.0.clone())
    {
        service.resume();
        run(service);
    }
}

/// The user started something that leads to matching, signed in or ended a
/// pause: the queue no longer waits out the launch. Does nothing before [`start`].
pub fn end_launch_wait<R: Runtime>(app: &AppHandle<R>) {
    if let Some(handle) = app.try_state::<MatchingHandle>()
        && let Some(service) = &handle.0
    {
        service.end_launch_wait();
    }
}

/// Says that the user has settled a match, so the counts are read again.
pub fn corrected<R: Runtime>(app: &AppHandle<R>) {
    if let Some(service) = app
        .try_state::<MatchingHandle>()
        .and_then(|handle| handle.0.clone())
    {
        service.corrected();
    }
}

/// The songs about to play: matching takes those that wait for it before all
/// others. Sends nothing, and does nothing before [`start`].
pub fn match_first<R: Runtime>(app: &AppHandle<R>, tracks: &[Uuid]) {
    if let Some(handle) = app.try_state::<MatchingHandle>()
        && let Some(service) = &handle.0
    {
        service.match_first(tracks);
    }
}

/// Forgets that the search at a song's turn found nothing, as the user asks to
/// try it again. Does nothing before [`start`].
pub fn forget_miss<R: Runtime>(app: &AppHandle<R>, track: Uuid) {
    if let Some(handle) = app.try_state::<MatchingHandle>()
        && let Some(service) = &handle.0
    {
        service.forget_miss(track);
    }
}

/// The one search a song gets at its turn to play. Sends nothing before
/// [`start`], or without a library.
pub async fn match_now<R: Runtime>(app: &AppHandle<R>, track: Uuid, wanted: impl Fn() -> bool) {
    let service = app
        .try_state::<MatchingHandle>()
        .and_then(|handle| handle.0.clone());
    if let Some(service) = service {
        service.match_now(track, wanted).await;
    }
}

#[tauri::command]
pub async fn get_matching(handle: State<'_, MatchingHandle>) -> Result<MatchStatus, IpcError> {
    Ok(handle.service()?.status())
}

/// The user asks matching to go on. This also ends a pause of the Spotify gate;
/// YouTube Music's has a button of its own.
#[tauri::command]
pub async fn resume_matching(handle: State<'_, MatchingHandle>) -> Result<(), IpcError> {
    let service = handle.service()?;
    service.user_resumes();
    run(Arc::clone(service));
    Ok(())
}
