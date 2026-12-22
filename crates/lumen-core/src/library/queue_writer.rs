//! Saved queue snapshots are written in order on a worker, never on playback.

use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::{Library, LibraryError, SavedQueue};
use crate::catalog::Track;

const PATIENCE: Duration = Duration::from_secs(2);

/// The saved queue as the player hands it over.
#[derive(Debug, Clone)]
pub struct QueueSnapshot {
    pub queue: SavedQueue,
    /// The current song, when it plays by itself: it is kept first, and the
    /// queue names it by the id the library holds it under.
    pub alone: Option<Track>,
}

impl From<SavedQueue> for QueueSnapshot {
    fn from(queue: SavedQueue) -> Self {
        Self { queue, alone: None }
    }
}

enum Job {
    Save(Option<Box<QueueSnapshot>>),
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
                let mut on_disk = OnDisk::default();
                while let Ok(job) = queue.recv() {
                    match job {
                        Job::Save(saved) => {
                            if let Err(error) = on_disk.write(&library, saved.map(|s| *s)) {
                                tracing::warn!("could not save the queue: {error}");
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
    pub fn save(&self, saved: Option<QueueSnapshot>) {
        let _ = self
            .jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(Job::Save(saved.map(Box::new)));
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

/// The queue the worker last wrote whole, as it was handed over, or nothing
/// when that is not known: at the start, once cleared, after a failed write.
#[derive(Default)]
struct OnDisk(Option<QueueSnapshot>);

impl OnDisk {
    /// Writes `saved`: its position alone while its songs are the ones on disk,
    /// else all of it.
    fn write(
        &mut self,
        library: &Library,
        saved: Option<QueueSnapshot>,
    ) -> Result<(), LibraryError> {
        let Some(mut saved) = saved else {
            self.0 = None;
            return library.clear_saved_queue();
        };
        if self
            .0
            .as_ref()
            .is_some_and(|held| held.alone == saved.alone && held.queue.same_rows(&saved.queue))
        {
            return library.save_queue_position(saved.queue.position_ms);
        }
        self.0 = None;
        let given = saved.queue.current.track;
        if let Some(track) = &saved.alone {
            saved.queue.current.track = library.keep(track)?;
        }
        library.save_queue(&saved.queue)?;
        saved.queue.current.track = given;
        self.0 = Some(saved);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use rusqlite::Connection;
    use uuid::Uuid;

    use super::*;
    use crate::library::testing::{library_at, memory, song};

    #[test]
    fn shutdown_flushes_the_latest_saved_queue_before_stopping() {
        let (library, _) = memory();
        for n in 1..=3 {
            library.keep(&song(n)).unwrap();
        }
        let library = Arc::new(library);
        let writer = SavedQueueWriter::start(Arc::clone(&library)).unwrap();
        let saved = SavedQueue {
            history: vec![song(1).id.into()],
            current: song(2).id.into(),
            upcoming: vec![song(3).id.into()],
            position_ms: 12_345,
        };

        writer.save(Some(saved.clone().into()));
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
                current: song(1).id.into(),
                upcoming: vec![],
                position_ms: 0,
            })
            .unwrap();
        let writer = SavedQueueWriter::start(Arc::clone(&library)).unwrap();

        writer.save(None);
        assert!(writer.finish());

        assert_eq!(library.saved_queue().unwrap(), None);
    }

    #[test]
    fn a_song_playing_by_itself_is_saved_under_the_id_the_library_holds() {
        let (library, _) = memory();
        let new = song(1);
        let held = song(2);
        library.keep(&held).unwrap();
        let mut seen_again = held.clone();
        seen_again.id = song(3).id;
        let library = Arc::new(library);

        for (track, expected) in [(new.clone(), new.id), (seen_again, held.id)] {
            let writer = SavedQueueWriter::start(Arc::clone(&library)).unwrap();
            let queue = SavedQueue {
                history: vec![],
                current: track.id.into(),
                upcoming: vec![],
                position_ms: 7_000,
            };
            writer.save(Some(QueueSnapshot {
                queue,
                alone: Some(track),
            }));
            assert!(writer.finish());

            assert_eq!(
                library.saved_queue().unwrap().unwrap().current.track,
                expected
            );
        }
    }

    /// A library in a file that keeps songs 1 to 4 and counts the queue rows
    /// written to it, and a second connection to it.
    fn counted(dir: &Path) -> (Arc<Library>, Connection) {
        let path = dir.join("lumen.db");
        let (library, _) = library_at(&path);
        for n in 1..=4 {
            library.keep(&song(n)).unwrap();
        }
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE row_writes (kind TEXT);
             CREATE TRIGGER row_in AFTER INSERT ON saved_queue
             BEGIN INSERT INTO row_writes VALUES ('in'); END;
             CREATE TRIGGER row_up AFTER UPDATE ON saved_queue
             BEGIN INSERT INTO row_writes VALUES ('up'); END;
             CREATE TRIGGER row_out AFTER DELETE ON saved_queue
             BEGIN INSERT INTO row_writes VALUES ('out'); END;",
        )
        .unwrap();
        (Arc::new(library), conn)
    }

    /// The queue rows written since this was last asked.
    fn rows_written(conn: &Connection) -> usize {
        conn.execute("DELETE FROM row_writes", []).unwrap()
    }

    fn queue(history: &[u128], current: u128, upcoming: &[u128], position_ms: u64) -> SavedQueue {
        let entry = |n: &u128| song(*n).id.into();
        SavedQueue {
            history: history.iter().map(entry).collect(),
            current: entry(&current),
            upcoming: upcoming.iter().map(entry).collect(),
            position_ms,
        }
    }

    /// Writes as the worker does, but here and now.
    fn written(on_disk: &mut OnDisk, library: &Library, snapshot: Option<QueueSnapshot>) {
        // A write that fails is for the next one to make good.
        let _ = on_disk.write(library, snapshot);
    }

    #[test]
    fn a_save_of_the_same_queue_writes_only_the_position() {
        let dir = tempfile::tempdir().unwrap();
        let (library, conn) = counted(dir.path());
        let mut disk = OnDisk::default();
        written(
            &mut disk,
            &library,
            Some(queue(&[1], 2, &[3], 1_000).into()),
        );
        assert_eq!(rows_written(&conn), 3);

        written(
            &mut disk,
            &library,
            Some(queue(&[1], 2, &[3], 21_000).into()),
        );

        assert_eq!(rows_written(&conn), 0);
        assert_eq!(
            library.saved_queue().unwrap(),
            Some(queue(&[1], 2, &[3], 21_000))
        );
    }

    #[test]
    fn a_changed_queue_is_written_whole() {
        let dir = tempfile::tempdir().unwrap();
        let (library, conn) = counted(dir.path());
        let mut disk = OnDisk::default();
        written(
            &mut disk,
            &library,
            Some(queue(&[1], 2, &[3, 4], 1_000).into()),
        );
        let mut picked = queue(&[1, 2], 3, &[4], 4_000);
        picked.upcoming[0].autoplay = true;
        let changes = [
            // Another order of what waits, as shuffle makes.
            queue(&[1], 2, &[4, 3], 2_000),
            // The same songs in the same order, on the next one.
            queue(&[1, 2], 4, &[3], 3_000),
            queue(&[1, 2], 3, &[4], 3_500),
            // Only who picked a song.
            picked,
            // An entry fewer.
            queue(&[1, 2], 3, &[], 5_000),
        ];

        for changed in changes {
            rows_written(&conn);
            written(&mut disk, &library, Some(changed.clone().into()));

            assert!(rows_written(&conn) > 0, "{changed:?}");
            assert_eq!(library.saved_queue().unwrap(), Some(changed));
        }
    }

    #[test]
    fn after_a_failed_write_the_queue_is_written_whole() {
        let dir = tempfile::tempdir().unwrap();
        let (library, conn) = counted(dir.path());
        let mut disk = OnDisk::default();
        written(&mut disk, &library, Some(queue(&[], 1, &[], 1_000).into()));
        conn.execute_batch(
            "CREATE TRIGGER full BEFORE INSERT ON saved_queue
             BEGIN SELECT RAISE(ABORT, 'full'); END;",
        )
        .unwrap();
        written(&mut disk, &library, Some(queue(&[1], 2, &[], 0).into()));
        conn.execute_batch("DROP TRIGGER full;").unwrap();

        written(
            &mut disk,
            &library,
            Some(queue(&[1], 2, &[], 20_000).into()),
        );

        assert_eq!(
            library.saved_queue().unwrap(),
            Some(queue(&[1], 2, &[], 20_000))
        );
    }

    #[test]
    fn a_queue_saved_again_after_it_was_emptied_is_written_whole() {
        let dir = tempfile::tempdir().unwrap();
        let (library, conn) = counted(dir.path());
        let mut disk = OnDisk::default();
        written(
            &mut disk,
            &library,
            Some(queue(&[1], 2, &[3], 1_000).into()),
        );
        written(&mut disk, &library, None);
        rows_written(&conn);

        written(
            &mut disk,
            &library,
            Some(queue(&[1], 2, &[3], 2_000).into()),
        );

        assert_eq!(rows_written(&conn), 3);
        assert_eq!(
            library.saved_queue().unwrap(),
            Some(queue(&[1], 2, &[3], 2_000))
        );
    }

    #[test]
    fn a_song_playing_by_itself_moves_on_by_its_position_alone() {
        let dir = tempfile::tempdir().unwrap();
        let (library, conn) = counted(dir.path());
        let mut disk = OnDisk::default();
        // The player's id for the song is not the one the library holds.
        let mut seen_again = song(2);
        seen_again.id = Uuid::from_u128(9);
        let alone = |track: &Track, position_ms| {
            let mut queue = queue(&[], 9, &[], position_ms);
            queue.current = track.id.into();
            Some(QueueSnapshot {
                queue,
                alone: Some(track.clone()),
            })
        };
        written(&mut disk, &library, alone(&seen_again, 1_000));
        rows_written(&conn);

        written(&mut disk, &library, alone(&seen_again, 21_000));

        assert_eq!(rows_written(&conn), 0);
        assert_eq!(
            library.saved_queue().unwrap(),
            Some(queue(&[], 2, &[], 21_000))
        );

        // What is learned of the song since is still kept.
        seen_again.album = Some("Learned late".to_owned());
        written(&mut disk, &library, alone(&seen_again, 41_000));

        let album: String = conn
            .query_row(
                "SELECT album FROM tracks WHERE id = ?1",
                [song(2).id.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(album, "Learned late");
    }

    #[test]
    fn the_worker_remembers_what_it_wrote_between_saves() {
        let dir = tempfile::tempdir().unwrap();
        let (library, conn) = counted(dir.path());
        let writer = SavedQueueWriter::start(Arc::clone(&library)).unwrap();

        writer.save(Some(queue(&[1], 2, &[3], 1_000).into()));
        writer.save(Some(queue(&[1], 2, &[3], 21_000).into()));
        assert!(writer.finish());

        assert_eq!(rows_written(&conn), 3);
        assert_eq!(
            library.saved_queue().unwrap(),
            Some(queue(&[1], 2, &[3], 21_000))
        );
    }
}
