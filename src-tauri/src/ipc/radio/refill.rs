//! Refills: when the player says the Queue is about to run out, or plays a song
//! of the user's with nothing of theirs behind it, the next picks are built as a
//! radio's are, from kept answers first. New requests are paced, and nothing is
//! told of a refill that gets nothing: autoplay goes on from the library
//! meanwhile.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Notify;
use tokio::time::Instant;

use super::*;
use crate::audio::{Refill, RefillTicket};
use crate::guard;

/// A refill that keeps a Queue going sends requests at most this often.
const PACE_MS: u64 = 10 * 60 * 1_000;
/// The setting that holds when the last such refill was, so the pace also holds
/// across launches.
const PACE_SETTING: &str = "radio_refill_at";
/// A song the user chose, or a running radio's new seed, asks each service at
/// most this often, so that going through songs quickly cannot send a burst of
/// requests.
const CHOSEN_PACE_MS: u64 = 60 * 1_000;
/// How often songs are picked again for a Queue that moves meanwhile.
const PICKS: usize = 3;

/// Looks at the Queue after each change and refills it when it asks. One refill
/// runs at a time: the changes made meanwhile are looked at after it. A song the
/// user chose too soon after another asks again once it may.
pub(super) async fn watch<Y: Source + 'static, S: Source + 'static>(
    services: Services<Y, S>,
    player: PlayerHandle,
    library: Arc<Library>,
    wake: Arc<Notify>,
    sink: impl EventSink,
) {
    // A refill that panics ends only itself: the next change is looked at.
    guard::supervised("the autoplay refill", || {
        look_after(&services, &player, &library, &wake, &sink)
    })
    .await;
}

async fn look_after<Y: Source + 'static, S: Source + 'static>(
    services: &Services<Y, S>,
    player: &PlayerHandle,
    library: &Arc<Library>,
    wake: &Notify,
    sink: &impl EventSink,
) {
    // When a refill that could not send yet is to be asked again.
    let mut again: Option<(Instant, RefillTicket)> = None;
    loop {
        tokio::select! {
            () = wake.notified() => {}
            ticket = at(again) => {
                again = None;
                player.with(|p| p.reopen_refill(ticket));
            }
        }
        let Some(due) = player.with(|p| p.due_refill()) else {
            continue;
        };
        match fill(services, player, library, due, sink).await {
            Ok(wait) => again = wait.map(|wait| (Instant::now() + wait, due.ticket)),
            Err(error) => tracing::warn!("could not refill the queue: {error}"),
        }
    }
}

/// Waits until the time of `again` and gives its ticket, or for good without
/// one.
async fn at(again: Option<(Instant, RefillTicket)>) -> RefillTicket {
    match again {
        Some((time, ticket)) => {
            tokio::time::sleep_until(time).await;
            ticket
        }
        None => std::future::pending().await,
    }
}

/// One refill: the songs like its seed, appended to the Queue if it still wants
/// them. Gives how long until the song may ask what it could not yet.
async fn fill<Y: Source + 'static, S: Source + 'static>(
    services: &Services<Y, S>,
    player: &PlayerHandle,
    library: &Arc<Library>,
    due: Refill,
    sink: &impl EventSink,
) -> Result<Option<Duration>, IpcError> {
    let shared = Arc::clone(library);
    let Some(seed) = blocking(move || Ok(shared.track(due.seed)?)).await? else {
        return Ok(None);
    };
    let (offered, turn) = offered(services, player, library, &seed, due).await?;
    let about = recs::Seed {
        track: seed.id,
        earlier: earlier(services, player, library, seed.id).await?,
    };
    for _ in 0..PICKS {
        let Some(context) = player.with(|p| p.refill_context(due.ticket)) else {
            break;
        };
        let (shared, offered, about) = (Arc::clone(library), offered.clone(), about.clone());
        let after = context.clone();
        let radio = blocking(move || {
            let (history, upcoming) = (&after.history, &after.upcoming);
            Ok(recs::refill_with_tail(
                &shared,
                &after.recently_played,
                history,
                after.current,
                upcoming,
                &about,
                &offered,
            )?)
        })
        .await?;
        player.with(|p| p.note_offered(&radio.related));
        let songs = radio.songs;
        if songs.is_empty() || player.finish_refill(sink, due.ticket, &context, songs)? {
            break;
        }
    }
    Ok(match turn {
        Turn::Taken => {
            player.with(|p| p.serve_refill(due.ticket));
            None
        }
        Turn::Later(wait) => Some(wait),
        Turn::Held => None,
    })
}

/// The kept answers for the seeds a running radio had before `seed`. Sends
/// nothing.
async fn earlier<Y: Source + 'static, S: Source + 'static>(
    services: &Services<Y, S>,
    player: &PlayerHandle,
    library: &Arc<Library>,
    seed: Uuid,
) -> Result<recs::Offered, IpcError> {
    let seeds = player.with(|p| p.radio_seeds());
    if seeds.iter().all(|&earlier| earlier == seed) {
        return Ok(recs::Offered::default());
    }
    let youtube = Arc::clone(&services.youtube);
    let soundcloud = Arc::clone(&services.soundcloud);
    let library = Arc::clone(library);
    blocking(move || {
        let mut offered = recs::Offered::default();
        for id in seeds.into_iter().filter(|&earlier| earlier != seed) {
            let Some(track) = library.track(id)? else {
                continue;
            };
            if let Some(songs) =
                reference(&track, SourceKind::YouTube).and_then(|r| youtube.kept_related(&r))
            {
                offered.youtube.extend(songs);
            }
            if let Some(songs) =
                reference(&track, SourceKind::SoundCloud).and_then(|r| soundcloud.kept_related(&r))
            {
                offered.soundcloud.extend(songs);
            }
        }
        Ok(offered)
    })
    .await
}

/// What the services have for `seed`: the answers they kept and, for those with
/// none, what they are asked, if the pace allows a request now. Also says
/// whether that is all the seed is to be asked about.
async fn offered<Y: Source + 'static, S: Source + 'static>(
    services: &Services<Y, S>,
    player: &PlayerHandle,
    library: &Arc<Library>,
    seed: &Track,
    due: Refill,
) -> Result<(recs::Offered, Turn), IpcError> {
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
    let asked: Vec<SourceKind> = [&youtube, &soundcloud]
        .into_iter()
        .flatten()
        .map(|reference| reference.kind)
        .collect();
    if asked.is_empty() {
        return Ok((offered, Turn::Taken));
    }
    if !player.with(|p| p.wants_refill(due.ticket)) {
        return Ok((offered, Turn::Held));
    }
    let library = Arc::clone(library);
    let turn = blocking(move || Ok(claim(&library, &asked, due.chosen))).await?;
    if turn != Turn::Taken {
        return Ok((offered, turn));
    }
    let wanted = || {
        let player = player.clone();
        move || player.with(|p| p.wants_refill(due.ticket))
    };
    let youtube = ask(Arc::clone(&services.youtube), youtube, wanted());
    let soundcloud = ask(Arc::clone(&services.soundcloud), soundcloud, wanted());
    // A failure is not told and not tried again: the gates keep their own
    // cool-downs and pauses.
    let already_offered = !offered.youtube.is_empty() || !offered.soundcloud.is_empty();
    let (youtube, soundcloud) = hear_after(
        youtube,
        soundcloud,
        services.grace,
        already_offered,
        std::future::ready(()),
    )
    .await;
    if let Heard::Songs(songs) = youtube {
        offered.youtube = songs;
    }
    if let Heard::Songs(songs) = soundcloud {
        offered.soundcloud = songs;
    }
    Ok((offered, Turn::Taken))
}

/// Whether a refill may send its requests.
#[derive(Debug, PartialEq, Eq)]
enum Turn {
    Taken,
    /// A new seed may ask once this long has passed.
    Later(Duration),
    /// A refill that keeps a Queue going was one too soon.
    Held,
}

/// Takes the turn to send requests to `services`, if the last one was long
/// enough ago. A `chosen` seed, the user's song or a running radio's new one,
/// waits only for the minute since a refill last asked any of them; every other
/// refill waits the ten since the last one. The turn is claimed before the services' gates are
/// checked, so a signed-out, cooling-down or paused service can conservatively
/// consume it. A library that cannot keep the time lets nothing be sent.
fn claim(library: &Library, services: &[SourceKind], chosen: bool) -> Turn {
    let now = library.now_ms();
    // Either way from now, so a clock that was set back does not stop refills.
    let left = |setting: &str, pace: u64| {
        let last = library.setting(setting).ok()?;
        let last = last.and_then(|at| at.parse::<u64>().ok());
        Some(last.map_or(0, |at| pace.saturating_sub(now.abs_diff(at))))
    };
    let stamp = |setting: &str| library.set_setting(setting, &now.to_string()).is_ok();
    let settings: Vec<String> = services
        .iter()
        .map(|kind| format!("{PACE_SETTING}_chosen_{}", kind.badge()))
        .collect();
    if chosen {
        let mut wait = 0;
        for setting in &settings {
            let Some(left) = left(setting, CHOSEN_PACE_MS) else {
                return Turn::Held;
            };
            wait = wait.max(left);
        }
        if wait > 0 {
            return Turn::Later(Duration::from_millis(wait));
        }
    } else if left(PACE_SETTING, PACE_MS) != Some(0) {
        return Turn::Held;
    }
    // Each request counts for both paces, whichever it was sent at.
    if settings.iter().all(|setting| stamp(setting)) && stamp(PACE_SETTING) {
        Turn::Taken
    } else {
        Turn::Held
    }
}

#[cfg(test)]
mod tests;
