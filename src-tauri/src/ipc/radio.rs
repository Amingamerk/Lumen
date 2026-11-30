//! Start radio: a press goes in, the seed plays, and the songs follow. The
//! rules live in `recs`, the player and the source.

use std::sync::Arc;

use tauri::{AppHandle, Manager, Runtime, State};
use uuid::Uuid;

use super::account::AccountHandle;
use super::library::{LibraryHandle, blocking, find_track};
use super::player::PlayerHandle;
use super::{EventSink, IpcError, SharedState, lock};
use crate::audio::RadioTicket;
use crate::catalog::{SourceKind, Track};
use crate::library::Library;
use crate::recs;
use crate::sources::Source;

/// Lets YouTube Music keep its radios in the library. Without one, none is kept.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    if let Some(library) = super::library::open_shared(app) {
        app.state::<AccountHandle>()
            .youtube()
            .keep_radios_in(library);
    }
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
    track_id: Uuid,
) -> Result<Option<String>, IpcError> {
    // Claimed before anything is awaited, so presses keep their order.
    let ticket = player.claim_radio();
    // The app's lock is released before the player's is taken.
    let (found, sample) = {
        let state = lock(&state);
        let sample = state.catalog().track(track_id).cloned();
        (state.known_track(track_id), sample)
    };
    let known = found.or_else(|| player.current_track().filter(|track| track.id == track_id));
    let handle = library.inner().clone();
    let shared = Arc::clone(handle.library()?);
    // A sample of a `--list` run is the catalog's.
    let seed = match sample {
        Some(sample) => sample,
        None => blocking(move || seed_of(&handle, known, track_id)).await?,
    };
    if !player.start_radio(&app, ticket, seed.id, track_id)? {
        return Ok(None);
    }
    let youtube = Arc::clone(account.youtube());
    tune(youtube.as_ref(), &player, shared, ticket, &seed, &app).await
}

/// The song a radio starts from, as the library keeps it, with the refs its
/// matches give it.
fn seed_of(handle: &LibraryHandle, known: Option<Track>, id: Uuid) -> Result<Track, IpcError> {
    let track = find_track(handle, known, id)?;
    let library = handle.library()?;
    let id = library.keep(&track)?;
    Ok(library.track(id)?.unwrap_or(track))
}

/// Fills the Queue behind `seed` for the radio of `ticket`: with the songs of
/// its video's radio, or, when there are none to be had, with picks from the
/// library. Gives what to tell the user. A radio that has been replaced sends
/// and changes nothing.
async fn tune(
    source: &impl Source,
    player: &PlayerHandle,
    library: Arc<Library>,
    ticket: RadioTicket,
    seed: &Track,
    sink: &impl EventSink,
) -> Result<Option<String>, IpcError> {
    // A `--list` run's made-up samples are asked about nowhere.
    let video = seed
        .sources
        .iter()
        .find(|source| source.kind == SourceKind::YouTube && !source.is_sample());
    let (offered, failure) = match video {
        Some(video) => {
            let wanted = || player.awaits_radio(ticket);
            match source.related(video, wanted).await {
                Ok(songs) => (songs, None),
                Err(error) => (Vec::new(), Some(error)),
            }
        }
        None => (Vec::new(), None),
    };
    let Some(context) = player.radio_context(ticket) else {
        return Ok(None);
    };
    let radio = blocking(move || {
        let (history, upcoming) = (&context.history, &context.upcoming);
        Ok(recs::radio(
            &library,
            history,
            context.current,
            upcoming,
            &offered,
        )?)
    })
    .await?;
    if radio.songs.is_empty() {
        let why = failure.map_or_else(
            || "there is no other song to play".to_owned(),
            |error| format!("{error}, and your history has no other song"),
        );
        let notice = format!("No radio from “{}”: {why}.", seed.title);
        return Ok(player.awaits_radio(ticket).then_some(notice));
    }
    if !player.finish_radio(sink, ticket, radio.songs)? {
        return Ok(None);
    }
    Ok(failure.map(|error| {
        format!("No YouTube Music radio: {error}. These songs come from your own history.")
    }))
}

#[cfg(test)]
mod tests;
