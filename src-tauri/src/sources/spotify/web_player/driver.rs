//! Carries a load out on the page: one task owns the window, takes the engine's
//! commands, looks at the page while a song is loaded and tells the player what
//! came of it.

use std::future::Future;
use std::time::Duration;

use tokio::sync::mpsc;
use tokio::time::{Instant, sleep_until};

use super::page::{Action, Reading};
use super::rules::{Outcome, Session};
use super::{AdStep, Command, Seen, WebHandle};
use crate::audio::EngineEvent;
use crate::guard;

#[derive(Debug, Clone, Copy, thiserror::Error)]
#[error("the Spotify player window could not be used")]
pub struct PageError;

/// The player window. Each call returns once it is done.
pub trait Page: Send {
    /// Shows the page of `track`, in a new window that is muted from the first
    /// moment, or in the one that is open.
    fn open(&mut self, track: &str) -> impl Future<Output = Result<(), PageError>> + Send;
    /// What the window shows, if it can be read. Also sets the volume.
    fn read(&mut self, volume: u8) -> impl Future<Output = Option<Reading>> + Send;
    fn press(&mut self, action: &Action, track: &str) -> impl Future<Output = ()> + Send;
    /// Tells the page that the song `track`, as read under `title` in `epoch`,
    /// may be heard. It takes no word from an epoch it has left, and mutes
    /// itself again as soon as it shows anything else.
    fn hear(&mut self, track: &str, title: &str, epoch: u64) -> impl Future<Output = ()> + Send;
    fn mute(&mut self, muted: bool) -> impl Future<Output = Result<(), PageError>> + Send;
    /// Goes to an empty page, which plays nothing and asks nothing of anyone.
    fn leave(&mut self) -> impl Future<Output = Result<(), PageError>> + Send;
    /// Has the window seen, as a song starts in no unseen page, and its browser
    /// give up the memory it can do without (ADR 0004's cap). It stays at that
    /// low level: a trimmed page plays all the same.
    fn save_memory(&mut self) -> impl Future<Output = ()> + Send;
    /// Destroys the window, if there is one.
    fn close(&mut self) -> impl Future<Output = ()> + Send;
}

/// How often the page is looked at while a song is loaded and playing.
pub const LOOK_EVERY: Duration = Duration::from_millis(500);
/// Until it has started, so that its start is soon seen.
const LOOK_WHILE_STARTING: Duration = Duration::from_millis(200);
/// And close to its end, where the page moves on to something of its own.
const LOOK_NEAR_END: Duration = Duration::from_millis(150);

/// A load this soon after the one before is one of several presses on the way
/// past songs: its page waits until they have stopped for this long. A load
/// that follows a song's end or failure was not pressed for and never waits.
const SETTLE: Duration = Duration::from_millis(400);

/// What a page that is not asked for yet waits for.
#[derive(Clone, Copy)]
enum Wait {
    /// The presses to stop, by this time of the driver's clock.
    Until(Duration),
    /// Play, as it was paused while it waited.
    Play,
}

/// The load in progress.
struct Playing {
    generation: u64,
    session: Session,
    /// `None` once its page has been asked for.
    wait: Option<Wait>,
}

pub struct Driver<P, E> {
    page: P,
    handle: WebHandle,
    commands: mpsc::UnboundedReceiver<Command>,
    /// Tells the player what the load of that generation came to.
    emit: E,
    clock: Box<dyn Fn() -> Duration + Send>,
    playing: Option<Playing>,
    /// The generation of a load that has been taken and is not `playing` yet.
    loading: Option<u64>,
    /// When the engine took the last load. `None` if the next one is not to
    /// wait.
    loaded_at: Option<Duration>,
    volume: u8,
    /// Whether there may be a window.
    open: bool,
    /// What the window was last told, once it has taken it.
    muted: Option<bool>,
    /// Whether the window stays at a stop, for the song that comes next.
    keep: bool,
    /// Told when an ad made Lumen leave a song.
    ad_stopped: Box<dyn Fn() + Send>,
}

impl<P: Page, E: FnMut(u64, EngineEvent) + Send> Driver<P, E> {
    pub fn new(
        page: P,
        handle: WebHandle,
        commands: mpsc::UnboundedReceiver<Command>,
        emit: E,
        clock: impl Fn() -> Duration + Send + 'static,
    ) -> Self {
        Self {
            page,
            handle,
            commands,
            emit,
            clock: Box::new(clock),
            playing: None,
            loading: None,
            loaded_at: None,
            volume: 100,
            open: false,
            muted: None,
            keep: false,
            ad_stopped: Box::new(|| {}),
        }
    }

    /// Has `told` called each time an ad makes Lumen leave a song.
    pub fn on_ad_stop(mut self, told: impl Fn() + Send + 'static) -> Self {
        self.ad_stopped = Box::new(told);
        self
    }

    #[cfg(test)]
    pub fn handle(&self) -> &WebHandle {
        &self.handle
    }

    /// Works until the engine is gone. `responses` is what the watcher saw. A
    /// panic in a step ends only that step: the song that was loaded is told it
    /// failed, once, and the loop takes what comes next.
    pub async fn run(self, responses: mpsc::UnboundedReceiver<Seen>) {
        // Kept outside the runs: a loop that panics between its steps goes on
        // with the same window and commands.
        let held = tokio::sync::Mutex::new((self, responses));
        let held = &held;
        guard::supervised("the Spotify player driver", || async move {
            let mut held = held.lock().await;
            let (driver, responses) = &mut *held;
            driver.drive(responses).await;
        })
        .await;
    }

    async fn drive(&mut self, responses: &mut mpsc::UnboundedReceiver<Seen>) {
        let mut next = Instant::now();
        loop {
            let live = self.live();
            tokio::select! {
                command = self.commands.recv() => {
                    let Some(command) = command else {
                        break;
                    };
                    let step = guard::caught(async {
                        self.command(command).await;
                        self.take_commands().await;
                    })
                    .await;
                    if step.is_err() {
                        self.recover().await;
                    }
                    next = Instant::now();
                }
                Some(seen) = responses.recv() => {
                    if guard::caught(self.heard(seen)).await.is_err() {
                        self.recover().await;
                    }
                }
                () = sleep_until(next), if live => {
                    if guard::caught(self.tick()).await.is_err() {
                        self.recover().await;
                    }
                    next = Instant::now() + self.interval();
                }
            }
        }
        self.close().await;
    }

    /// After a step has panicked, which the hook has logged: what it left of
    /// the window is not to be trusted, so the window goes and the song that
    /// was loaded, or was being loaded in its place, is told it failed. The
    /// song is let go of first, so that a panic in here cannot tell it twice,
    /// and no look is made of it again. Each part has a guard of its own, so
    /// that a panic in one leaves the rest done.
    async fn recover(&mut self) {
        // A load under way has replaced the song that was loaded.
        let generation = self.loading.take().or_else(|| self.live_generation());
        self.playing = None;
        let _ = guard::caught(self.mute()).await;
        let _ = guard::caught(self.destroy()).await;
        // What follows a failure was not pressed for.
        self.loaded_at = None;
        if let Some(generation) = generation {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                (self.emit)(generation, EngineEvent::Failed);
            }));
        }
    }

    /// Takes every command that waits.
    pub async fn take_commands(&mut self) {
        while let Ok(command) = self.commands.try_recv() {
            self.command(command).await;
        }
    }

    /// One look at the page while a song is loaded.
    pub async fn tick(&mut self) {
        let Some(generation) = self.live_generation() else {
            return;
        };
        // No song plays on while nothing can be counted.
        if self.handle.history_lost() {
            self.fail().await;
            return;
        }
        // Nothing is read for a page that has not been asked for.
        if let Some(wait) = self.playing.as_ref().and_then(|playing| playing.wait) {
            if matches!(wait, Wait::Until(due) if (self.clock)() >= due) {
                self.ask_held(generation).await;
            }
            return;
        }
        let reading = self.page.read(self.volume).await;
        // The engine may have moved on while the page answered.
        if !self.handle.is_current(generation) {
            self.silence().await;
            return;
        }
        let now = (self.clock)();
        let Some(playing) = &mut self.playing else {
            return;
        };
        let look = playing.session.look(reading.as_ref(), now);
        let (position, duration) = (playing.session.position(), playing.session.duration());
        let track = playing.session.track().to_owned();
        let started = playing.session.started();
        if !look.audible && !self.silence().await {
            return;
        }
        for step in &look.ads {
            self.handle.gate().record_ad(*step);
            if *step == AdStep::FellBack {
                (self.ad_stopped)();
            }
        }
        // The look may have given the song up already: the player is told all
        // the same.
        if self.handle.history_lost() {
            self.give_up(generation).await;
            return;
        }
        if look.started {
            self.handle.started(generation);
            if self.handle.history_lost() {
                self.fail().await;
                return;
            }
        }
        self.handle.report(generation, position, duration);
        for action in &look.actions {
            // A press that is to start the song. What the page took while it
            // loaded is given up first, so that the start does not come on top.
            if !started && matches!(action, Action::Start | Action::Resume) {
                self.page.save_memory().await;
                // The engine may have moved on meanwhile: a stale
                // press would start a song nobody asked for.
                if !self.handle.is_current(generation) {
                    self.silence().await;
                    return;
                }
            }
            self.page.press(action, &track).await;
            // Or while it was pressed: a stale song is not to be heard.
            if !self.handle.is_current(generation) {
                self.silence().await;
                return;
            }
        }
        if look.audible {
            let page = reading.as_ref().and_then(|reading| reading.page.as_ref());
            if let Some(page) = page
                && let Some(title) = page.title.as_deref()
            {
                self.page.hear(&track, title, page.epoch).await;
            }
            self.unmute().await;
        }
        for event in look.events {
            (self.emit)(generation, event);
        }
        // After the sound is on, so that nothing waits for this. The start
        // took memory of its own.
        if look.started {
            self.page.save_memory().await;
        }
        match look.outcome {
            None => {}
            Some(Outcome::Ended) => self.end(generation).await,
            Some(Outcome::Failed) => self.give_up(generation).await,
            Some(Outcome::Stopped(why)) => {
                self.handle.gate().stop(why);
                self.give_up(generation).await;
            }
        }
    }

    /// Takes one response the watcher saw.
    pub async fn heard(&mut self, seen: Seen) {
        let stopped = self.handle.gate().record(&seen).is_some();
        if stopped || self.handle.history_lost() {
            self.fail().await;
        }
    }

    async fn command(&mut self, command: Command) {
        match command {
            Command::Load {
                generation,
                track,
                title,
                start,
                at,
            } => self.load(generation, &track, &title, start, at).await,
            Command::Playing(wanted) => {
                let now = (self.clock)();
                let mut resumed = None;
                if let Some(playing) = &mut self.playing {
                    playing.session.set_playing(wanted, now);
                    match playing.wait {
                        Some(_) if !wanted => playing.wait = Some(Wait::Play),
                        Some(Wait::Play) => resumed = Some(playing.generation),
                        _ => {}
                    }
                }
                if !wanted {
                    self.silence().await;
                }
                if let Some(generation) = resumed {
                    self.ask_held(generation).await;
                }
            }
            Command::Seek(position) => {
                let now = (self.clock)();
                if let Some(playing) = &mut self.playing {
                    playing.session.seek(position, now);
                }
            }
            Command::Volume(volume) => self.volume = volume,
            Command::Keep(keep) => {
                self.keep = keep;
                // A window that only waits goes with the reason to.
                if !keep && self.playing.is_none() {
                    self.close().await;
                }
            }
            Command::Stop => self.stop().await,
            Command::Abort => self.fail().await,
        }
    }

    /// Takes up a load the engine took `at`. Its page is asked for at once,
    /// unless it came in quick succession with the one before.
    async fn load(
        &mut self,
        generation: u64,
        track: &str,
        title: &str,
        start: Duration,
        at: Duration,
    ) {
        // The window that is open falls silent before it goes anywhere. One that
        // will not is closed, and the new song gets a window of its own.
        self.loading = Some(generation);
        self.silence().await;
        // Left already, while the driver was busy: what the engine wants now
        // comes behind it. Only its time is kept, as it was a press all the same.
        if self.handle.is_overtaken(generation) {
            self.loading = None;
            self.loaded_at = Some(at);
            return;
        }
        let now = (self.clock)();
        // By when each was made: the driver may get to them much later.
        let quick = self
            .loaded_at
            .is_some_and(|before| at.saturating_sub(before) < SETTLE);
        // The song before is not to go on while this one waits.
        if quick && self.open && self.page.leave().await.is_err() {
            self.destroy().await;
        }
        let session = Session::new(track, title, start, now);
        self.playing = Some(Playing {
            generation,
            session,
            wait: quick.then_some(Wait::Until(now + SETTLE)),
        });
        self.loading = None;
        // Before the page is asked for, as a failure there forgets it.
        self.loaded_at = Some(at);
        if !quick {
            self.ask().await;
        }
    }

    /// Asks for the page of a load that has waited, unless it is no longer to
    /// be had.
    async fn ask_held(&mut self, generation: u64) {
        // The engine has moved on: what it wants instead is on its way.
        if !self.handle.is_current(generation) {
            self.playing = None;
            return;
        }
        // The gate may have stopped since the engine asked it.
        if !self.handle.gate().allows_start() {
            self.fail().await;
            return;
        }
        self.ask().await;
    }

    /// Asks for the page of the load in `playing`.
    async fn ask(&mut self) {
        let now = (self.clock)();
        let Some(playing) = &mut self.playing else {
            return;
        };
        playing.wait = None;
        playing.session.asked(now);
        let generation = playing.generation;
        let track = playing.session.track().to_owned();
        self.handle.asked(generation);
        let new = !self.open;
        self.open = true;
        // One that is open is seen for its next page, which may start the song
        // by itself, and gives up what the last one left.
        if !new {
            self.page.save_memory().await;
        }
        if self.page.open(&track).await.is_err() {
            self.fail().await;
            return;
        }
        if new {
            self.muted = None;
            self.silence().await;
        }
        if self.live_generation() == Some(generation) {
            (self.emit)(generation, EngineEvent::Opening);
        }
    }

    /// Lets go of the song. The window stays for one that comes next, on an
    /// empty page, so that nothing of Spotify's own goes on in it; unless the
    /// account is paused.
    async fn stop(&mut self) {
        if !self.keep || !self.open || self.handle.gate().paused().is_some() {
            self.close().await;
            return;
        }
        if !self.mute().await {
            self.destroy().await;
            return;
        }
        self.playing = None;
        if self.page.leave().await.is_err() {
            self.destroy().await;
        }
    }

    /// The song played to its end. Unless the player loads another Spotify song
    /// now, or stops this one to keep the window, it goes.
    async fn end(&mut self, generation: u64) {
        // What follows an end was not pressed for: it does not wait, and a
        // press right after it is the first one.
        self.loaded_at = None;
        (self.emit)(generation, EngineEvent::Ended);
        self.take_commands().await;
        self.loaded_at = None;
        if self.playing.as_ref().map(|p| p.generation) == Some(generation) {
            self.close().await;
        }
    }

    /// Closes the window and, if a song was loaded, tells the player that it
    /// failed.
    async fn fail(&mut self) {
        match self.live_generation() {
            Some(generation) => self.give_up(generation).await,
            None => self.close().await,
        }
    }

    async fn give_up(&mut self, generation: u64) {
        self.close().await;
        // The player goes on by itself: that load does not wait.
        self.loaded_at = None;
        (self.emit)(generation, EngineEvent::Failed);
    }

    /// Mutes the window, then destroys it.
    async fn close(&mut self) {
        // It goes whether or not it takes the mute.
        self.mute().await;
        self.destroy().await;
    }

    async fn destroy(&mut self) {
        self.playing = None;
        self.muted = None;
        if std::mem::take(&mut self.open) {
            self.page.close().await;
        }
    }

    /// Mutes the window. One that will not be muted is closed, and its song has
    /// failed; false then.
    async fn silence(&mut self) -> bool {
        if self.mute().await {
            return true;
        }
        let generation = self.live_generation();
        self.destroy().await;
        if let Some(generation) = generation {
            // The player goes on by itself, unless the song was left already.
            if self.handle.is_current(generation) {
                self.loaded_at = None;
            }
            (self.emit)(generation, EngineEvent::Failed);
        }
        false
    }

    /// Tells the window to mute, unless it is muted or there is none. False if
    /// it would not.
    async fn mute(&mut self) -> bool {
        if !self.open || self.muted == Some(true) {
            return true;
        }
        // A change that is given up on may still be carried out, so until one
        // succeeds the window counts as neither.
        self.muted = None;
        let taken = self.page.mute(true).await.is_ok();
        if taken {
            self.muted = Some(true);
        }
        taken
    }

    async fn unmute(&mut self) {
        if !self.open || self.muted == Some(false) {
            return;
        }
        self.muted = None;
        if self.page.mute(false).await.is_ok() {
            self.muted = Some(false);
        }
    }

    fn live_generation(&self) -> Option<u64> {
        let playing = self.playing.as_ref().filter(|p| !p.session.done())?;
        Some(playing.generation)
    }

    fn live(&self) -> bool {
        self.live_generation().is_some()
    }

    fn interval(&self) -> Duration {
        match &self.playing {
            Some(Playing {
                wait: Some(Wait::Until(due)),
                ..
            }) => due.saturating_sub((self.clock)()),
            Some(Playing {
                wait: Some(Wait::Play),
                ..
            }) => LOOK_EVERY,
            Some(playing) if playing.session.near_end() => LOOK_NEAR_END,
            Some(playing) if !playing.session.started() => LOOK_WHILE_STARTING,
            _ => LOOK_EVERY,
        }
    }
}

#[cfg(test)]
#[path = "driver_tests.rs"]
mod tests;
