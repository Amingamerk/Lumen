//! The Recommender the app runs with. A thread of its own copies the library
//! into memory as it changes; a pick reads that copy and nothing else.

use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::thread;
use std::time::Duration;

use uuid::Uuid;

use super::Recommender;
use super::taste::{Snapshot, WEIGHTS};
use crate::library::{Library, LibraryError};

/// How long changes are gathered before the library is read again, so that a
/// running import or matching does not have it read for every row.
const GATHER: Duration = Duration::from_secs(1);

/// The latest copy. Held only to take it or to put a new one in its place.
type Latest = Arc<Mutex<Arc<Snapshot>>>;

pub struct LibraryRecommender {
    /// For its clock, and for [`Self::refresh`]: a pick reads no row.
    library: Arc<Library>,
    latest: Latest,
}

impl LibraryRecommender {
    /// Picks nothing until the library has been read.
    pub fn new(library: Arc<Library>) -> Self {
        Self {
            library,
            latest: Latest::default(),
        }
    }

    /// Reads the library again, now.
    #[cfg(test)]
    pub fn refresh(&self) {
        read(&self.library, &self.latest);
    }

    /// Reads the library on a thread of its own, now and after each change.
    pub fn start(library: Arc<Library>) -> Result<Self, LibraryError> {
        let recommender = Self::new(library);
        // One waiting word is enough: the read that follows sees every change.
        let (changed, changes) = mpsc::sync_channel(1);
        let _ = changed.try_send(());
        recommender.library.on_listening_change(move || {
            let _ = changed.try_send(());
        })?;
        let library = Arc::downgrade(&recommender.library);
        let latest = Arc::clone(&recommender.latest);
        thread::Builder::new()
            .name("recommender".to_owned())
            .spawn(move || keep_up(&library, &latest, &changes))?;
        Ok(recommender)
    }
}

/// Reads the library once, then after changes, until it is gone.
fn keep_up(library: &Weak<Library>, latest: &Latest, changes: &Receiver<()>) {
    let mut first = true;
    // It ends with the library, which holds the sending side.
    while changes.recv().is_ok() {
        if !first {
            thread::sleep(GATHER);
        }
        first = false;
        // What was said while waiting is covered by this read.
        let _ = changes.try_recv();
        let Some(library) = library.upgrade() else {
            return;
        };
        read(&library, latest);
    }
}

/// Puts a new copy in place. A library that cannot be read leaves the last one.
fn read(library: &Library, latest: &Latest) {
    match library.listening() {
        Ok(listening) => {
            let snapshot = Arc::new(Snapshot::new(&WEIGHTS, &listening));
            let mut held = latest.lock().unwrap_or_else(PoisonError::into_inner);
            let old = std::mem::replace(&mut *held, snapshot);
            drop(held);
            // Freed after unlocking, so a pick never waits for it.
            drop(old);
        }
        Err(error) => eprintln!("lumen: autoplay could not read the library: {error}"),
    }
}

impl Recommender for LibraryRecommender {
    fn recommend(&self, history: &[Uuid], current: Uuid, upcoming: &[Uuid]) -> Option<Uuid> {
        let latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        let snapshot = Arc::clone(&latest);
        drop(latest);
        snapshot.pick(&WEIGHTS, self.library.now_ms(), history, current, upcoming)
    }
}

#[cfg(test)]
mod tests;
