//! The account-safety ledger: paces track starts, counts licence requests and
//! remembers why a run was stopped. Saved to disk, so a restart forgets nothing.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// The window the licence limit is counted over (about 12 per 30 minutes).
pub const WINDOW_SECS: u64 = 1800;
/// Shortest pause after a 429, whatever `Retry-After` says.
pub const MIN_COOLDOWN_SECS: u64 = 3600;

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Track starts allowed in one window.
    pub max_starts: usize,
    /// No new start once this many licence requests are in the window.
    pub max_licences: usize,
    /// The run stops when the page itself reaches this many.
    pub stop_licences: usize,
    pub min_gap_secs: u64,
}

pub const LIVE: Limits = Limits {
    max_starts: 7,
    max_licences: 8,
    stop_licences: 10,
    min_gap_secs: 90,
};

/// For the local fake player only.
pub const FAKE: Limits = Limits {
    max_starts: 1000,
    max_licences: 1000,
    stop_licences: 1000,
    min_gap_secs: 2,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StopReason {
    RateLimited { retry_after_secs: Option<u64> },
    LicenceRefused { status: u16 },
    LicenceCeiling,
    SessionRejected { detail: String },
    Captcha { detail: String },
}

impl std::fmt::Display for StopReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RateLimited { retry_after_secs } => match retry_after_secs {
                Some(secs) => write!(f, "HTTP 429 (Retry-After {secs} s)"),
                None => f.write_str("HTTP 429 (no Retry-After)"),
            },
            Self::LicenceRefused { status } => write!(f, "licence refused (HTTP {status})"),
            Self::LicenceCeiling => f.write_str("too many licence requests in 30 minutes"),
            Self::SessionRejected { detail } => write!(f, "session rejected: {detail}"),
            Self::Captcha { detail } => write!(f, "captcha or challenge: {detail}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stop {
    pub reason: StopReason,
    pub at: u64,
    /// `None`: stays until cleared by hand (or, for a session, by a new login).
    pub until: Option<u64>,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Ledger {
    pub starts: Vec<u64>,
    pub licences: Vec<u64>,
    pub stop: Option<Stop>,
}

fn recent(times: &[u64], now: u64) -> Vec<u64> {
    let mut list: Vec<u64> = times
        .iter()
        .copied()
        .filter(|at| at + WINDOW_SECS > now)
        .collect();
    list.sort_unstable();
    list
}

/// Seconds until fewer than `max` of the entries are inside the window.
fn wait_for_room(times: &[u64], now: u64, max: usize) -> u64 {
    let list = recent(times, now);
    if list.len() < max {
        return 0;
    }
    (list[list.len() - max] + WINDOW_SECS).saturating_sub(now)
}

impl Ledger {
    /// A missing file is an empty ledger. An unreadable one is an error: the
    /// pacing history must not be lost silently.
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        match std::fs::read(path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.into()),
        }
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let partial = path.with_extension("tmp");
        std::fs::write(&partial, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(partial, path)?;
        Ok(())
    }

    pub fn wait_before_start(&self, now: u64, limits: &Limits) -> u64 {
        let gap = self
            .starts
            .iter()
            .max()
            .map_or(0, |last| (last + limits.min_gap_secs).saturating_sub(now));
        gap.max(wait_for_room(&self.starts, now, limits.max_starts))
            .max(wait_for_room(&self.licences, now, limits.max_licences))
    }

    pub fn record_start(&mut self, now: u64) {
        self.starts = recent(&self.starts, now);
        self.starts.push(now);
    }

    /// Returns true when the hard ceiling is reached.
    pub fn record_licence(&mut self, now: u64, limits: &Limits) -> bool {
        self.licences = recent(&self.licences, now);
        self.licences.push(now);
        self.licences.len() >= limits.stop_licences
    }

    pub fn record_stop(&mut self, now: u64, reason: StopReason) {
        let until = match &reason {
            StopReason::RateLimited { retry_after_secs } => {
                Some(now + retry_after_secs.unwrap_or(0).max(MIN_COOLDOWN_SECS))
            }
            StopReason::LicenceCeiling => Some(now + WINDOW_SECS),
            _ => None,
        };
        self.stop = Some(Stop {
            reason,
            at: now,
            until,
        });
    }

    /// The stop that still forbids a run.
    pub fn blocked(&self, now: u64) -> Option<&Stop> {
        self.stop
            .as_ref()
            .filter(|stop| stop.until.is_none_or(|until| until > now))
    }

    /// Clears a stop on the owner's request. A running cool-down stays.
    pub fn clear_stop(&mut self) {
        if self.stop.as_ref().is_some_and(|s| s.until.is_none()) {
            self.stop = None;
        }
    }

    /// A new login answers a rejected session, nothing else.
    pub fn logged_in(&mut self) {
        if matches!(
            self.stop,
            Some(Stop {
                reason: StopReason::SessionRejected { .. },
                ..
            })
        ) {
            self.stop = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: u64 = 1_000_000;

    #[test]
    fn keeps_a_gap_between_starts() {
        let mut ledger = Ledger::default();
        assert_eq!(ledger.wait_before_start(T, &LIVE), 0);
        ledger.record_start(T);
        assert_eq!(ledger.wait_before_start(T + 30, &LIVE), 60);
        assert_eq!(ledger.wait_before_start(T + 90, &LIVE), 0);
    }

    #[test]
    fn live_limits_stay_well_under_a_dozen() {
        let mut ledger = Ledger::default();
        for n in 0..7 {
            ledger.record_start(T + n * 100);
        }
        // The eighth start waits until the first leaves the window.
        assert_eq!(ledger.wait_before_start(T + 700, &LIVE), WINDOW_SECS - 700);
        assert_eq!(ledger.wait_before_start(T + WINDOW_SECS, &LIVE), 0);
        const { assert!(LIVE.max_starts < 12 && LIVE.stop_licences < 12) };
    }

    #[test]
    fn licence_requests_slow_and_then_stop_the_run() {
        let mut ledger = Ledger::default();
        for n in 0..8 {
            assert!(!ledger.record_licence(T + n, &LIVE));
        }
        assert_eq!(ledger.wait_before_start(T + 8, &LIVE), WINDOW_SECS - 8);
        assert!(!ledger.record_licence(T + 9, &LIVE));
        assert!(ledger.record_licence(T + 10, &LIVE));
    }

    #[test]
    fn a_429_blocks_for_at_least_an_hour() {
        let mut ledger = Ledger::default();
        let reason = StopReason::RateLimited {
            retry_after_secs: Some(30),
        };
        ledger.record_stop(T, reason);
        assert!(ledger.blocked(T + 3599).is_some());
        ledger.clear_stop();
        assert!(
            ledger.blocked(T + 3599).is_some(),
            "cool-down cannot be cleared"
        );
        assert!(ledger.blocked(T + 3600).is_none());

        let long = StopReason::RateLimited {
            retry_after_secs: Some(90_000),
        };
        ledger.record_stop(T, long);
        assert!(ledger.blocked(T + 89_999).is_some());
    }

    #[test]
    fn refusals_stay_until_cleared_and_a_login_only_clears_the_session() {
        let mut ledger = Ledger::default();
        ledger.record_stop(T, StopReason::LicenceRefused { status: 403 });
        ledger.logged_in();
        assert!(ledger.blocked(T + 1_000_000).is_some());
        ledger.clear_stop();
        assert!(ledger.blocked(T).is_none());

        let rejected = StopReason::SessionRejected {
            detail: "logged out".into(),
        };
        ledger.record_stop(T, rejected);
        ledger.logged_in();
        assert!(ledger.stop.is_none());
    }

    #[test]
    fn survives_a_restart_and_refuses_a_damaged_file() {
        let path = std::env::temp_dir().join(format!("spike79-ledger-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        assert!(Ledger::load(&path).unwrap().starts.is_empty());
        let mut ledger = Ledger::default();
        ledger.record_start(T);
        ledger.save(&path).unwrap();
        ledger.save(&path).unwrap();
        assert_eq!(Ledger::load(&path).unwrap().starts, [T]);
        std::fs::write(&path, "{").unwrap();
        assert!(Ledger::load(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }
}
