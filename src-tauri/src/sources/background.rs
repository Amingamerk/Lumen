//! The quiet update of the library: what runs now and then without the user,
//! one service at a time. It only asks a service for what an update asks, and
//! never anything that needs the user (a login window).

use std::future::Future;
use std::time::Duration;

/// A service whose library part can be brought up to date without the user.
pub trait Quiet {
    /// Whether an update may start now with nothing asked of the user: something
    /// is imported, nothing runs, and a sign-in that works is not cooling down,
    /// paused or expired.
    fn ready(&self) -> bool;

    /// Brings the library in step with the service, as the user's own update
    /// does. How it ended is shown as the service's import state.
    fn update(&self) -> impl Future<Output = ()> + Send;
}

/// One round over the services: each is given its turn after the one before it
/// has ended, with a pause between two that ran, so that no two are asked at once.
pub struct Round<E> {
    enabled: E,
    spacing: Duration,
    ran: bool,
}

impl<E: Fn() -> bool> Round<E> {
    /// A round that goes on only while `enabled` says yes.
    pub fn new(enabled: E, spacing: Duration) -> Self {
        Self {
            enabled,
            spacing,
            ran: false,
        }
    }

    /// Updates `service` if the switch is on and it is ready, after the pause
    /// that follows a service which ran. Says whether it did.
    pub async fn update(&mut self, service: &impl Quiet) -> bool {
        if !self.go(service) {
            return false;
        }
        if self.ran {
            tokio::time::sleep(self.spacing).await;
            // Things change in a pause: the user may have turned it off, or
            // started an update of their own.
            if !self.go(service) {
                return false;
            }
        }
        service.update().await;
        self.ran = true;
        true
    }

    fn go(&self, service: &impl Quiet) -> bool {
        (self.enabled)() && service.ready()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    /// A service that notes when it ran, and may change the world while it does.
    struct Fake<'a> {
        name: &'static str,
        ready: AtomicBool,
        log: &'a Mutex<Vec<&'static str>>,
        during: Box<dyn Fn() + Send + Sync + 'a>,
    }

    impl<'a> Fake<'a> {
        fn new(name: &'static str, log: &'a Mutex<Vec<&'static str>>) -> Self {
            Self {
                name,
                ready: AtomicBool::new(true),
                log,
                during: Box::new(|| {}),
            }
        }
    }

    impl Quiet for Fake<'_> {
        fn ready(&self) -> bool {
            self.ready.load(Ordering::SeqCst)
        }

        fn update(&self) -> impl Future<Output = ()> + Send {
            self.log.lock().unwrap().push(self.name);
            (self.during)();
            async {}
        }
    }

    #[tokio::test]
    async fn services_are_updated_one_after_the_other_in_order() {
        let log = Mutex::new(Vec::new());
        let (a, b, c) = (
            Fake::new("a", &log),
            Fake::new("b", &log),
            Fake::new("c", &log),
        );
        let mut round = Round::new(|| true, Duration::ZERO);

        assert!(round.update(&a).await);
        assert!(round.update(&b).await);
        assert!(round.update(&c).await);

        assert_eq!(*log.lock().unwrap(), ["a", "b", "c"]);
    }

    #[tokio::test]
    async fn a_service_that_is_not_ready_is_skipped_and_the_others_go_on() {
        let log = Mutex::new(Vec::new());
        let (a, b, c) = (
            Fake::new("a", &log),
            Fake::new("b", &log),
            Fake::new("c", &log),
        );
        b.ready.store(false, Ordering::SeqCst);
        let mut round = Round::new(|| true, Duration::ZERO);

        assert!(round.update(&a).await);
        assert!(!round.update(&b).await);
        assert!(round.update(&c).await);

        assert_eq!(*log.lock().unwrap(), ["a", "c"]);
    }

    #[tokio::test]
    async fn nothing_runs_while_the_switch_is_off() {
        let log = Mutex::new(Vec::new());
        let a = Fake::new("a", &log);
        let mut round = Round::new(|| false, Duration::ZERO);

        assert!(!round.update(&a).await);

        assert!(log.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn turning_the_switch_off_in_the_middle_ends_the_round() {
        let log = Mutex::new(Vec::new());
        let on = AtomicBool::new(true);
        let mut a = Fake::new("a", &log);
        a.during = Box::new(|| on.store(false, Ordering::SeqCst));
        let b = Fake::new("b", &log);
        let mut round = Round::new(
            || on.load(std::sync::atomic::Ordering::SeqCst),
            Duration::ZERO,
        );

        assert!(round.update(&a).await);
        assert!(!round.update(&b).await);

        assert_eq!(*log.lock().unwrap(), ["a"]);
    }

    #[tokio::test]
    async fn a_pause_separates_two_services_that_ran_and_is_not_kept_for_one_that_did_not() {
        let log = Mutex::new(Vec::new());
        let (a, b, c) = (
            Fake::new("a", &log),
            Fake::new("b", &log),
            Fake::new("c", &log),
        );
        let spacing = Duration::from_millis(60);
        let mut round = Round::new(|| true, spacing);

        let started = std::time::Instant::now();
        assert!(round.update(&a).await);
        assert!(started.elapsed() < spacing);
        b.ready.store(false, Ordering::SeqCst);
        assert!(!round.update(&b).await);
        assert!(started.elapsed() < spacing);
        assert!(round.update(&c).await);
        assert!(started.elapsed() >= spacing);
    }
}
