//! Start radio: a press goes in, the seed plays, and the songs follow. The
//! [`refill`]s that keep a Queue going are built the same way. The rules live in
//! `recs`, the player and the source.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use tauri::{AppHandle, Manager, Runtime, State};
use tokio::sync::{Notify, oneshot};
use tokio::task::{JoinError, JoinHandle};
use uuid::Uuid;

use super::account::AccountHandle;
use super::blocking;
use super::library::{LibraryHandle, find_track};
use super::player::PlayerHandle;
use super::soundcloud::SoundCloudHandle;
use super::{EventSink, IpcError, SharedState, lock};
use crate::audio::RadioTicket;
use crate::catalog::{SourceKind, SourceRef, Track, TrackRow};
use crate::library::Library;
use crate::recs;
use crate::sources::youtube::{GateError, ServiceError, in_background, inherit};
use crate::sources::{Source, SourceError};

mod refill;

/// How long a radio that has songs waits for the other service.
const GRACE: Duration = Duration::from_secs(5);

/// Lets the services keep their radios in the library. Without one, none is
/// kept.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    if let Some(library) = super::library::open_shared(app) {
        app.state::<AccountHandle>()
            .youtube()
            .keep_radios_in(Arc::clone(&library));
        app.state::<SoundCloudHandle>()
            .service()
            .keep_radios_in(library);
    }
}

/// Refills the Queue of `player` from now on, looking at it each time `wake` is
/// notified.
pub fn refill_after<R: Runtime>(
    app: &AppHandle<R>,
    player: PlayerHandle,
    library: Arc<Library>,
    wake: Arc<Notify>,
) {
    let services = Services {
        youtube: Arc::clone(app.state::<AccountHandle>().youtube()),
        soundcloud: Arc::clone(app.state::<SoundCloudHandle>().service()),
        grace: GRACE,
    };
    let sink = app.clone();
    let refills = refill::watch(services, player, library, wake, sink);
    tauri::async_runtime::spawn(in_background(refills));
}

/// Start radio on the song `track_id`, from the results on show, what plays now
/// or the library. The seed plays at once; the answer comes when its songs are
/// queued, with what to tell the user, if anything.
#[tauri::command]
pub async fn start_radio<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, SharedState>,
    player: State<'_, PlayerHandle>,
    library: State<'_, LibraryHandle>,
    account: State<'_, AccountHandle>,
    soundcloud: State<'_, SoundCloudHandle>,
    track_id: Uuid,
) -> Result<Option<String>, IpcError> {
    // Claimed before anything is awaited, so presses keep their order.
    let ticket = player.with(|p| p.claim_radio());
    // Whatever comes of it, refills go on after it.
    let outcome = async {
        // The app's lock is released before the player's is taken.
        let found = lock(&state).acted_on(track_id);
        let known = found.or_else(|| player.current_track().filter(|track| track.id == track_id));
        let handle = library.inner().clone();
        let shared = Arc::clone(handle.library()?);
        let seed = blocking(move || seed_of(&handle, known, track_id)).await?;
        if !player.start_radio(&app, ticket, seed.id, track_id)? {
            return Ok(None);
        }
        let services = Services {
            youtube: Arc::clone(account.youtube()),
            soundcloud: Arc::clone(soundcloud.service()),
            grace: GRACE,
        };
        tune(services, &player, shared, ticket, &seed, &app).await
    }
    .await;
    player.with(|p| p.end_radio(ticket));
    outcome
}

/// The songs like the one `track_id`, for the Related tab. The Queue and the
/// player are left alone, and no radio starts: the songs are only listed, and
/// kept in the library so that they can be played, queued and liked.
#[tauri::command]
pub async fn get_related_tracks(
    state: State<'_, SharedState>,
    player: State<'_, PlayerHandle>,
    library: State<'_, LibraryHandle>,
    account: State<'_, AccountHandle>,
    soundcloud: State<'_, SoundCloudHandle>,
    track_id: Uuid,
) -> Result<Vec<TrackRow>, IpcError> {
    let found = lock(&state).acted_on(track_id);
    let known = found.or_else(|| player.current_track().filter(|track| track.id == track_id));
    let handle = library.inner().clone();
    let shared = Arc::clone(handle.library()?);
    let seed = blocking(move || seed_of(&handle, known, track_id)).await?;
    let services = Services {
        youtube: Arc::clone(account.youtube()),
        soundcloud: Arc::clone(soundcloud.service()),
        grace: GRACE,
    };
    // The tab asks for one seed at a time: a newer ask makes this one stale.
    let turn = RELATED_TURN.fetch_add(1, Ordering::SeqCst) + 1;
    related_of(services, shared, seed, move || {
        RELATED_TURN.load(Ordering::SeqCst) == turn
    })
    .await
}

/// The latest request of the Related tab.
static RELATED_TURN: AtomicU64 = AtomicU64::new(0);

/// How many related songs the tab lists at most.
const RELATED_ROWS: usize = 50;

/// The songs like `seed`, ranked as a radio's are, without `seed`. The answers
/// the services kept come first and, if there is one, nothing is sent. Without
/// any, each service that knows the seed is asked, through its own pacing,
/// unless `wanted` says the tab has moved on.
/// Whatever fails or is not signed in leaves the library's own picks.
async fn related_of<Y: Source + 'static, S: Source + 'static>(
    services: Services<Y, S>,
    library: Arc<Library>,
    seed: Track,
    wanted: impl Fn() -> bool + Clone + Send + Sync + 'static,
) -> Result<Vec<TrackRow>, IpcError> {
    let youtube = reference(&seed, SourceKind::YouTube);
    let soundcloud = reference(&seed, SourceKind::SoundCloud);
    let kept = {
        let (youtube_service, soundcloud_service) = (
            Arc::clone(&services.youtube),
            Arc::clone(&services.soundcloud),
        );
        let (youtube, soundcloud) = (youtube.clone(), soundcloud.clone());
        blocking(move || {
            let youtube = youtube.and_then(|r| youtube_service.kept_related(&r));
            let soundcloud = soundcloud.and_then(|r| soundcloud_service.kept_related(&r));
            Ok((youtube, soundcloud))
        })
        .await?
    };
    let offered = match kept {
        (None, None) => {
            let youtube = ask(services.youtube, youtube, wanted.clone());
            let soundcloud = ask(services.soundcloud, soundcloud, wanted);
            let (youtube, soundcloud) = hear(youtube, soundcloud, services.grace).await;
            let songs = |heard| match heard {
                Heard::Songs(songs) => songs,
                // The tab shows what there is: a failure is the radio's to tell.
                Heard::NotAsked | Heard::Failed(_) | Heard::Late => Vec::new(),
            };
            recs::Offered {
                youtube: songs(youtube),
                soundcloud: songs(soundcloud),
            }
        }
        (youtube, soundcloud) => recs::Offered {
            youtube: youtube.unwrap_or_default(),
            soundcloud: soundcloud.unwrap_or_default(),
        },
    };
    blocking(move || {
        let about = recs::Seed {
            track: seed.id,
            ..recs::Seed::default()
        };
        let radio = recs::radio_with_tail(&library, &[], &[], seed.id, &[], &about, &offered)?;
        let ids: Vec<Uuid> = radio
            .songs
            .into_iter()
            .filter(|&id| id != seed.id)
            .take(RELATED_ROWS)
            .collect();
        Ok(library.track_rows(&ids)?)
    })
    .await
}

/// The song a radio starts from, as the library keeps it, with the refs its
/// matches give it.
fn seed_of(handle: &LibraryHandle, known: Option<Track>, id: Uuid) -> Result<Track, IpcError> {
    let track = find_track(handle, known, id)?;
    let library = handle.library()?;
    let id = library.keep(&track)?;
    Ok(library.track(id)?.unwrap_or(track))
}

/// The services a radio asks.
struct Services<Y, S> {
    youtube: Arc<Y>,
    soundcloud: Arc<S>,
    /// How long the one is waited for once the other has given songs.
    grace: Duration,
}

/// What one service said to a radio.
enum Heard {
    /// It does not know the seed.
    NotAsked,
    Songs(Vec<Track>),
    Failed(SourceError),
    Late,
}

impl Heard {
    fn has_songs(&self) -> bool {
        matches!(self, Self::Songs(songs) if !songs.is_empty())
    }
}

/// The ref `seed` has of `kind`. A `--list` run's made-up samples are asked
/// about nowhere. Nor is a service searched for a seed it has no ref of.
fn reference(seed: &Track, kind: SourceKind) -> Option<SourceRef> {
    let mut sources = seed.sources.iter();
    sources
        .find(|source| source.kind == kind && !source.is_sample())
        .cloned()
}

/// Asks `source` for the songs related to `reference`, apart from everything
/// else: a request that is out is let finish, so its answer is kept. Nothing is
/// sent if `wanted` says no once it is the request's turn.
fn ask<S: Source + 'static>(
    source: Arc<S>,
    reference: Option<SourceRef>,
    wanted: impl Fn() -> bool + Send + Sync + 'static,
) -> JoinHandle<Heard> {
    ask_after(source, reference, wanted, None)
}

/// As [`ask`], but with `after` the request is not sent before that is told. A
/// kept answer sends none, so it does not wait.
fn ask_after<S: Source + 'static>(
    source: Arc<S>,
    reference: Option<SourceRef>,
    wanted: impl Fn() -> bool + Send + Sync + 'static,
    after: Option<oneshot::Receiver<()>>,
) -> JoinHandle<Heard> {
    // A refill's requests stay behind what the user waits for.
    tokio::spawn(inherit(async move {
        let Some(reference) = reference else {
            return Heard::NotAsked;
        };
        if let Some(after) = after {
            let (service, seed) = (Arc::clone(&source), reference.clone());
            // Read off the async workers: the answers are in the library.
            let kept = tokio::task::spawn_blocking(move || service.kept_related(&seed).is_some());
            if !matches!(kept.await, Ok(true)) {
                // A player that is gone holds nothing back.
                let _ = after.await;
            }
        }
        match source.related(&reference, wanted).await {
            Ok(songs) => Heard::Songs(songs),
            Err(error) => Heard::Failed(error),
        }
    }))
}

/// Both answers. Once one has brought songs, the other has `grace` left.
async fn hear(
    youtube: JoinHandle<Heard>,
    soundcloud: JoinHandle<Heard>,
    grace: Duration,
) -> (Heard, Heard) {
    hear_after(youtube, soundcloud, grace, false, std::future::ready(())).await
}

/// Both answers, with a grace period already running if a kept answer exists.
/// YouTube Music's does not run while its request is still held back, until
/// `youtube_free`.
async fn hear_after(
    mut youtube: JoinHandle<Heard>,
    mut soundcloud: JoinHandle<Heard>,
    grace: Duration,
    already_offered: bool,
    youtube_free: impl Future<Output = ()>,
) -> (Heard, Heard) {
    /// A task that ended without an answer says nothing.
    fn said(joined: Result<Heard, JoinError>) -> Heard {
        joined.unwrap_or(Heard::Failed(ServiceError::Unexpected.into()))
    }
    async fn rest(
        mut other: JoinHandle<Heard>,
        hurried: bool,
        grace: Duration,
        free: impl Future<Output = ()>,
    ) -> Heard {
        if !hurried {
            return said(other.await);
        }
        let grace_over = async {
            free.await;
            tokio::time::sleep(grace).await;
        };
        tokio::select! {
            biased;
            joined = &mut other => said(joined),
            () = grace_over => Heard::Late,
        }
    }
    tokio::select! {
        first = &mut youtube => {
            let first = said(first);
            let hurried = already_offered || first.has_songs();
            let second = rest(soundcloud, hurried, grace, std::future::ready(())).await;
            (first, second)
        }
        second = &mut soundcloud => {
            let second = said(second);
            let hurried = already_offered || second.has_songs();
            let first = rest(youtube, hurried, grace, youtube_free).await;
            (first, second)
        }
    }
}

/// Why SoundCloud gave nothing. The errors it shares with YouTube Music name
/// that service.
fn soundcloud_why(error: SourceError) -> &'static str {
    let SourceError::Service(error) = error else {
        return "SoundCloud cannot do that";
    };
    match error {
        ServiceError::Disconnected => "not signed in to SoundCloud",
        ServiceError::Expired => "the SoundCloud sign-in has expired",
        ServiceError::Gate(GateError::CoolingDown) | ServiceError::RateLimited => {
            "SoundCloud asked Lumen to slow down"
        }
        ServiceError::Gate(GateError::Paused) => "requests to SoundCloud are paused",
        ServiceError::Gate(GateError::Superseded) => "the request is no longer wanted",
        ServiceError::Offline => "could not reach SoundCloud",
        ServiceError::Rejected => "SoundCloud refused the sign-in",
        ServiceError::Blocked => "SoundCloud answered with a bot check",
        ServiceError::Unexpected => "SoundCloud gave an unexpected answer",
        ServiceError::NoClientId => "Lumen could not read SoundCloud's web player",
        ServiceError::Unsaved => "Lumen could not save the SoundCloud sign-in",
        ServiceError::Unreadable => "Lumen could not read the SoundCloud sign-in",
        // Spotify's alone.
        ServiceError::SearchPaused | ServiceError::Changed => "SoundCloud cannot do that",
    }
}

/// Fills the Queue behind `seed` for the radio of `ticket`: with the songs each
/// service that knows the seed offers, mixed with the user's own, or, when
/// there are none to be had, with picks from the library. Gives what to tell
/// the user. A radio that has been replaced sends and changes nothing.
async fn tune<Y: Source + 'static, S: Source + 'static>(
    services: Services<Y, S>,
    player: &PlayerHandle,
    library: Arc<Library>,
    ticket: RadioTicket,
    seed: &Track,
    sink: &impl EventSink,
) -> Result<Option<String>, IpcError> {
    let wanted = || {
        let player = player.clone();
        move || player.with(|p| p.awaits_radio(ticket))
    };
    // The song's own yt-dlp run takes the YouTube gate first: the request, and
    // its grace, wait until the song needs that run no more.
    let served = || player.with(|p| p.song_served(ticket));
    let youtube = ask_after(
        services.youtube,
        reference(seed, SourceKind::YouTube),
        wanted(),
        Some(served()),
    );
    let soundcloud = ask(
        services.soundcloud,
        reference(seed, SourceKind::SoundCloud),
        wanted(),
    );
    let free = served();
    let free = async {
        let _ = free.await;
    };
    let (youtube, soundcloud) = hear_after(youtube, soundcloud, services.grace, false, free).await;

    let mut offered = recs::Offered::default();
    // What failed, as a sentence's start and its reason.
    let mut failures: Vec<(&str, String)> = Vec::new();
    match youtube {
        Heard::NotAsked => {}
        Heard::Songs(songs) => offered.youtube = songs,
        Heard::Failed(error) => failures.push(("No YouTube Music radio", error.to_string())),
        Heard::Late => {
            let why = "YouTube Music took too long".to_owned();
            failures.push(("No YouTube Music radio", why));
        }
    }
    match soundcloud {
        Heard::NotAsked => {}
        Heard::Songs(songs) => offered.soundcloud = songs,
        Heard::Failed(error) => {
            let why = soundcloud_why(error).to_owned();
            failures.push(("No SoundCloud related songs", why));
        }
        Heard::Late => {
            let why = "SoundCloud took too long".to_owned();
            failures.push(("No SoundCloud related songs", why));
        }
    }

    let Some(context) = player.with(|p| p.radio_context(ticket)) else {
        return Ok(None);
    };
    let about = recs::Seed {
        track: seed.id,
        ..recs::Seed::default()
    };
    let radio = blocking(move || {
        let (history, upcoming) = (&context.history, &context.upcoming);
        Ok(recs::radio_with_tail(
            &library,
            &context.recently_played,
            history,
            context.current,
            upcoming,
            &about,
            &offered,
        )?)
    })
    .await?;
    player.with(|p| p.note_offered(&radio.related));
    if radio.songs.is_empty() {
        let why = if failures.is_empty() {
            "there is no other song to play".to_owned()
        } else {
            let whys: Vec<&str> = failures.iter().map(|(_, why)| why.as_str()).collect();
            format!("{}, and your library has no other song", whys.join(", "))
        };
        let notice = format!("No radio from “{}”: {why}.", seed.title);
        return Ok(player.with(|p| p.awaits_radio(ticket)).then_some(notice));
    }
    if !player.finish_radio(sink, ticket, radio.songs)? {
        return Ok(None);
    }
    if failures.is_empty() {
        return Ok(None);
    }
    let mut notice: Vec<String> = failures
        .iter()
        .map(|(what, why)| format!("{what}: {why}."))
        .collect();
    notice.push(if radio.own {
        "These songs come from your library.".to_owned()
    } else {
        "The radio goes on without it.".to_owned()
    });
    Ok(Some(notice.join(" ")))
}

#[cfg(test)]
mod tests;
