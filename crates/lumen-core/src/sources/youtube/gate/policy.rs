//! The gate's rules as pure state: what a reply does to it and what it blocks.
//! Times are passed in as Unix milliseconds.

use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

const FIRST_BACKOFF_MS: u64 = 60_000;
const MAX_BACKOFF_MS: u64 = 3_600_000;
/// The least wait of [`Verdict::HourLimited`].
const HOUR_LIMIT_MS: u64 = 3_600_000;
/// The backoff step that already waits [`MAX_BACKOFF_MS`].
const MAX_STEP: u32 = 6;
/// The time after a cool-down that lowers the backoff step by one.
const STEP_FADE_MS: u64 = 3_600_000;
const MAX_FAILURES: u32 = 3;

/// What one run's outcome means to the gate.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Success,
    /// A 429. `retry_after` is the header as received.
    RateLimited {
        retry_after: Option<String>,
    },
    /// A rate limit that is not asked again for at least an hour.
    HourLimited {
        retry_after: Option<String>,
    },
    /// A captcha or "unusual traffic" answer.
    BotCheck,
    Failure,
    /// The session was refused. Counts nothing: the account handles it.
    Rejected,
    /// Nothing counted: the request never reached the service.
    Neutral,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PauseReason {
    BotCheck,
    RepeatedFailures,
    StateUnreadable,
    StateUnwritable,
    ExpiryUnsaved,
}

/// Whether the gate lets requests through. The wire shape is mirrored in
/// `src/lib/ipc.ts`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum GateView {
    Ready,
    CoolingDown { until_ms: u64 },
    Paused { reason: PauseReason },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GateState {
    /// Zero when there never was a cool-down.
    pub cooldown_until_ms: u64,
    /// The backoff step as the last cool-down left it. From the end of that
    /// cool-down it counts for one less with each full hour.
    pub rate_limits: u32,
    /// Cool-downs since the last success. The step never counts for less.
    pub unanswered: u32,
    /// Failures in a row.
    pub failures: u32,
    pub paused: Option<PauseReason>,
}

impl GateState {
    /// `jitter` is any number; it only ever lengthens a wait.
    pub fn apply(&mut self, verdict: &Verdict, now_ms: u64, jitter: u64) {
        match verdict {
            Verdict::Success => {
                self.failures = 0;
                self.unanswered = 0;
            }
            Verdict::RateLimited { retry_after } | Verdict::HourLimited { retry_after } => {
                let least = match verdict {
                    Verdict::HourLimited { .. } => HOUR_LIMIT_MS,
                    _ => 0,
                };
                let asked = retry_after
                    .as_deref()
                    .and_then(|value| parse_retry_after(value, now_ms));
                self.cool_down(asked.unwrap_or(0).max(least), now_ms, jitter);
            }
            // A cool-down too, so Resume cannot send the next request at once.
            Verdict::BotCheck => {
                self.cool_down(0, now_ms, jitter);
                self.pause(PauseReason::BotCheck);
            }
            Verdict::Failure => {
                self.failures = self.failures.saturating_add(1);
                if self.failures >= MAX_FAILURES {
                    self.pause(PauseReason::RepeatedFailures);
                }
            }
            Verdict::Rejected | Verdict::Neutral => {}
        }
    }

    /// Starts the next backoff step, waiting at least `minimum_ms`. A running
    /// cool-down is never shortened.
    fn cool_down(&mut self, minimum_ms: u64, now_ms: u64, jitter: u64) {
        let wait_at = |step: u32| {
            let backoff = (FIRST_BACKOFF_MS << step.min(MAX_STEP)).min(MAX_BACKOFF_MS);
            let base = backoff.max(minimum_ms);
            base.saturating_add(jitter % (base / 4 + 1))
        };
        let step = self.faded_step(now_ms);
        // The longer of the two waits, not the wait of the higher step: what
        // is added at random to a longer base can be less than to a shorter one.
        let wait = wait_at(step).max(wait_at(self.unanswered));
        let step = step.max(self.unanswered);
        self.rate_limits = step.saturating_add(1).min(MAX_STEP);
        self.unanswered = self.unanswered.saturating_add(1);
        self.cooldown_until_ms = self.cooldown_until_ms.max(now_ms.saturating_add(wait));
    }

    /// [`Self::rate_limits`] less one for each full hour since the last
    /// cool-down ended. Worked out when a limit needs it and never stored, so a
    /// wrong clock changes nothing by itself, and one behind the saved time
    /// counts no hour.
    fn faded_step(&self, now_ms: u64) -> u32 {
        let hours = now_ms.saturating_sub(self.cooldown_until_ms) / STEP_FADE_MS;
        let hours = u32::try_from(hours).unwrap_or(u32::MAX);
        self.rate_limits.min(MAX_STEP).saturating_sub(hours)
    }

    /// The first reason stays until Resume.
    pub fn pause(&mut self, reason: PauseReason) {
        self.paused.get_or_insert(reason);
    }

    pub fn view(&self, now_ms: u64) -> GateView {
        match self.paused {
            Some(reason) => GateView::Paused { reason },
            None if now_ms < self.cooldown_until_ms => GateView::CoolingDown {
                until_ms: self.cooldown_until_ms,
            },
            None => GateView::Ready,
        }
    }

    /// Ends a pause. A running cool-down and the backoff step stay.
    pub fn resume(&mut self) {
        self.paused = None;
        self.failures = 0;
    }
}

/// The wait a `Retry-After` header asks for, from seconds or an HTTP date.
fn parse_retry_after(value: &str, now_ms: u64) -> Option<u64> {
    let value = value.trim();
    if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
        // Only too many digits can fail here: that is still a very long wait.
        let seconds: u64 = value.parse().unwrap_or(u64::MAX);
        return Some(seconds.saturating_mul(1_000));
    }
    let date = httpdate::parse_http_date(value).ok()?;
    let at = date.duration_since(UNIX_EPOCH).ok()?.as_millis();
    Some(u64::try_from(at).unwrap_or(u64::MAX).saturating_sub(now_ms))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_700_000_000_000;

    fn limited(retry_after: Option<&str>) -> Verdict {
        Verdict::RateLimited {
            retry_after: retry_after.map(str::to_owned),
        }
    }

    /// Applies one verdict at `NOW` and returns how long the cool-down then is.
    fn wait(state: &mut GateState, verdict: Verdict, jitter: u64) -> u64 {
        state.apply(&verdict, NOW, jitter);
        match state.view(NOW) {
            GateView::CoolingDown { until_ms } => until_ms - NOW,
            _ => 0,
        }
    }

    #[test]
    fn a_429_cools_down_for_at_least_retry_after() {
        let mut state = GateState::default();

        assert_eq!(wait(&mut state, limited(Some("120")), 0), 120_000);

        assert_eq!(
            state.view(NOW + 119_999),
            GateView::CoolingDown {
                until_ms: NOW + 120_000
            }
        );
        assert_eq!(state.view(NOW + 120_000), GateView::Ready);
    }

    #[test]
    fn without_retry_after_the_wait_doubles_up_to_an_hour() {
        let mut state = GateState::default();

        let waits: Vec<u64> = (0..8)
            .map(|step| {
                // Each 429 arrives after the previous wait is over.
                let now = NOW + step * 10_000_000;
                state.apply(&limited(None), now, 0);
                (state.cooldown_until_ms - now) / 1_000
            })
            .collect();

        assert_eq!(waits, [60, 120, 240, 480, 960, 1_920, 3_600, 3_600]);
    }

    #[test]
    fn jitter_only_adds_up_to_a_quarter() {
        for jitter in [0, 1, 25_000, 25_001, 1_000_000, u64::MAX] {
            let waited = wait(&mut GateState::default(), limited(Some("100")), jitter);

            assert!((100_000..=125_000).contains(&waited), "{jitter}: {waited}");
        }
        let jittered = wait(&mut GateState::default(), limited(Some("100")), 25_000);
        assert_eq!(jittered, 125_000);
    }

    #[test]
    fn a_short_retry_after_still_waits_the_backoff_step() {
        for header in ["0", "5"] {
            assert_eq!(
                wait(&mut GateState::default(), limited(Some(header)), 0),
                60_000,
                "{header}"
            );
        }
    }

    #[test]
    fn an_hour_limit_waits_an_hour_or_a_longer_retry_after() {
        let hour = |retry_after: Option<&str>| Verdict::HourLimited {
            retry_after: retry_after.map(str::to_owned),
        };
        for (header, waited) in [(None, 3_600), (Some("120"), 3_600), (Some("9000"), 9_000)] {
            assert_eq!(
                wait(&mut GateState::default(), hour(header), 0),
                waited * 1_000,
                "{header:?}"
            );
        }
        // Jitter only adds, and a longer running cool-down stays.
        let jittered = wait(&mut GateState::default(), hour(None), 900_000);
        assert_eq!(jittered, 4_500_000);
        let mut state = GateState::default();
        wait(&mut state, limited(Some("9000")), 0);
        assert_eq!(wait(&mut state, hour(None), 0), 9_000_000);
        // Nor does a later 429 shorten the hour.
        let mut state = GateState::default();
        wait(&mut state, hour(None), 0);
        assert_eq!(wait(&mut state, limited(None), 0), 3_600_000);
    }

    #[test]
    fn a_short_wait_never_shortens_a_running_one() {
        let mut state = GateState::default();
        wait(&mut state, limited(Some("600")), 0);

        assert_eq!(wait(&mut state, limited(Some("1")), 0), 600_000);
    }

    #[test]
    fn retry_after_is_seconds_or_an_http_date() {
        // 90 s and 600 s after `NOW`, which is Tue, 14 Nov 2023 22:13:20 GMT.
        for (header, waited) in [
            (" 90 ", 90_000),
            ("Tue, 14 Nov 2023 22:23:20 GMT", 600_000),
            // Past dates, junk and signs fall back to the backoff step.
            ("Tue, 14 Nov 2023 22:00:00 GMT", 60_000),
            ("soon", 60_000),
            ("-5", 60_000),
            ("", 60_000),
        ] {
            assert_eq!(
                wait(&mut GateState::default(), limited(Some(header)), 0),
                waited,
                "{header:?}"
            );
        }
    }

    #[test]
    fn a_huge_retry_after_is_honored_without_overflow() {
        for header in ["18446744073709551615", "99999999999999999999999"] {
            let mut state = GateState::default();

            state.apply(&limited(Some(header)), NOW, u64::MAX);

            assert_eq!(state.cooldown_until_ms, u64::MAX, "{header}");
        }
    }

    #[test]
    fn a_bot_check_pauses_at_once_and_starts_a_growing_cooldown() {
        let mut state = GateState::default();

        state.apply(&Verdict::BotCheck, NOW, 0);

        let paused = GateView::Paused {
            reason: PauseReason::BotCheck,
        };
        assert_eq!(state.view(NOW), paused);
        state.resume();
        assert_eq!(
            state.view(NOW),
            GateView::CoolingDown {
                until_ms: NOW + 60_000
            }
        );
        state.apply(&Verdict::BotCheck, NOW + 60_000, 0);
        assert_eq!(state.cooldown_until_ms, NOW + 180_000);
    }

    #[test]
    fn the_third_failure_in_a_row_pauses() {
        let mut state = GateState::default();
        for verdict in [
            Verdict::Failure,
            Verdict::Failure,
            Verdict::Success,
            Verdict::Failure,
            Verdict::Failure,
        ] {
            state.apply(&verdict, NOW, 0);
        }
        assert_eq!(state.view(NOW), GateView::Ready);

        state.apply(&Verdict::Failure, NOW, 0);

        assert_eq!(
            state.view(NOW),
            GateView::Paused {
                reason: PauseReason::RepeatedFailures
            }
        );
    }

    #[test]
    fn rejected_and_neutral_neither_count_nor_reset() {
        let mut state = GateState::default();
        state.apply(&limited(None), 0, 0);
        state.apply(&Verdict::Failure, NOW, 0);
        let before = state.clone();

        state.apply(&Verdict::Rejected, NOW, 0);
        state.apply(&Verdict::Neutral, NOW, 0);

        assert_eq!(state, before);
    }

    #[test]
    fn a_success_resets_the_failures_only() {
        let mut state = GateState::default();
        state.apply(&limited(Some("600")), NOW, 0);
        state.apply(&Verdict::Failure, NOW, 0);

        state.apply(&Verdict::Success, NOW, 0);

        assert_eq!((state.failures, state.rate_limits), (0, 1));
        assert_eq!(state.cooldown_until_ms, NOW + 600_000);
    }

    const HOUR: u64 = 3_600_000;

    /// The seconds a 429 at `now` asks to wait.
    fn limit_at(state: &mut GateState, now: u64) -> u64 {
        state.apply(&limited(None), now, 0);
        (state.cooldown_until_ms - now) / 1_000
    }

    /// Four limits, each waited out and followed by a success.
    fn answered() -> GateState {
        let mut state = GateState::default();
        let mut now = NOW;
        for _ in 0..4 {
            limit_at(&mut state, now);
            now = state.cooldown_until_ms;
            state.apply(&Verdict::Success, now, 0);
        }
        state
    }

    #[test]
    fn a_success_after_a_429_does_not_reset_the_step() {
        let mut state = GateState::default();
        let mut now = NOW;

        let waits: Vec<u64> = (0..8)
            .map(|_| {
                let waited = limit_at(&mut state, now);
                now = state.cooldown_until_ms;
                state.apply(&Verdict::Success, now, 0);
                waited
            })
            .collect();

        assert_eq!(waits, [60, 120, 240, 480, 960, 1_920, 3_600, 3_600]);
    }

    #[test]
    fn the_step_falls_by_one_for_each_full_hour_after_a_wait() {
        let state = answered();
        let end = state.cooldown_until_ms;

        for (quiet, waits) in [
            (0, 960),
            (HOUR - 1, 960),
            (HOUR, 480),
            (2 * HOUR, 240),
            (4 * HOUR, 60),
            (1_000 * HOUR, 60),
        ] {
            assert_eq!(limit_at(&mut state.clone(), end + quiet), waits, "{quiet}");
        }
        // The next one counts on from where the hours left it.
        let mut state = state;
        assert_eq!(limit_at(&mut state, end + 2 * HOUR), 240);
        let end = state.cooldown_until_ms;
        state.apply(&Verdict::Success, end, 0);
        assert_eq!(limit_at(&mut state, end), 480);
    }

    #[test]
    fn a_step_past_the_longest_wait_is_one_hour_from_falling() {
        let mut state = GateState::default();
        let mut now = NOW;
        for _ in 0..20 {
            limit_at(&mut state, now);
            now = state.cooldown_until_ms;
            state.apply(&Verdict::Success, now, 0);
        }

        assert_eq!(limit_at(&mut state.clone(), now + HOUR), 1_920);
    }

    #[test]
    fn hours_without_a_success_do_not_lower_the_step() {
        let mut state = GateState::default();
        let mut now = NOW;
        for waited in [60, 120, 240] {
            assert_eq!(limit_at(&mut state, now), waited);
            now = state.cooldown_until_ms + 24 * HOUR;
        }
        // One success, and the hours since the last wait count.
        state.apply(&Verdict::Success, now, 0);
        assert_eq!(limit_at(&mut state, now), 60);
    }

    #[test]
    fn a_clock_that_moves_the_wrong_way_does_not_wipe_the_step() {
        let year = 365 * 24 * HOUR;
        let mut state = answered();
        let end = state.cooldown_until_ms;

        // Set back: no hour has passed, so the step counts on, and the saved
        // end of the last wait is not brought forward.
        let mut set_back = state.clone();
        set_back.apply(&limited(None), end - year, 0);
        assert_eq!((set_back.rate_limits, set_back.cooldown_until_ms), (5, end));
        // Set far ahead and back again, with no limit meanwhile.
        state.apply(&Verdict::Success, end + year, 0);
        state.apply(&Verdict::Failure, end + year, 0);
        state.resume();
        assert_eq!(limit_at(&mut state, end), 960);
    }

    /// The rule before the step faded: a success set it to 0.
    #[derive(Default)]
    struct Former {
        until_ms: u64,
        rate_limits: u32,
    }

    impl Former {
        fn apply(&mut self, verdict: &Verdict, now_ms: u64, jitter: u64) {
            let asked = |retry_after: &Option<String>| {
                let value = retry_after.as_deref();
                value
                    .and_then(|value| parse_retry_after(value, now_ms))
                    .unwrap_or(0)
            };
            let minimum = match verdict {
                Verdict::Success => return self.rate_limits = 0,
                Verdict::RateLimited { retry_after } => asked(retry_after),
                Verdict::HourLimited { retry_after } => asked(retry_after).max(HOUR),
                Verdict::BotCheck => 0,
                Verdict::Failure | Verdict::Rejected | Verdict::Neutral => return,
            };
            let backoff = (60_000_u64 << self.rate_limits.min(6)).min(HOUR);
            let base = backoff.max(minimum);
            let wait = base.saturating_add(jitter % (base / 4 + 1));
            self.rate_limits = self.rate_limits.saturating_add(1);
            self.until_ms = self.until_ms.max(now_ms.saturating_add(wait));
        }
    }

    /// Splitmix64, so that the sequences are the same on every run.
    fn random(seed: &mut u64) -> u64 {
        *seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = *seed;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    #[test]
    fn no_cool_down_ends_earlier_than_it_did_before_the_step_faded() {
        let mut seed = 613;
        for sequence in 0..20_000 {
            let (mut state, mut former) = (GateState::default(), Former::default());
            let mut now = NOW;
            for event in 0..40 {
                now = match random(&mut seed) % 6 {
                    0 => now,
                    // Right as the wait ends.
                    1 => now.max(state.cooldown_until_ms),
                    2 => now + random(&mut seed) % (8 * HOUR),
                    3 => state.cooldown_until_ms + random(&mut seed) % (8 * HOUR),
                    // The clock is set back, or far ahead.
                    4 => now.saturating_sub(random(&mut seed) % (8 * HOUR)),
                    _ => now + random(&mut seed) % (10_000 * HOUR),
                };
                let retry_after = random(&mut seed)
                    .is_multiple_of(4)
                    .then(|| (random(&mut seed) % 5_000).to_string());
                let verdict = match random(&mut seed) % 10 {
                    0..=2 => Verdict::Success,
                    3..=5 => Verdict::RateLimited { retry_after },
                    6 => Verdict::HourLimited { retry_after },
                    7 => Verdict::BotCheck,
                    8 => Verdict::Failure,
                    _ => Verdict::Neutral,
                };
                let jitter = random(&mut seed) % 2_000_000;

                state.apply(&verdict, now, jitter);
                former.apply(&verdict, now, jitter);

                assert!(
                    state.cooldown_until_ms >= former.until_ms,
                    "sequence {sequence}, event {event}, {verdict:?}: {} < {}",
                    state.cooldown_until_ms,
                    former.until_ms
                );
                if random(&mut seed).is_multiple_of(8) {
                    state.resume();
                }
            }
        }
    }

    #[test]
    fn only_resume_ends_a_pause_and_it_keeps_the_cooldown() {
        let mut state = GateState::default();
        state.apply(&limited(Some("600")), NOW, 0);
        for _ in 0..3 {
            state.apply(&Verdict::Failure, NOW, 0);
        }
        state.apply(&Verdict::Success, NOW, 0);
        assert!(matches!(state.view(u64::MAX), GateView::Paused { .. }));
        state.rate_limits = 2;

        state.resume();

        assert_eq!(
            state,
            GateState {
                cooldown_until_ms: NOW + 600_000,
                rate_limits: 2,
                unanswered: 0,
                failures: 0,
                paused: None,
            }
        );
    }
}
