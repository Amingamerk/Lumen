//! Refills: when the player says the Queue is about to run out, the next picks
//! are built as a radio's are, from kept answers first. New requests are paced,
//! and nothing is told of a refill that gets nothing: autoplay goes on from the
//! library meanwhile.

use std::sync::Arc;

use tokio::sync::Notify;

use super::*;
use crate::audio::Refill;

/// A refill that sends requests does so at most this often.
const PACE_MS: u64 = 10 * 60 * 1_000;
/// The setting that holds when the last such refill was, so the pace also holds
/// across launches.
const PACE_SETTING: &str = "radio_refill_at";
/// How often songs are picked again for a Queue that moves meanwhile.
const PICKS: usize = 3;

/// Looks at the Queue after each change and refills it when it asks. One refill
/// runs at a time: the changes made meanwhile are looked at after it.
pub(super) async fn watch<Y: Source + 'static, S: Source + 'static>(
    services: Services<Y, S>,
    player: PlayerHandle,
    library: Arc<Library>,
    wake: Arc<Notify>,
    sink: impl EventSink,
) {
    loop {
        wake.notified().await;
        let Some(due) = player.due_refill() else {
            continue;
        };
        if let Err(error) = fill(&services, &player, &library, due, &sink).await {
            eprintln!("lumen: could not refill the queue: {error}");
        }
    }
}

/// One refill: the songs like its seed, appended to the Queue if it still wants
/// them.
async fn fill<Y: Source + 'static, S: Source + 'static>(
    services: &Services<Y, S>,
    player: &PlayerHandle,
    library: &Arc<Library>,
    due: Refill,
    sink: &impl EventSink,
) -> Result<(), IpcError> {
    let shared = Arc::clone(library);
    let Some(seed) = blocking(move || Ok(shared.track(due.seed)?)).await? else {
        return Ok(());
    };
    let offered = offered(services, player, library, &seed, due).await?;
    for _ in 0..PICKS {
        let Some(context) = player.refill_context(due.ticket) else {
            break;
        };
        let (shared, offered) = (Arc::clone(library), offered.clone());
        let after = context.clone();
        let songs = blocking(move || {
            let (history, upcoming) = (&after.history, &after.upcoming);
            Ok(recs::refill_with_tail(
                &shared,
                &after.recently_played,
                history,
                after.current,
                upcoming,
                &offered,
            )?)
        })
        .await?;
        if songs.is_empty() || player.finish_refill(sink, due.ticket, &context, songs)? {
            break;
        }
    }
    Ok(())
}

/// What the services have for `seed`: the answers they kept and, for those with
/// none, what they are asked, if the pace allows a request now.
async fn offered<Y: Source + 'static, S: Source + 'static>(
    services: &Services<Y, S>,
    player: &PlayerHandle,
    library: &Arc<Library>,
    seed: &Track,
    due: Refill,
) -> Result<recs::Offered, IpcError> {
    let mut youtube = reference(seed, SourceKind::YouTube);
    let mut soundcloud = reference(seed, SourceKind::SoundCloud);
    let (youtube_kept, soundcloud_kept) = {
        let youtube_service = Arc::clone(&services.youtube);
        let soundcloud_service = Arc::clone(&services.soundcloud);
        let youtube_reference = youtube.clone();
        let soundcloud_reference = soundcloud.clone();
        blocking(move || {
            Ok((
                youtube_reference
                    .as_ref()
                    .and_then(|r| youtube_service.kept_related(r)),
                soundcloud_reference
                    .as_ref()
                    .and_then(|r| soundcloud_service.kept_related(r)),
            ))
        })
        .await?
    };
    let mut offered = recs::Offered::default();
    if let Some(songs) = youtube_kept {
        offered.youtube = songs;
        youtube = None;
    }
    if let Some(songs) = soundcloud_kept {
        offered.soundcloud = songs;
        soundcloud = None;
    }
    let asks = youtube.is_some() || soundcloud.is_some();
    if !asks || !player.wants_refill(due.ticket) {
        return Ok(offered);
    }
    let library = Arc::clone(library);
    if !blocking(move || Ok(claim(&library))).await? {
        return Ok(offered);
    }
    let wanted = || {
        let player = player.clone();
        move || player.wants_refill(due.ticket)
    };
    let youtube = ask(Arc::clone(&services.youtube), youtube, wanted());
    let soundcloud = ask(Arc::clone(&services.soundcloud), soundcloud, wanted());
    // A failure is not told and not tried again: the gates keep their own
    // cool-downs and pauses.
    let already_offered = !offered.youtube.is_empty() || !offered.soundcloud.is_empty();
    let (youtube, soundcloud) =
        hear_after(youtube, soundcloud, services.grace, already_offered).await;
    if let Heard::Songs(songs) = youtube {
        offered.youtube = songs;
    }
    if let Heard::Songs(songs) = soundcloud {
        offered.soundcloud = songs;
    }
    Ok(offered)
}

/// Takes the turn to send requests, if the last one was long enough ago. It is
/// claimed before the services' gates are checked, so a signed-out, cooling-down
/// or paused service can conservatively consume this refill's ten-minute slot.
/// A library that cannot keep the time lets nothing be sent.
fn claim(library: &Library) -> bool {
    let now = library.now_ms();
    let Ok(last) = library.setting(PACE_SETTING) else {
        return false;
    };
    let last = last.and_then(|at| at.parse::<u64>().ok());
    // Either way from now, so a clock that was set back does not stop refills.
    if last.is_some_and(|at| now.abs_diff(at) < PACE_MS) {
        return false;
    }
    library.set_setting(PACE_SETTING, &now.to_string()).is_ok()
}

#[cfg(test)]
mod tests;
