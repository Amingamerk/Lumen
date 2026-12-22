//! The web player behind the [`Engine`] seam. The player calls it under its own
//! lock, so nothing here waits: commands go to the driver, and what the driver
//! read last answers the player.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::mpsc;

use super::page::is_track_id;
use super::{Gate, Paused};
use crate::audio::{Engine, EngineError, Media};

/// What the engine asks of the driver.
#[derive(Debug, PartialEq)]
pub enum Command {
    Load {
        /// Names this load: what the driver hears of an earlier one is stale.
        generation: u64,
        track: String,
        title: String,
        start: Duration,
        /// When the engine took it, by the engine's clock.
        at: Duration,
    },
    Playing(bool),
    Seek(Duration),
    Volume(u8),
    /// Whether the window is to stay at the next stop.
    Keep(bool),
    Stop,
    /// The song cannot go on: it ends as a failed one.
    Abort,
}

#[derive(Debug, Default)]
struct State {
    generation: u64,
    position: Duration,
    duration: Duration,
    /// A load whose start the gate has yet to be told of.
    unrecorded: bool,
}

/// What the engine and its driver share.
#[derive(Clone)]
pub struct WebHandle {
    state: Arc<Mutex<State>>,
    gate: Arc<Gate>,
    /// Weak, so the driver ends when the engine is gone.
    commands: mpsc::WeakUnboundedSender<Command>,
}

impl WebHandle {
    pub fn is_current(&self, generation: u64) -> bool {
        self.lock().generation == generation
    }

    /// Whether the engine has moved past the load `generation`.
    pub(super) fn is_overtaken(&self, generation: u64) -> bool {
        self.lock().generation > generation
    }

    /// Ends the song that is loaded, as a failed one: the player goes on to its
    /// match.
    pub fn abort(&self) {
        if let Some(commands) = self.commands.upgrade() {
            // The driver is gone only when the app closes.
            let _ = commands.send(Command::Abort);
        }
    }

    /// The page of the load `generation` is about to be asked for: from here on
    /// it counts as a start, played or not. A load left before this never
    /// reached Spotify.
    pub(super) fn asked(&self, generation: u64) {
        let mut state = self.lock();
        if state.generation == generation {
            state.unrecorded = true;
        } else {
            drop(state);
            self.gate.record_start();
        }
    }

    /// Counts a load that has not played as a start all the same: Spotify may
    /// have been asked for a licence by now.
    pub fn settle(&self) {
        if std::mem::take(&mut self.lock().unrecorded) {
            self.gate.record_start();
        }
    }

    /// The page reports the load `generation` playing.
    pub(super) fn started(&self, generation: u64) {
        if self.is_current(generation) {
            self.settle();
        }
    }

    pub(super) fn report(&self, generation: u64, position: Duration, duration: Duration) {
        let mut state = self.lock();
        if state.generation == generation {
            state.position = position;
            state.duration = duration;
        }
    }

    pub(super) fn gate(&self) -> &Gate {
        &self.gate
    }

    /// Whether the gate can no longer keep its history.
    pub(super) fn history_lost(&self) -> bool {
        self.gate.paused() == Some(Paused::History)
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct WebEngine {
    handle: WebHandle,
    commands: mpsc::UnboundedSender<Command>,
    /// Whether the playback account is connected.
    connected: Box<dyn Fn() -> bool + Send>,
    /// Stamps each load, as the driver may get to it much later.
    clock: Box<dyn Fn() -> Duration + Send>,
    loaded: bool,
    /// What the driver was last told of keeping the window.
    kept: bool,
}

/// The engine, what it shares with its driver, and the driver's commands.
pub fn web_engine(
    gate: Arc<Gate>,
    connected: impl Fn() -> bool + Send + 'static,
    clock: impl Fn() -> Duration + Send + 'static,
) -> (WebEngine, WebHandle, mpsc::UnboundedReceiver<Command>) {
    let (commands, received) = mpsc::unbounded_channel();
    let handle = WebHandle {
        state: Arc::default(),
        gate,
        commands: commands.downgrade(),
    };
    let engine = WebEngine {
        handle: handle.clone(),
        commands,
        connected: Box::new(connected),
        clock: Box::new(clock),
        loaded: false,
        kept: false,
    };
    (engine, handle, received)
}

impl WebEngine {
    #[cfg(test)]
    pub fn commands(&self) -> mpsc::UnboundedSender<Command> {
        self.commands.clone()
    }

    fn send(&self, command: Command) {
        // The driver is gone only when the app closes.
        let _ = self.commands.send(command);
    }
}

impl Engine for WebEngine {
    /// The gate decides here and never waits: a song that may not start now is
    /// refused.
    fn load(&mut self, media: &Media, start: Duration) -> Result<(), EngineError> {
        self.handle.settle();
        let Media::Spotify { track_id, title } = media else {
            self.stop();
            return Err(EngineError::Unplayable);
        };
        if !is_track_id(track_id) || !(self.connected)() || !self.handle.gate.allows_start() {
            self.stop();
            return Err(EngineError::Unplayable);
        }
        let (generation, unrecorded) = {
            let mut state = self.handle.lock();
            let unrecorded = state.unrecorded;
            *state = State {
                generation: state.generation + 1,
                position: start,
                duration: Duration::ZERO,
                unrecorded: false,
            };
            (state.generation, unrecorded)
        };
        // The driver may have asked for the last song's page since the settle
        // above.
        if unrecorded {
            self.handle.gate.record_start();
        }
        self.loaded = true;
        self.send(Command::Load {
            generation,
            track: track_id.clone(),
            title: title.clone(),
            start,
            at: (self.clock)(),
        });
        Ok(())
    }

    fn stop(&mut self) {
        self.handle.settle();
        {
            let mut state = self.handle.lock();
            state.position = Duration::ZERO;
            state.duration = Duration::ZERO;
            if self.loaded {
                state.generation += 1;
            }
        }
        if std::mem::take(&mut self.loaded) {
            self.send(Command::Stop);
        }
    }

    fn set_playing(&mut self, playing: bool) {
        if self.loaded {
            self.send(Command::Playing(playing));
        }
    }

    /// Said at every change of the player, so only a new word is passed on.
    fn keep_web(&mut self, keep: bool) {
        if std::mem::replace(&mut self.kept, keep) != keep {
            self.send(Command::Keep(keep));
        }
    }

    fn seek(&mut self, position: Duration) {
        if self.loaded {
            self.handle.lock().position = position;
            self.send(Command::Seek(position));
        }
    }

    fn set_volume(&mut self, volume: u8) {
        self.send(Command::Volume(volume));
    }

    fn position(&self) -> Duration {
        self.handle.lock().position
    }

    fn duration(&self) -> Duration {
        self.handle.lock().duration
    }
}
