use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::super::safety::Endpoint;
use super::*;
use crate::sources::youtube::testing::FakeClock;

const NOW_MS: u64 = 1_700_000_000_000;

/// A saved history that outlives a gate, as the library does.
#[derive(Clone, Default)]
pub(crate) struct MemoryGate {
    pub saved: Arc<Mutex<Option<String>>>,
    pub unreadable: Arc<Mutex<bool>>,
    pub unwritable: Arc<Mutex<bool>>,
}

impl GateStore for MemoryGate {
    fn load(&self) -> Result<Option<String>, GateStoreError> {
        if *self.unreadable.lock().unwrap() {
            return Err(GateStoreError);
        }
        Ok(self.saved.lock().unwrap().clone())
    }

    fn save(&self, history: &str) -> Result<(), GateStoreError> {
        if *self.unwritable.lock().unwrap() {
            return Err(GateStoreError);
        }
        *self.saved.lock().unwrap() = Some(history.to_owned());
        Ok(())
    }
}

struct Rig {
    gate: Gate,
    store: MemoryGate,
    clock: FakeClock,
    changes: Arc<Mutex<usize>>,
}

fn open(store: &MemoryGate, clock: &FakeClock, changes: &Arc<Mutex<usize>>) -> Gate {
    let heard = Arc::clone(changes);
    Gate::open(store.clone(), clock.clone(), move || {
        *heard.lock().unwrap() += 1;
    })
}

fn rig() -> Rig {
    let store = MemoryGate::default();
    let clock = FakeClock::at(NOW_MS);
    let changes = Arc::default();
    let gate = open(&store, &clock, &changes);
    Rig {
        gate,
        store,
        clock,
        changes,
    }
}

impl Rig {
    fn wait(&self, secs: u64) {
        self.clock.advance(Duration::from_secs(secs));
    }

    fn restart(&mut self) {
        self.gate = open(&self.store, &self.clock, &self.changes);
    }
}

fn seen(endpoint: Endpoint, status: u16, licence_request: bool, stop: Option<StopReason>) -> Seen {
    Seen {
        endpoint,
        status,
        licence_request,
        stop,
    }
}

fn licence() -> Seen {
    seen(Endpoint::Licence, 200, true, None)
}

#[test]
fn no_number_of_starts_or_licence_requests_holds_playback_back() {
    let mut rig = rig();
    for _ in 0..40 {
        assert!(rig.gate.allows_start());
        rig.gate.record_start();
        assert_eq!(rig.gate.record(&licence()), None);
    }

    assert_eq!(rig.gate.paused(), None);
    rig.restart();
    assert!(rig.gate.allows_start());
}

#[test]
fn starts_and_licence_requests_are_counted_for_the_last_30_minutes() {
    let mut rig = rig();
    rig.gate.record_start();
    rig.gate.record(&licence());
    rig.wait(1_000);
    rig.gate.record_start();
    rig.gate.record_start();

    rig.restart();

    assert_eq!(rig.gate.starts(), Some(3));
    // The first one leaves the window 1800 s after it was made.
    rig.wait(800);
    rig.gate.record_start();
    assert_eq!(rig.gate.starts(), Some(3));
    let saved = rig.store.saved.lock().unwrap().clone().unwrap();
    let saved: serde_json::Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(saved["licences"], serde_json::json!([NOW_MS / 1_000]));
}

#[test]
fn a_history_saved_under_the_old_limits_loads_and_holds_nothing_back() {
    let mut rig = rig();
    let now = NOW_MS / 1_000;
    let many: Vec<u64> = (0..12).map(|ago| now - ago).collect();
    let old = serde_json::json!({
        "starts": many,
        "licences": many,
        "cooldown_until": null,
        "needs_login": false,
        "ads": {"seen": 1, "skipped": 1, "fell_back": 0},
    });
    *rig.store.saved.lock().unwrap() = Some(old.to_string());

    rig.restart();

    assert_eq!(rig.gate.paused(), None);
    assert!(rig.gate.allows_start());
    assert_eq!(rig.gate.starts(), Some(12));
}

#[test]
fn a_429_pauses_for_retry_after_and_at_least_an_hour() {
    for (retry_after, secs) in [(None, 3_600), (Some(30), 3_600), (Some(9_000), 9_000)] {
        let mut rig = rig();
        let reason = StopReason::RateLimited {
            retry_after_secs: retry_after,
        };
        let response = seen(Endpoint::Api, 429, false, Some(reason));

        assert_eq!(rig.gate.record(&response), Some(reason));

        let until_ms = NOW_MS + secs * 1_000;
        assert_eq!(rig.gate.paused(), Some(Paused::Until { until_ms }));
        rig.restart();
        rig.wait(secs - 1);
        assert!(!rig.gate.allows_start());
        // A new sign-in does not shorten a cool-down.
        rig.gate.logged_in();
        assert!(!rig.gate.allows_start());
        rig.wait(1);
        assert!(rig.gate.allows_start());
        assert_eq!(rig.gate.paused(), None);
    }
}

#[test]
fn a_refusal_a_rejected_session_and_a_challenge_stay_until_a_new_sign_in() {
    for reason in [
        StopReason::LicenceRefused { status: 403 },
        StopReason::SessionRejected,
        StopReason::Challenge,
    ] {
        let mut rig = rig();

        rig.gate.stop(reason);

        rig.restart();
        rig.wait(30 * 24 * 3_600);
        assert!(!rig.gate.allows_start(), "{reason:?}");
        assert_eq!(rig.gate.paused(), Some(Paused::Login), "{reason:?}");
        rig.gate.logged_in();
        assert!(rig.gate.allows_start(), "{reason:?}");
        rig.restart();
        assert!(rig.gate.allows_start(), "{reason:?}");
    }
}

#[test]
fn a_later_stop_never_shortens_one_in_force() {
    let shorter = StopReason::RateLimited {
        retry_after_secs: None,
    };
    let rig = rig();
    rig.gate.stop(StopReason::SessionRejected);
    rig.gate.stop(shorter);
    assert_eq!(rig.gate.paused(), Some(Paused::Login));

    let rig = self::rig();
    rig.gate.stop(StopReason::RateLimited {
        retry_after_secs: Some(9_000),
    });
    rig.gate.stop(shorter);
    let until_ms = NOW_MS + 9_000_000;
    assert_eq!(rig.gate.paused(), Some(Paused::Until { until_ms }));
}

#[test]
fn a_cooldown_and_a_needed_sign_in_are_kept_apart_in_either_order() {
    let rate_limited = StopReason::RateLimited {
        retry_after_secs: Some(9_000),
    };
    for stops in [
        [rate_limited, StopReason::SessionRejected],
        [StopReason::SessionRejected, rate_limited],
        [rate_limited, StopReason::Challenge],
        [StopReason::LicenceRefused { status: 403 }, rate_limited],
    ] {
        let mut rig = rig();
        for why in stops {
            rig.gate.stop(why);
        }

        rig.restart();
        assert_eq!(rig.gate.paused(), Some(Paused::Login), "{stops:?}");
        rig.gate.logged_in();

        let until_ms = NOW_MS + 9_000_000;
        let cooling = Some(Paused::Until { until_ms });
        assert_eq!(rig.gate.paused(), cooling, "{stops:?}");
        rig.restart();
        assert_eq!(rig.gate.paused(), cooling, "{stops:?}");
        rig.wait(8_999);
        assert!(!rig.gate.allows_start(), "{stops:?}");
        rig.wait(1);
        assert!(rig.gate.allows_start(), "{stops:?}");
    }
}

#[test]
fn a_cooldown_that_runs_out_leaves_the_needed_sign_in() {
    let rig = rig();
    rig.gate.stop(StopReason::RateLimited {
        retry_after_secs: None,
    });
    rig.gate.stop(StopReason::Challenge);

    rig.wait(3_600);

    assert_eq!(rig.gate.paused(), Some(Paused::Login));
    assert!(!rig.gate.allows_start());
}

#[test]
fn a_history_that_cannot_be_read_turns_playback_off() {
    let mut rig = rig();
    *rig.store.unreadable.lock().unwrap() = true;
    rig.restart();
    assert!(!rig.gate.allows_start());
    assert_eq!(rig.gate.paused(), Some(Paused::History));

    *rig.store.unreadable.lock().unwrap() = false;
    *rig.store.saved.lock().unwrap() = Some("{".to_owned());
    rig.restart();
    assert!(!rig.gate.allows_start());
    // Neither a sign-in nor a stop writes over what could not be read.
    rig.gate.logged_in();
    rig.gate.stop(StopReason::Challenge);
    assert!(!rig.gate.allows_start());
    assert_eq!(rig.store.saved.lock().unwrap().as_deref(), Some("{"));
}

#[test]
fn a_history_that_cannot_be_written_turns_playback_off() {
    let rig = rig();
    *rig.store.unwritable.lock().unwrap() = true;

    rig.gate.record_start();

    rig.wait(3_600);
    assert!(!rig.gate.allows_start());
    assert_eq!(rig.gate.paused(), Some(Paused::History));
}

#[test]
fn every_change_of_the_pause_is_told_and_a_start_tells_nothing() {
    let rig = rig();
    rig.gate.record_start();
    assert_eq!(*rig.changes.lock().unwrap(), 0);

    rig.gate.stop(StopReason::Challenge);
    assert_eq!(*rig.changes.lock().unwrap(), 1);

    rig.gate.logged_in();
    assert_eq!(*rig.changes.lock().unwrap(), 2);
}

#[test]
fn the_pause_goes_to_the_ui_in_its_wire_shape() {
    let wire = |paused: Paused| serde_json::to_value(paused).unwrap();

    assert_eq!(
        wire(Paused::Until { until_ms: 5 }),
        serde_json::json!({"kind": "until", "untilMs": 5})
    );
    assert_eq!(wire(Paused::Login), serde_json::json!({"kind": "login"}));
    assert_eq!(
        wire(Paused::History),
        serde_json::json!({"kind": "history"})
    );
}

#[test]
fn ads_are_counted_by_how_they_ended_and_kept() {
    let mut rig = rig();
    for step in [
        AdStep::Seen,
        AdStep::Skipped,
        AdStep::Seen,
        AdStep::FellBack,
    ] {
        rig.gate.record_ad(step);
    }
    rig.restart();
    rig.gate.record_ad(AdStep::Seen);

    let counted = AdCounts {
        seen: 3,
        skipped: 1,
        fell_back: 1,
    };
    assert_eq!(rig.gate.ads(), Some(counted));
    // Counts only: an ad paces and pauses nothing.
    assert!(rig.gate.allows_start());
    assert_eq!(rig.gate.paused(), None);
    let saved = rig.store.saved.lock().unwrap().clone().unwrap();
    assert!(
        saved.contains(r#""ads":{"seen":3,"skipped":1,"fell_back":1}"#),
        "{saved}"
    );
}

#[test]
fn a_history_saved_before_ads_were_counted_is_still_read() {
    let mut rig = rig();
    let old = r#"{"starts":[],"licences":[],"cooldown_until":null,"needs_login":true}"#;
    *rig.store.saved.lock().unwrap() = Some(old.to_owned());

    rig.restart();

    assert_eq!(rig.gate.paused(), Some(Paused::Login));
    assert_eq!(rig.gate.ads(), Some(AdCounts::default()));
}

#[test]
fn an_ad_that_cannot_be_counted_turns_playback_off() {
    let rig = rig();
    *rig.store.unwritable.lock().unwrap() = true;

    rig.gate.record_ad(AdStep::Seen);

    assert_eq!(rig.gate.paused(), Some(Paused::History));
}
