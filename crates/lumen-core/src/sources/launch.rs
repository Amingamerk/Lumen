//! The wait after a start: for its first [`LAUNCH_WAIT`] Lumen starts nothing
//! by itself that asks a service for more than an update does, so the first
//! song the user starts has the services to itself. The wait belongs to the
//! launch, not to a job: what the user starts goes on at once.

use std::time::Duration;

use tokio::sync::watch;
use tokio::time::Instant;

/// How long after a start matching and an unfinished import are held back.
pub const LAUNCH_WAIT: Duration = Duration::from_secs(60);

/// The wait for work that may be asked for several times within it.
pub struct LaunchWait {
    /// None: there is nothing to wait for.
    until: Option<Instant>,
    ended: watch::Sender<bool>,
}

impl LaunchWait {
    /// No wait.
    pub fn none() -> Self {
        Self::until(None)
    }

    /// The wait that begins now: made once, as the app starts.
    pub fn starting() -> Self {
        Self::until(Some(Instant::now() + LAUNCH_WAIT))
    }

    fn until(until: Option<Instant>) -> Self {
        Self {
            until,
            ended: watch::Sender::new(false),
        }
    }

    /// Whether the work may start.
    pub fn is_over(&self) -> bool {
        *self.ended.borrow() || self.until.is_none_or(|until| until <= Instant::now())
    }

    /// Returns once the work may start.
    pub async fn passed(&self) {
        let Some(until) = self.until else {
            return;
        };
        let mut ended = self.ended.subscribe();
        tokio::select! {
            () = tokio::time::sleep_until(until) => {}
            // It cannot close: the sender is held here.
            _ = ended.wait_for(|ended| *ended) => {}
        }
    }

    /// The user asked for the work, so it waits no longer.
    pub fn end(&self) {
        self.ended.send_replace(true);
    }
}
