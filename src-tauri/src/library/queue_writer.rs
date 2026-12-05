//! Saved queue snapshots are written in order on a worker, never on playback.

use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::{Library, SavedQueue};

const PATIENCE: Duration = Duration::from_secs(2);

enum Job {
    Save(Option<SavedQueue>),
    Stop,
}

/// The saved queue's single background writer. Later snapshots cannot overtake
/// earlier ones, and `finish` waits for the final queued snapshot.
pub struct SavedQueueWriter {
    jobs: Mutex<Sender<Job>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl SavedQueueWriter {
    pub fn start(library: Arc<Library>) -> std::io::Result<Self> {
        let (jobs, queue) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("saved-queue-writer".to_owned())
            .spawn(move || {
                while let Ok(job) = queue.recv() {
                    match job {
                        Job::Save(Some(saved)) => {
                            if let Err(error) = library.save_queue(&saved) {
                                tracing::warn!("could not save the queue: {error}");
                            }
                        }
                        Job::Save(None) => {
                            if let Err(error) = library.clear_saved_queue() {
                                tracing::warn!("could not clear the saved queue: {error}");
                            }
                        }
                        Job::Stop => break,
                    }
                }
            })?;
        Ok(Self {
            jobs: Mutex::new(jobs),
            thread: Mutex::new(Some(thread)),
        })
    }

    /// Adds the latest snapshot to the write line. `None` clears an empty queue.
    pub fn save(&self, saved: Option<SavedQueue>) {
        let _ = self
            .jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(Job::Save(saved));
    }

    /// Writes what is in line, then stops the worker. Whether it ended in time.
    pub fn finish(&self) -> bool {
        let Some(thread) = self
            .thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        else {
            return true;
        };
        let _ = self
            .jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(Job::Stop);
        let started = Instant::now();
        while !thread.is_finished() {
            if started.elapsed() >= PATIENCE {
                return false;
            }
            thread::sleep(Duration::from_millis(5));
        }
        thread.join().is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::testing::{memory, song};

    #[test]
    fn shutdown_flushes_the_latest_saved_queue_before_stopping() {
        let (library, _) = memory();
        for n in 1..=3 {
            library.keep(&song(n)).unwrap();
        }
        let library = Arc::new(library);
        let writer = SavedQueueWriter::start(Arc::clone(&library)).unwrap();
        let saved = SavedQueue {
            history: vec![song(1).id],
            current: song(2).id,
            upcoming: vec![song(3).id],
            position_ms: 12_345,
        };

        writer.save(Some(saved.clone()));
        assert!(writer.finish());

        assert_eq!(library.saved_queue().unwrap(), Some(saved));
    }

    #[test]
    fn an_empty_queue_is_cleared_on_the_writer_thread() {
        let (library, _) = memory();
        library.keep(&song(1)).unwrap();
        let library = Arc::new(library);
        library
            .save_queue(&SavedQueue {
                history: vec![],
                current: song(1).id,
                upcoming: vec![],
                position_ms: 0,
            })
            .unwrap();
        let writer = SavedQueueWriter::start(Arc::clone(&library)).unwrap();

        writer.save(None);
        assert!(writer.finish());

        assert_eq!(library.saved_queue().unwrap(), None);
    }
}
