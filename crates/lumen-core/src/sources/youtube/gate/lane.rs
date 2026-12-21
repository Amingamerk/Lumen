//! Which runs a gate takes first. A request the user waits for goes ahead of
//! queued background work, such as matching, an import, a refill or resolving
//! ahead. One run at a time and every block hold for both, and so does the
//! spacing, but for a yt-dlp run the user waits for: it may come early after a
//! background one, and background runs give the time back.
//!
//! A future is interactive unless it runs under a [`Lane`].

use std::future::Future;
use std::sync::Arc;

use tokio::sync::watch;

tokio::task_local! {
    static LANE: Lane;
}

/// The lane of one piece of background work, which can be moved up once the
/// user comes to wait for it.
#[derive(Debug, Clone)]
pub struct Lane(Arc<watch::Sender<bool>>);

impl Lane {
    pub fn background() -> Self {
        Self(Arc::new(watch::Sender::new(false)))
    }

    /// From now on the work goes with what the user waits for.
    pub fn promote(&self) {
        self.0
            .send_if_modified(|urgent| !std::mem::replace(urgent, true));
    }

    /// Every gate run `work` makes waits in this lane.
    pub fn hold<F: Future>(self, work: F) -> impl Future<Output = F::Output> {
        LANE.scope(self, work)
    }

    pub(super) fn urgent(&self) -> bool {
        *self.0.borrow()
    }

    /// Returns once promoted.
    pub(super) async fn promoted(&self) {
        // Fails only without a sender, which `self` holds.
        let _ = self.0.subscribe().wait_for(|urgent| *urgent).await;
    }
}

/// Runs `work` behind everything the user waits for.
pub fn in_background<F: Future>(work: F) -> impl Future<Output = F::Output> {
    Lane::background().hold(work)
}

/// The lane the caller runs under, if it is a background one.
pub(super) fn current() -> Option<Lane> {
    LANE.try_with(Clone::clone).ok()
}

/// `work` in the lane of the caller, for a task of its own, which would
/// otherwise be interactive.
pub fn inherit<F: Future>(work: F) -> impl Future<Output = F::Output> {
    let lane = current();
    async move {
        match lane {
            Some(lane) => lane.hold(work).await,
            None => work.await,
        }
    }
}
