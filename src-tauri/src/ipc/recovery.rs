//! Carries out what the player's stream recovery asks for: one watcher wakes
//! when something changes or a deadline passes, resolves through the gate and
//! hands the player what came of it. The same watcher runs the resolves ahead
//! of the Queue, one at a time, and the library reads they need.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::{AppHandle, Runtime};
use tokio::sync::{Notify, oneshot};

use super::playback::AppResolver;
use super::player::{AppPlayer, report_playback_failure};
use super::soundcloud::Client;
use super::youtube::Service;
use super::{EventSink, lock, matching};
use crate::audio::{Fetch, Lookup, MatchRequest, NoStream, PlayerState};
use crate::catalog::SourceKind;
use crate::guard;
use crate::resolver::{ResolveError, Resolver};
use crate::secrets::SecretStore;
use crate::sources::soundcloud::SoundCloud;
use crate::sources::youtube::{GateClock, GateView, Lane, Transport, Verdict, YouTube};

/// What the watcher does next.
#[derive(Debug)]
enum Next {
    /// Resolve this for the current song, then look again.
    Fetch(Fetch),
    /// Resolve this before its turn, then look again.
    Ahead(Fetch),
    /// Get the next song's stream to the engine, then look again.
    HandOver(Fetch),
    /// Read the library for the entries to come, then look again.
    LookUp(Lookup),
    /// Search for the match the current song waits for, then look again.
    Match(MatchRequest),
    /// Nothing to do until then, or until something changes.
    Sleep(Option<Duration>),
}

/// Work the watcher's loop does itself, between its looks at the player.
type Work<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Looks after the player for as long as the app runs. `wake` is told of every
/// change to the player.
pub async fn watch<R: Runtime>(
    app: AppHandle<R>,
    player: Arc<Mutex<AppPlayer>>,
    youtube: Arc<Service>,
    soundcloud: Arc<Client>,
    resolver: Arc<AppResolver>,
    wake: Arc<Notify>,
) {
    let start = |request| {
        let (app, player) = (app.clone(), Arc::clone(&player));
        let resolver = Arc::clone(&resolver);
        // On its own, so it can be cancelled while it runs.
        tauri::async_runtime::spawn(async move {
            fetch_to_the_end(&player, resolver.as_ref(), &app, request).await;
        });
    };
    let search = |request: MatchRequest| {
        let (app, player) = (app.clone(), Arc::clone(&player));
        // On its own: it may wait its turn at the gate behind matching.
        tauri::async_runtime::spawn(async move {
            if request.again {
                matching::forget_miss(&app, request.track);
            }
            let wanted = || lock(&player).awaits_match(request.ticket);
            let searching = matching::match_now(&app, request.track, wanted);
            search_to_the_end(&player, &app, request.ticket, searching).await;
        });
    };
    let services = Services {
        youtube: youtube.as_ref(),
        soundcloud: soundcloud.as_ref(),
    };
    look_after(
        &player,
        services,
        resolver.as_ref(),
        &app,
        &wake,
        start,
        search,
    )
    .await;
}

/// The accounts the streams come from.
struct Services<'a, S, T, G, Ss, St, Sg> {
    youtube: &'a YouTube<S, T, G>,
    soundcloud: &'a SoundCloud<Ss, St, Sg>,
}

impl<S, T, G, Ss, St, Sg> Clone for Services<'_, S, T, G, Ss, St, Sg> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S, T, G, Ss, St, Sg> Copy for Services<'_, S, T, G, Ss, St, Sg> {}

/// The watcher's loop. `start` runs a fetch for the current song, `search` the
/// search for its match. A panic in a look ends only that look: the player is
/// shown as failed, once, and the loop goes on with the next change.
async fn look_after<S, T, G, Ss, St, Sg>(
    player: &Mutex<AppPlayer>,
    services: Services<'_, S, T, G, Ss, St, Sg>,
    resolver: &impl Resolver,
    sink: &impl EventSink,
    wake: &Notify,
    mut start: impl FnMut(Fetch),
    mut search: impl FnMut(MatchRequest),
) where
    S: SecretStore,
    T: Transport,
    G: GateClock,
    Ss: SecretStore,
    St: Transport,
    Sg: GateClock + Clone,
{
    let Services {
        youtube,
        soundcloud,
    } = services;
    // A cool-down or an expired session shows here.
    let mut statuses = youtube.watch();
    let mut changes = soundcloud.watch();
    // The resolve ahead runs in here, one at a time, so that it can be dropped,
    // which ends its run.
    let mut ahead: Option<(u32, Lane, Work<Option<PlayerState>>)> = None;
    let mut looking: Option<Work<()>> = None;
    let mut handing: Option<Work<()>> = None;
    let logins = || (youtube.account().generation(), soundcloud.generation());
    let mut account = logins();
    loop {
        // Each look is a step of its own: one that panics ends only itself.
        let turn = guard::caught(async {
            let generation = logins();
            if std::mem::replace(&mut account, generation) != generation {
                // What was found ahead belonged to the other session.
                lock(player).stop_ahead();
            }
            let next = step(player, services, resolver, sink);
            ahead = ahead
                .take()
                .filter(|(ticket, ..)| lock(player).awaits_ahead(*ticket));
            // The song may have moved on to what is being resolved ahead.
            if let Some((_, lane, _)) = &ahead
                && lock(player).awaited_ahead()
            {
                lane.promote();
            }
            match next {
                Next::Fetch(request) => start(request),
                Next::Ahead(request) => {
                    let ticket = request.ticket;
                    let lane = Lane::background();
                    let run = lane.clone().hold(resolve_ahead(player, resolver, request));
                    ahead = Some((ticket, lane, Box::pin(run)));
                }
                Next::HandOver(request) => {
                    handing = Some(Box::pin(hand_over(player, resolver, request)));
                }
                Next::LookUp(lookup) => looking = Some(Box::pin(look_up(player, lookup))),
                Next::Match(request) => search(request),
                Next::Sleep(wait) => tokio::select! {
                    () = wake.notified() => {}
                    changed = statuses.changed() => {
                        if changed.is_err() {
                            return Turn::Over;
                        }
                    }
                    changed = changes.changed() => {
                        if changed.is_err() {
                            return Turn::Over;
                        }
                    }
                    () = tokio::time::sleep(wait.unwrap_or_default()), if wait.is_some() => {}
                    state = finished(ahead.as_mut().map(|(.., run)| run)), if ahead.is_some() => {
                        ahead = None;
                        announce(state, sink);
                    }
                    () = finished(looking.as_mut()), if looking.is_some() => looking = None,
                    () = finished(handing.as_mut()), if handing.is_some() => handing = None,
                },
            }
            Turn::Again
        })
        .await;
        match turn {
            Ok(Turn::Again) => {}
            Ok(Turn::Over) => return,
            Err(_) => {
                // The hook has logged it. The work in progress may be what
                // panicked, and a future that has panicked is never polled
                // again, so all of it is let go of.
                (ahead, looking, handing) = (None, None, None);
                recover(player, sink);
                // The look that comes next waits for a change: a step that
                // panics every time must not spin.
                let over = tokio::select! {
                    () = wake.notified() => false,
                    changed = statuses.changed() => changed.is_err(),
                    changed = changes.changed() => changed.is_err(),
                };
                if over {
                    return;
                }
            }
        }
    }
}

/// How a look at the player ended.
enum Turn {
    /// Look again.
    Again,
    /// What the watcher watches is gone: the app is closing.
    Over,
}

/// What is left to do after a step of the watcher has panicked, each part on
/// its own so that a panic in one leaves the rest done: the lookup and the
/// resolves ahead are given up, so that they start afresh, and the player is
/// shown as failed, once, as after a panic in the event loop.
fn recover(player: &Mutex<AppPlayer>, sink: &impl EventSink) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut player = lock(player);
        player.drop_lookup();
        player.stop_ahead();
    }));
    let _ = report_playback_failure(player, sink);
}

/// Returns once `work` is done; never without any.
async fn finished<T>(work: Option<&mut Work<'_, T>>) -> T {
    match work {
        Some(work) => work.await,
        None => std::future::pending().await,
    }
}

/// One look at the player: finds a stall, tells the gate of a recovery that gave
/// up, cancels one that may no longer send, and says what to do next.
fn step<S, T, G, Ss, St, Sg>(
    player: &Mutex<AppPlayer>,
    services: Services<'_, S, T, G, Ss, St, Sg>,
    resolver: &impl Resolver,
    sink: &impl EventSink,
) -> Next
where
    S: SecretStore,
    T: Transport,
    G: GateClock,
    Ss: SecretStore,
    St: Transport,
    Sg: GateClock + Clone,
{
    let Services {
        youtube,
        soundcloud,
    } = services;
    // The player's lock is never held while a service's state is asked or changed.
    let stalled = lock(player).check_stall();
    announce(stalled, sink);
    let gave_up = lock(player).take_gave_up();
    match gave_up {
        Some(SourceKind::SoundCloud) => soundcloud.count_failure(),
        Some(_) => youtube.count_failure(),
        None => {}
    }
    let pending = lock(player).pending_service();
    let blocked = pending.and_then(|service| match service {
        SourceKind::SoundCloud => soundcloud.ready_login().err().map(|e| e.to_string()),
        _ => youtube.ready().err().map(|e| e.to_string()),
    });
    if let Some(why) = blocked {
        let abandoned = lock(player).abandon_fetch(&why);
        announce(abandoned, sink);
    }
    let dropped = lock(player).take_dropped();
    if let Some(source) = dropped {
        resolver.forget(&source);
    }
    // Nothing is resolved ahead of a service that may not be asked.
    let mut shut = Vec::new();
    if youtube.status().gate != GateView::Ready {
        shut.push(SourceKind::YouTube);
    }
    if !soundcloud.open() {
        shut.push(SourceKind::SoundCloud);
    }
    let mut player = lock(player);
    player.shut_services(&shut);
    player.review_ahead();
    if let Some(request) = player.due_fetch() {
        return Next::Fetch(request);
    }
    if let Some(request) = player.due_match() {
        return Next::Match(request);
    }
    if let Some(request) = player.due_next() {
        return Next::HandOver(request);
    }
    if let Some(lookup) = player.due_lookup() {
        return Next::LookUp(lookup);
    }
    if let Some(request) = player.due_ahead() {
        return Next::Ahead(request);
    }
    Next::Sleep(player.recovery_wake())
}

/// Reads the library on a blocking thread, with the player free meanwhile.
async fn look_up(player: &Mutex<AppPlayer>, lookup: Lookup) {
    let lost = lookup.unanswered();
    let found = tokio::task::spawn_blocking(move || lookup.run()).await;
    lock(player).learn(found.unwrap_or(lost));
}

/// Resolves an entry before its turn. The resolver keeps the stream, which the
/// entry's own fetch then finds. Dropping this ends the run. The change to
/// announce, if the current song was waiting and got none.
async fn resolve_ahead(
    player: &Mutex<AppPlayer>,
    resolver: &impl Resolver,
    request: Fetch,
) -> Option<PlayerState> {
    let wanted = || lock(player).may_run_ahead(request.ticket);
    // Loading it waits until its URL works; resolving it need not.
    let outcome = resolver.prepare(&request.source, wanted).await;
    let outcome = outcome.map(|stream| stream.expires_at).map_err(no_stream);
    lock(player).finish_ahead(request.ticket, outcome)
}

/// Reads the next song's stream, which the resolve ahead left with the
/// resolver, and gives it to the player. Should there be none after all, the
/// song is loaded at its turn.
async fn hand_over(player: &Mutex<AppPlayer>, resolver: &impl Resolver, request: Fetch) {
    let wanted = || lock(player).awaits_next(request.ticket);
    let outcome = resolver.resolve(&request.source, wanted).await;
    let media = outcome.ok().map(|stream| stream.media());
    lock(player).finish_next(request.ticket, media);
}

/// Resolves the stream asked for and hands the player the outcome, unless
/// nobody waits for it any more.
async fn fetch(
    player: &Mutex<AppPlayer>,
    resolver: &impl Resolver,
    sink: &impl EventSink,
    request: Fetch,
) {
    let wanted = || lock(player).awaits_fetch(request.ticket);
    let (tell, told) = oneshot::channel();
    let resolve = resolver.resolve_telling(&request.source, wanted, tell);
    let report = async {
        if let Ok(ready_at_ms) = told.await {
            let waiting = lock(player).fetch_waits(request.ticket, ready_at_ms);
            announce(waiting, sink);
        }
    };
    let (outcome, ()) = tokio::join!(resolve, report);
    let outcome = outcome.map(|stream| stream.media()).map_err(no_stream);
    let finished = lock(player).finish_fetch(request.ticket, outcome);
    announce(finished, sink);
}

/// Why a song stops when the task that was to get it ready panicked.
pub(in crate::ipc) const TASK_PANICKED: &str = "Lumen ran into an error";

/// [`fetch`], as a task of its own: should it panic, the song is told, so that
/// it does not stay loading for good.
async fn fetch_to_the_end(
    player: &Mutex<AppPlayer>,
    resolver: &impl Resolver,
    sink: &impl EventSink,
    request: Fetch,
) {
    let ticket = request.ticket;
    let give_up = || {
        let abandoned = {
            let mut player = lock(player);
            let ours = player.awaits_fetch(ticket);
            ours.then(|| player.abandon_fetch(TASK_PANICKED)).flatten()
        };
        announce(abandoned, sink);
    };
    guard::finishing(give_up, fetch(player, resolver, sink, request)).await;
}

/// Runs the search `ticket` and hands the player its end, also when the search
/// panicked: the song is then answered by what the library holds.
async fn search_to_the_end(
    player: &Mutex<AppPlayer>,
    sink: &impl EventSink,
    ticket: u32,
    search: impl Future,
) {
    let finish = || {
        let finished = lock(player).finish_match(ticket);
        announce(finished, sink);
    };
    if guard::finishing(finish, search).await.is_some() {
        finish();
    }
}

/// What the player makes of a resolve that gave no stream.
fn no_stream(error: ResolveError) -> NoStream {
    NoStream {
        reason: error.to_string(),
        retry: error.worth_retrying(),
        skip: error.is_about_the_song(),
        counts: error.verdict() == Verdict::Failure,
    }
}

fn announce(state: Option<PlayerState>, sink: &impl EventSink) {
    if let Some(state) = state {
        // A failure means the window is gone: nobody is left to tell.
        let _ = sink.player_changed(&state);
    }
}

#[cfg(test)]
mod ahead_tests;
#[cfg(test)]
mod handover_tests;
#[cfg(test)]
mod mixed_tests;
#[cfg(test)]
mod panic_tests;
#[cfg(test)]
mod queue_tests;
#[cfg(test)]
mod tests;
