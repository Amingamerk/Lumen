//! The Recommender the app runs with. A thread of its own copies the library
//! into memory as it changes; a pick reads that copy and nothing else. The copy
//! is shared with the pages that read the whole library too.

use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use uuid::Uuid;

use super::copy::SharedCopy;
use super::taste::{PickContext, WEIGHTS};
use super::{Near, Recommender};
use crate::library::{Library, LibraryError};

/// How long changes are gathered before the library is read again, so that a
/// running import or matching does not have it read for every row.
const GATHER: Duration = Duration::from_secs(1);
/// The fastest sustained import or matching can make a new copy useful.
const MIN_READ_INTERVAL: Duration = Duration::from_secs(10);
/// How long the first read waits, so that it does not slow the start. A change
/// ends the wait, and a page that asks first reads for both.
const FIRST_READ_DELAY: Duration = Duration::from_secs(2);

pub struct LibraryRecommender {
    /// For its clock, and for [`Self::refresh`]: a pick reads no row.
    library: Arc<Library>,
    copy: SharedCopy,
    failed: Mutex<HashSet<Uuid>>,
}

impl LibraryRecommender {
    /// Picks nothing until the library has been read.
    pub fn new(library: Arc<Library>, copy: SharedCopy) -> Self {
        Self {
            library,
            copy,
            failed: Mutex::default(),
        }
    }

    /// Reads the library again, now.
    #[cfg(any(test, feature = "test-support"))]
    pub fn refresh(&self) {
        read(&self.library, &self.copy);
    }

    /// Reads the library on a thread of its own, soon and after each change.
    pub fn start(library: Arc<Library>, copy: SharedCopy) -> Result<Self, LibraryError> {
        let recommender = Self::new(library, copy);
        // One waiting word is enough: a read sees every change so far.
        let (changed, changes) = mpsc::sync_channel(1);
        recommender.library.on_listening_change(move || {
            let _ = changed.try_send(());
        });
        let library = Arc::downgrade(&recommender.library);
        let copy = recommender.copy.clone();
        thread::Builder::new()
            .name("recommender".to_owned())
            .spawn(move || keep_up(&library, &copy, &changes))?;
        Ok(recommender)
    }
}

/// Reads the library once, then after changes, until it is gone.
fn keep_up(library: &Weak<Library>, copy: &SharedCopy, changes: &Receiver<()>) {
    // Ends early at a change, or when there is nothing left to read for.
    let _ = changes.recv_timeout(FIRST_READ_DELAY);
    keep_up_with(changes, GATHER, MIN_READ_INTERVAL, || {
        let Some(library) = library.upgrade() else {
            return false;
        };
        read(&library, copy);
        true
    });
}

/// Debounces an isolated change, and caps reads during a sustained burst.
fn keep_up_with(
    changes: &Receiver<()>,
    gather: Duration,
    minimum_interval: Duration,
    mut refresh: impl FnMut() -> bool,
) {
    if !refresh() {
        return;
    }
    let mut last_read = Instant::now();
    loop {
        if changes.recv().is_err() {
            return;
        }
        let mut last_change = Instant::now();
        let mut repeated = false;
        loop {
            let now = Instant::now();
            let quiet = gather.saturating_sub(now.duration_since(last_change));
            let interval = minimum_interval.saturating_sub(now.duration_since(last_read));
            let wait = if repeated { quiet.min(interval) } else { quiet };
            let disconnected = match changes.recv_timeout(wait) {
                Ok(()) => {
                    repeated = true;
                    last_change = Instant::now();
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => false,
                Err(mpsc::RecvTimeoutError::Disconnected) => true,
            };
            while changes.try_recv().is_ok() {}
            if !refresh() {
                return;
            }
            last_read = Instant::now();
            if disconnected {
                return;
            }
            break;
        }
    }
}

/// Brings the copy up to date. A library that cannot be read leaves the last
/// one.
fn read(library: &Library, copy: &SharedCopy) {
    if let Err(error) = copy.current(library) {
        tracing::warn!("autoplay could not read the library: {error}");
    }
}

impl Recommender for LibraryRecommender {
    fn recommend(&self, history: &[Uuid], current: Uuid, upcoming: &[Uuid]) -> Option<Uuid> {
        self.recommend_with_tail(history, history, current, upcoming, Near::default())
    }

    fn recommend_with_tail(
        &self,
        recently_played: &[Uuid],
        tail: &[Uuid],
        current: Uuid,
        upcoming: &[Uuid],
        near: Near<'_>,
    ) -> Option<Uuid> {
        let copy = self.copy.held()?;
        let failed: Vec<Uuid> = self
            .failed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .copied()
            .collect();
        let mut recent = recently_played.to_vec();
        recent.extend(failed.iter().copied());
        copy.snapshot.pick_with_tail(
            &WEIGHTS,
            self.library.now_ms(),
            PickContext {
                recently_played: &recent,
                tail,
                current,
                upcoming,
                failed: &failed,
                near,
            },
        )
    }

    fn failed_pick(&self, id: Uuid) {
        self.failed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id);
    }
}

#[cfg(test)]
mod tests;
