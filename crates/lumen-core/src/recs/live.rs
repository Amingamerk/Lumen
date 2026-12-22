//! The Recommender the app runs with. A thread of its own copies the library
//! into memory as it changes; a pick reads that copy and nothing else. The copy
//! is shared with the pages that read the whole library too.

use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use uuid::Uuid;

use super::copy::SharedCopy;
use super::taste::{PickContext, WEIGHTS};
use super::{Near, RECENT_HISTORY, Recommender};
use crate::library::{Library, LibraryError};

/// How long changes are gathered before the library is read again, so that
/// writes that come together, as at the end of one play and the start of the
/// next, are read once.
const GATHER: Duration = Duration::from_secs(1);
/// No two reads for a change are closer than this: a running matching or import
/// changes the library for hours. A skip or a like reaches the picks this late
/// at most, well before a pick made now gets to play.
const MIN_READ_INTERVAL: Duration = Duration::from_secs(10);
/// How long the first read waits, so that it does not slow the start. A change
/// ends the wait, and a page that asks first reads for both.
const FIRST_READ_DELAY: Duration = Duration::from_secs(2);

pub struct LibraryRecommender {
    /// For its clock, and for [`Self::refresh`]: a pick reads no row.
    library: Arc<Library>,
    copy: SharedCopy,
    failed: Mutex<HashSet<Uuid>>,
    /// The last songs that sounded, the latest last.
    heard: Mutex<Vec<Uuid>>,
}

impl LibraryRecommender {
    /// Picks nothing until the library has been read.
    pub fn new(library: Arc<Library>, copy: SharedCopy) -> Self {
        Self {
            library,
            copy,
            failed: Mutex::default(),
            heard: Mutex::default(),
        }
    }

    /// Reads the library again, now.
    #[cfg(any(test, feature = "test-support"))]
    pub fn refresh(&self) {
        read(&self.library, &self.copy);
    }

    /// Reads the library on a thread of its own, soon and after each change.
    pub fn start(library: Arc<Library>, copy: SharedCopy) -> Result<Self, LibraryError> {
        Self::start_every(library, copy, MIN_READ_INTERVAL)
    }

    fn start_every(
        library: Arc<Library>,
        copy: SharedCopy,
        interval: Duration,
    ) -> Result<Self, LibraryError> {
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
            .spawn(move || keep_up(&library, &copy, &changes, interval))?;
        Ok(recommender)
    }
}

/// Reads the library once, then after changes, until it is gone.
fn keep_up(library: &Weak<Library>, copy: &SharedCopy, changes: &Receiver<()>, interval: Duration) {
    // Ends early at a change, or when there is nothing left to read for.
    let _ = changes.recv_timeout(FIRST_READ_DELAY);
    keep_up_with(changes, GATHER, interval, || {
        let Some(library) = library.upgrade() else {
            return false;
        };
        read(&library, copy);
        true
    });
}

/// The changes [`keep_up_with`] waits for, and the clock it times them by.
trait Changes {
    fn now(&self) -> Instant;
    /// The next change, waiting `limit` at most.
    fn next(&self, limit: Duration) -> Result<(), RecvTimeoutError>;
}

impl Changes for Receiver<()> {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn next(&self, limit: Duration) -> Result<(), RecvTimeoutError> {
        self.recv_timeout(limit)
    }
}

/// Reads once, then after changes: what comes together is read once, and no two
/// reads for a change are closer than the minimum interval.
fn keep_up_with(
    changes: &impl Changes,
    gather: Duration,
    minimum_interval: Duration,
    mut refresh: impl FnMut() -> bool,
) {
    if !refresh() {
        return;
    }
    let mut last_read = changes.now();
    while changes.next(Duration::MAX).is_ok() {
        let due = (last_read + minimum_interval).max(changes.now() + gather);
        let mut open = true;
        // By the clock, so that changes that never pause cannot put it off.
        while open && changes.now() < due {
            let left = due.saturating_duration_since(changes.now());
            open = changes.next(left) != Err(RecvTimeoutError::Disconnected);
        }
        // Taken before the read: a change told from here on is read again.
        while changes.next(Duration::ZERO).is_ok() {}
        if !refresh() || !open {
            return;
        }
        last_read = changes.now();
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
        let heard = self
            .heard
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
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
                heard: &heard,
                near,
            },
        )
    }

    fn heard(&self, id: Uuid) {
        let mut heard = self.heard.lock().unwrap_or_else(PoisonError::into_inner);
        heard.retain(|&has| has != id);
        heard.push(id);
        if heard.len() > RECENT_HISTORY {
            heard.remove(0);
        }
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
