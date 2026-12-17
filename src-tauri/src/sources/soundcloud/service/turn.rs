//! The right to send as the signed-in user. A refresh token works once, so one
//! sequence of requests at a time may hold it.

use std::sync::Arc;

use tokio::sync::{Mutex, OwnedMutexGuard};

#[derive(Default)]
pub(super) struct Turns(Arc<Mutex<()>>);

impl Turns {
    pub(super) async fn take(&self) -> Turn {
        Turn(Some(Arc::clone(&self.0).lock_owned().await))
    }
}

/// Proof that the turn is held. Had only from [`Turns::take`].
pub(super) struct Turn(Option<OwnedMutexGuard<()>>);

impl Turn {
    /// Hands the turn to a task, which keeps it until it is done, also when
    /// whoever waits for it goes away. `None` once it was handed on and not
    /// given back.
    pub(super) fn lend(&mut self) -> Option<OwnedMutexGuard<()>> {
        self.0.take()
    }

    pub(super) fn give_back(&mut self, guard: OwnedMutexGuard<()>) {
        self.0 = Some(guard);
    }
}
