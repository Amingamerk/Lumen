//! What a 429 asks of a client that has no account gate: reading its
//! `Retry-After`, and holding requests back until the wait is over.

use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use crate::sync::lock;

/// The wait a `Retry-After` header asks for, from seconds or an HTTP date.
pub fn retry_after(value: &str) -> Option<Duration> {
    let value = value.trim();
    if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Some(Duration::from_secs(value.parse().unwrap_or(u64::MAX)));
    }
    let date = httpdate::parse_http_date(value).ok()?;
    Some(date.duration_since(SystemTime::now()).unwrap_or_default())
}

/// The shortest wait after a 429.
const LEAST_HOLD: Duration = Duration::from_secs(15 * 60);
/// The most of a `Retry-After` that is kept.
const MOST_HOLD: Duration = Duration::from_secs(24 * 60 * 60);

/// A wait a service asked for, kept in memory while the app is open. The
/// caller asks [`Hold::is_held`] right before it sends.
#[derive(Debug, Default)]
pub struct Hold {
    until: Mutex<Option<Instant>>,
}

impl Hold {
    /// Whether nothing may be sent at `now`.
    pub fn is_held(&self, now: Instant) -> bool {
        lock(&self.until).is_some_and(|until| now < until)
    }

    /// The service answered 429 at `now`: waits the longer of what it asks, up
    /// to a day, and 15 minutes. A wait already running is never cut short.
    pub fn limited(&self, retry_after: Option<Duration>, now: Instant) {
        let wait = retry_after.unwrap_or_default().clamp(LEAST_HOLD, MOST_HOLD);
        let mut until = lock(&self.until);
        // At most a day ahead, so this only fails at the end of the clock.
        *until = (*until).max(now.checked_add(wait));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: Duration = Duration::from_secs(60);
    const SECOND: Duration = Duration::from_secs(1);

    fn assert_held_for(hold: &Hold, from: Instant, wait: Duration) {
        assert!(hold.is_held(from + wait - SECOND), "ended before {wait:?}");
        assert!(!hold.is_held(from + wait), "still held after {wait:?}");
    }

    #[test]
    fn retry_after_reads_seconds_and_dates() {
        assert_eq!(retry_after("90"), Some(Duration::from_secs(90)));
        assert_eq!(retry_after(" 5 "), Some(Duration::from_secs(5)));
        // A date in the past asks for no wait.
        assert_eq!(
            retry_after("Wed, 21 Oct 2015 07:28:00 GMT"),
            Some(Duration::ZERO)
        );
        assert_eq!(retry_after("soon"), None);
        assert_eq!(retry_after("-3"), None);
        assert_eq!(retry_after(""), None);
    }

    #[test]
    fn nothing_is_held_before_a_429() {
        assert!(!Hold::default().is_held(Instant::now()));
    }

    #[test]
    fn a_429_holds_for_at_least_fifteen_minutes() {
        for asked in [None, Some(Duration::ZERO), Some(90 * SECOND)] {
            let (hold, now) = (Hold::default(), Instant::now());

            hold.limited(asked, now);

            assert!(hold.is_held(now));
            assert_held_for(&hold, now, 15 * MINUTE);
        }
    }

    #[test]
    fn a_longer_retry_after_is_kept_up_to_a_day() {
        let day = 24 * 60 * MINUTE;
        for (asked, wait) in [
            (60 * MINUTE, 60 * MINUTE),
            (2 * day, day),
            (Duration::from_secs(u64::MAX), day),
        ] {
            let (hold, now) = (Hold::default(), Instant::now());

            hold.limited(Some(asked), now);

            assert_held_for(&hold, now, wait);
        }
    }

    #[test]
    fn a_later_429_never_cuts_a_running_wait() {
        let (hold, now) = (Hold::default(), Instant::now());

        hold.limited(Some(60 * MINUTE), now);
        hold.limited(None, now + MINUTE);

        assert_held_for(&hold, now, 60 * MINUTE);
    }

    #[test]
    fn a_429_that_arrives_later_can_lengthen_the_wait() {
        let (hold, now) = (Hold::default(), Instant::now());

        hold.limited(None, now);
        hold.limited(None, now + MINUTE);

        assert_held_for(&hold, now + MINUTE, 15 * MINUTE);
    }
}
