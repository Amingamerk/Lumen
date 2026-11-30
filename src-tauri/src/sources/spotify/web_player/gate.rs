//! The Spotify safety gate (docs/PROJECT.md section 3c): paces track starts and
//! licence requests, remembers that playback was stopped, and keeps both across
//! restarts. A history that cannot be read or written turns playback off.

use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use super::Seen;
use crate::library::WallClock;

/// The time starts and licence requests are counted over.
const WINDOW_SECS: u64 = 1_800;
/// Track starts allowed in one window.
const MAX_STARTS: usize = 7;
/// The least time between two starts.
const MIN_GAP_SECS: u64 = 90;
/// No new start once this many licence requests are in the window.
const MAX_LICENCES: usize = 8;
/// Playback stops when the page itself reaches this many.
const STOP_LICENCES: usize = 10;
/// The shortest pause after a 429, whatever `Retry-After` says.
const MIN_COOLDOWN_SECS: u64 = 3_600;

/// Why Spotify playback was stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    RateLimited {
        retry_after_secs: Option<u64>,
    },
    /// A licence or certificate request was refused.
    LicenceRefused {
        status: u16,
    },
    TooManyLicences,
    /// A 401, the login page or a log-in button.
    SessionRejected,
    /// A challenge page or frame.
    Challenge,
}

impl StopReason {
    /// How long it holds; `None` until a new sign-in.
    fn lasts_secs(self) -> Option<u64> {
        match self {
            Self::RateLimited { retry_after_secs } => {
                Some(retry_after_secs.unwrap_or(0).max(MIN_COOLDOWN_SECS))
            }
            Self::TooManyLicences => Some(WINDOW_SECS),
            Self::LicenceRefused { .. } | Self::SessionRejected | Self::Challenge => None,
        }
    }
}

/// What one ad in the player came to. Nothing of the ad itself is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdStep {
    /// It showed up.
    Seen,
    /// It went, and the song asked for was back.
    Skipped,
    /// The song was left for its match.
    FellBack,
}

/// The ads of all time, for the long test (issue #79). An ad that was left
/// before it came to anything is only among those seen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdCounts {
    pub seen: u32,
    pub skipped: u32,
    pub fell_back: u32,
}

/// Why no Spotify song can start for now. The wire shape is mirrored in
/// `src/lib/ipc.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Paused {
    /// A cool-down, in Unix milliseconds.
    Until { until_ms: u64 },
    /// Until the playback account signs in again.
    Login,
    /// The pacing history cannot be read or written.
    History,
}

/// Nothing from the store is passed on.
#[derive(Debug, Clone, Copy, thiserror::Error)]
#[error("the Spotify pacing history could not be used")]
pub struct GateStoreError;

/// Where the history is kept between launches: the library, in the app.
pub trait GateStore: Send + Sync {
    /// `None` if nothing was ever saved.
    fn load(&self) -> Result<Option<String>, GateStoreError>;
    fn save(&self, history: &str) -> Result<(), GateStoreError>;
}

/// What is saved. Times are Unix seconds. The two kinds of stop are kept apart,
/// so that neither replaces the other.
#[derive(Debug, Default, Serialize, Deserialize)]
struct History {
    starts: Vec<u64>,
    licences: Vec<u64>,
    /// When the longest cool-down ends.
    cooldown_until: Option<u64>,
    /// Playback waits for a new sign-in.
    needs_login: bool,
    #[serde(default)]
    ads: AdCounts,
}

impl History {
    /// The cool-down in force, if there is one.
    fn cooling(&self, now: u64) -> Option<u64> {
        self.cooldown_until.filter(|until| *until > now)
    }

    fn stopped(&self, now: u64) -> bool {
        self.needs_login || self.cooling(now).is_some()
    }

    /// Puts a stop in force. A cool-down is never shortened.
    fn stop(&mut self, now: u64, why: StopReason) {
        match why.lasts_secs() {
            Some(secs) => {
                let until = Some(now.saturating_add(secs));
                self.cooldown_until = self.cooldown_until.max(until);
            }
            None => self.needs_login = true,
        }
    }
}

/// Counts `now` among the times of the window, and drops those that left it.
fn count(times: &mut Vec<u64>, now: u64) -> usize {
    times.retain(|at| at.saturating_add(WINDOW_SECS) > now);
    times.push(now);
    times.len()
}

fn recent(times: &[u64], now: u64) -> usize {
    let inside = |at: &&u64| at.saturating_add(WINDOW_SECS) > now;
    times.iter().filter(inside).count()
}

pub struct Gate {
    store: Box<dyn GateStore>,
    clock: Box<dyn WallClock>,
    /// `None` once the history could not be read or written.
    history: Mutex<Option<History>>,
    /// Told when [`Self::paused`] may have changed.
    changed: Box<dyn Fn() + Send + Sync>,
}

impl Gate {
    /// Takes up the saved history.
    pub fn open(
        store: impl GateStore + 'static,
        clock: impl WallClock + 'static,
        changed: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let history = match store.load() {
            Ok(Some(saved)) => serde_json::from_str(&saved).ok(),
            Ok(None) => Some(History::default()),
            Err(_) => None,
        };
        Self {
            store: Box::new(store),
            clock: Box::new(clock),
            history: Mutex::new(history),
            changed: Box::new(changed),
        }
    }

    /// Whether a track may start now. It never waits: a song that may not start
    /// plays its match instead.
    pub fn allows_start(&self) -> bool {
        let now = self.now();
        self.lock().as_ref().is_some_and(|history| {
            let spaced = history
                .starts
                .iter()
                .all(|at| at.saturating_add(MIN_GAP_SECS) <= now);
            !history.stopped(now)
                && spaced
                && recent(&history.starts, now) < MAX_STARTS
                && recent(&history.licences, now) < MAX_LICENCES
        })
    }

    pub fn record_start(&self) {
        let now = self.now();
        self.change(|history| {
            count(&mut history.starts, now);
        });
    }

    /// Takes what the response watcher saw. The stop it made, if it made one.
    pub fn record(&self, seen: &Seen) -> Option<StopReason> {
        if !seen.licence_request && seen.stop.is_none() {
            return None;
        }
        let now = self.now();
        let mut stopped = None;
        self.change(|history| {
            let ceiling =
                seen.licence_request && count(&mut history.licences, now) >= STOP_LICENCES;
            stopped = seen.stop.or(ceiling.then_some(StopReason::TooManyLicences));
            if let Some(why) = stopped {
                history.stop(now, why);
            }
        });
        // A stop counts even if it could not be saved.
        stopped.or(seen.stop)
    }

    pub fn stop(&self, why: StopReason) {
        let now = self.now();
        self.change(|history| history.stop(now, why));
    }

    /// Counts a step of an ad. It paces and pauses nothing.
    pub fn record_ad(&self, step: AdStep) {
        self.change(|history| {
            let count = match step {
                AdStep::Seen => &mut history.ads.seen,
                AdStep::Skipped => &mut history.ads.skipped,
                AdStep::FellBack => &mut history.ads.fell_back,
            };
            *count = count.saturating_add(1);
        });
    }

    /// `None` once the history could not be used.
    #[cfg(test)]
    pub fn ads(&self) -> Option<AdCounts> {
        self.lock().as_ref().map(|history| history.ads)
    }

    /// A new sign-in lifts a stop without an end. A cool-down runs on.
    pub fn logged_in(&self) {
        self.change(|history| history.needs_login = false);
    }

    pub fn paused(&self) -> Option<Paused> {
        let now = self.now();
        let history = self.lock();
        let Some(history) = history.as_ref() else {
            return Some(Paused::History);
        };
        // A needed sign-in is told first: it is the one the user can act on.
        if history.needs_login {
            return Some(Paused::Login);
        }
        history.cooling(now).map(|until| Paused::Until {
            until_ms: until.saturating_mul(1_000),
        })
    }

    /// Changes the history and saves it. One that cannot be saved is given up.
    fn change(&self, change: impl FnOnce(&mut History)) {
        let before = self.paused();
        {
            let mut kept = self.lock();
            let Some(history) = kept.as_mut() else {
                return;
            };
            change(history);
            let saved = serde_json::to_string(history)
                .map_err(|_| GateStoreError)
                .and_then(|history| self.store.save(&history));
            if saved.is_err() {
                *kept = None;
            }
        }
        if self.paused() != before {
            (self.changed)();
        }
    }

    fn now(&self) -> u64 {
        self.clock.wall_ms() / 1_000
    }

    fn lock(&self) -> MutexGuard<'_, Option<History>> {
        self.history.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
pub(crate) mod tests;
