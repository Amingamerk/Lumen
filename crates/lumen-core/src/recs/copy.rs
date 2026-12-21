//! The library as it was last read, shared by the Recommender and the pages, so
//! that one change of it is read once.

use std::sync::{Arc, Mutex};

use super::taste::{Snapshot, WEIGHTS};
use crate::library::{Library, LibraryError, Listening};
use crate::sync::lock;

/// The library at one moment, with the Snapshot built over it.
pub struct LibraryCopy {
    pub(super) listening: Listening,
    pub(super) snapshot: Snapshot,
    /// [`Library::listening_version`] before it was read.
    version: u64,
}

/// The latest copy of one library. Clones share it.
#[derive(Clone, Default)]
pub struct SharedCopy {
    /// Held only to take the copy or to put a new one in its place.
    held: Arc<Mutex<Option<Arc<LibraryCopy>>>>,
    /// Held over a read, so that whoever else asks takes what it read.
    reading: Arc<Mutex<()>>,
}

impl SharedCopy {
    /// The copy last read, however old. It never waits for the library.
    pub fn held(&self) -> Option<Arc<LibraryCopy>> {
        lock(&self.held).clone()
    }

    /// The library as it stands: the copy held, unless what it was read from
    /// has changed. A read takes the time of the whole library.
    pub fn current(&self, library: &Library) -> Result<Arc<LibraryCopy>, LibraryError> {
        let _reading = lock(&self.reading);
        // Taken before the read, so a write during it has it read again.
        let version = library.listening_version();
        if let Some(copy) = self.held().filter(|copy| copy.version == version) {
            return Ok(copy);
        }
        let listening = library.listening()?;
        let copy = Arc::new(LibraryCopy {
            snapshot: Snapshot::new(&WEIGHTS, &listening),
            listening,
            version,
        });
        let old = lock(&self.held).replace(Arc::clone(&copy));
        // Freed after unlocking, so a pick never waits for it.
        drop(old);
        Ok(copy)
    }
}

#[cfg(test)]
mod tests;
