//! The play log's way into the library: a thread of its own does the writing,
//! so playback never waits for a database.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::{EndReason, HistoryChange, Library, LibraryError, PlayId, PlayLog};
use crate::catalog::Track;

/// How long [`HistoryWriter::finish`] waits for the writes in line.
const PATIENCE: Duration = Duration::from_secs(2);

enum Job {
    Begin {
        id: PlayId,
        track: Box<Track>,
        started_at_ms: u64,
    },
    End {
        id: PlayId,
        listened: Duration,
        reason: EndReason,
    },
    Length {
        track: Box<Track>,
        duration_ms: u32,
    },
    Stop,
}

pub struct HistoryWriter {
    next: AtomicU64,
    private_session: Arc<AtomicBool>,
    jobs: Mutex<Sender<Job>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl HistoryWriter {
    /// Starts the writer. `changed` hears of each play that starts, on the
    /// writer's thread.
    #[cfg(any(test, feature = "test-support"))]
    pub fn start(
        library: Arc<Library>,
        changed: impl Fn(HistoryChange) + Send + 'static,
    ) -> Result<Self, LibraryError> {
        Self::start_with_private_flag(library, Arc::new(AtomicBool::new(false)), changed)
    }

    /// Starts the writer, skipping play history writes whenever `private_session`
    /// is `true`.
    pub fn start_with_private_flag(
        library: Arc<Library>,
        private_session: Arc<AtomicBool>,
        changed: impl Fn(HistoryChange) + Send + 'static,
    ) -> Result<Self, LibraryError> {
        let next = AtomicU64::new(library.next_play_id()?);
        let (jobs, queue) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("history-writer".to_owned())
            .spawn(move || {
                while let Ok(job) = queue.recv() {
                    match job {
                        Job::Begin {
                            id,
                            track,
                            started_at_ms,
                        } => {
                            // A write that fails costs one history row, never playback.
                            match library.begin_play(id, &track, started_at_ms) {
                                Ok(change) => changed(change),
                                Err(error) => {
                                    tracing::warn!("could not write play {id}: {error}")
                                }
                            }
                        }
                        Job::End {
                            id,
                            listened,
                            reason,
                        } => {
                            if let Err(error) = library.end_play(id, listened, reason) {
                                tracing::warn!("could not close play {id}: {error}");
                            }
                        }
                        Job::Length { track, duration_ms } => {
                            if let Err(error) = library.save_length(&track, duration_ms) {
                                tracing::warn!("could not save a song's length: {error}");
                            }
                        }
                        Job::Stop => break,
                    }
                }
            })?;
        Ok(Self {
            next,
            private_session,
            jobs: Mutex::new(jobs),
            thread: Mutex::new(Some(thread)),
        })
    }

    fn send(&self, job: Job) {
        // The writer ended: the app is closing, and nobody is left to tell.
        let _ = self
            .jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(job);
    }

    /// Writes what is in line and stops. Whether the writer ended in time.
    pub fn finish(&self) -> bool {
        self.send(Job::Stop);
        let Some(thread) = self
            .thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        else {
            return true;
        };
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

impl PlayLog for HistoryWriter {
    fn started(&self, track: &Track, started_at_ms: u64) -> PlayId {
        if self.private_session.load(Ordering::SeqCst) {
            return 0;
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.send(Job::Begin {
            id,
            track: Box::new(track.clone()),
            started_at_ms,
        });
        id
    }

    fn ended(&self, play: PlayId, listened: Duration, reason: EndReason) {
        if play == 0 {
            return;
        }
        self.send(Job::End {
            id: play,
            listened,
            reason,
        });
    }

    fn measured(&self, track: &Track, duration_ms: u32) {
        // Also in a private session: it is no history, and a song not kept
        // gets no row.
        self.send(Job::Length {
            track: Box::new(track.clone()),
            duration_ms,
        });
    }
}

impl PlayLog for Arc<HistoryWriter> {
    fn started(&self, track: &Track, started_at_ms: u64) -> PlayId {
        HistoryWriter::started(self, track, started_at_ms)
    }

    fn ended(&self, play: PlayId, listened: Duration, reason: EndReason) {
        HistoryWriter::ended(self, play, listened, reason);
    }

    fn measured(&self, track: &Track, duration_ms: u32) {
        HistoryWriter::measured(self, track, duration_ms);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::library::testing::{START_MS, library_at, song};

    #[test]
    fn plays_reach_the_library_and_are_closed_when_the_writer_finishes() {
        let dir = tempfile::tempdir().unwrap();
        let (library, _) = library_at(&dir.path().join("lumen.db"));
        let library = Arc::new(library);
        let heard = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&heard);
        let writer = HistoryWriter::start(Arc::clone(&library), move |change| {
            sink.lock().unwrap().push(change);
        })
        .unwrap();

        let first = writer.started(&song(1), START_MS);
        writer.ended(first, Duration::from_secs(30), EndReason::Skipped);
        let second = writer.started(&song(2), START_MS + 31_000);
        writer.ended(second, Duration::from_secs(7), EndReason::Exit);
        assert!(writer.finish());

        assert_eq!((first, second), (1, 2));
        let plays = library.plays();
        assert_eq!(plays.len(), 2);
        assert_eq!(plays[0].listened_ms, 30_000);
        assert_eq!(plays[1].end_reason.as_deref(), Some("exit"));
        assert_eq!(
            *heard.lock().unwrap(),
            [
                HistoryChange { played_count: 1 },
                HistoryChange { played_count: 2 }
            ]
        );
    }

    #[test]
    fn ids_go_on_after_the_plays_of_an_earlier_run() {
        let dir = tempfile::tempdir().unwrap();
        let (library, _) = library_at(&dir.path().join("lumen.db"));
        library.begin_play(41, &song(1), START_MS).unwrap();
        let writer = HistoryWriter::start(Arc::new(library), |_| {}).unwrap();

        assert_eq!(writer.started(&song(2), START_MS), 42);
        assert!(writer.finish());
    }

    fn unmeasured(n: u128) -> Track {
        Track {
            duration_ms: 0,
            ..song(n)
        }
    }

    #[test]
    fn a_measured_length_fills_only_a_length_that_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let (library, _) = library_at(&dir.path().join("lumen.db"));
        let library = Arc::new(library);
        let writer = HistoryWriter::start(Arc::clone(&library), |_| {}).unwrap();
        // As the player holds it.
        let writer = Arc::new(writer);
        let log: Box<dyn PlayLog> = Box::new(Arc::clone(&writer));
        let known = song(2);

        log.started(&unmeasured(1), START_MS);
        log.measured(&unmeasured(1), 214_000);
        log.started(&known, START_MS);
        log.measured(&known, known.duration_ms + 5_000);
        // A second report changes nothing either.
        log.measured(&unmeasured(1), 100_000);
        assert!(writer.finish());

        let length = |track: &Track| library.track(track.id).unwrap().unwrap().duration_ms;
        assert_eq!(length(&unmeasured(1)), 214_000);
        assert_eq!(length(&known), known.duration_ms);
    }

    #[test]
    fn a_length_is_saved_for_the_song_its_source_is_kept_as() {
        let dir = tempfile::tempdir().unwrap();
        let (library, _) = library_at(&dir.path().join("lumen.db"));
        library.keep(&unmeasured(1)).unwrap();
        // A Search row of the same song has an id of its own.
        let seen_again = Track {
            id: song(9).id,
            ..unmeasured(1)
        };

        library.save_length(&seen_again, 214_000).unwrap();
        library.save_length(&unmeasured(3), 90_000).unwrap();

        let kept = library.track(song(1).id).unwrap().unwrap();
        assert_eq!(kept.duration_ms, 214_000);
        assert!(library.track(song(3).id).unwrap().is_none());
    }

    #[test]
    fn a_private_session_still_fills_the_length_of_a_kept_song() {
        let dir = tempfile::tempdir().unwrap();
        let (library, _) = library_at(&dir.path().join("lumen.db"));
        let library = Arc::new(library);
        library.keep(&unmeasured(1)).unwrap();
        let writer = HistoryWriter::start_with_private_flag(
            Arc::clone(&library),
            Arc::new(AtomicBool::new(true)),
            |_| {},
        )
        .unwrap();

        writer.measured(&unmeasured(1), 214_000);
        assert!(writer.finish());

        let kept = library.track(song(1).id).unwrap().unwrap();
        assert_eq!(kept.duration_ms, 214_000);
        assert!(library.plays().is_empty());
    }

    #[test]
    fn private_session_skips_new_plays_while_still_closing_earlier_ones() {
        let dir = tempfile::tempdir().unwrap();
        let (library, _) = library_at(&dir.path().join("lumen.db"));
        let library = Arc::new(library);
        let private = Arc::new(AtomicBool::new(false));
        let writer = HistoryWriter::start_with_private_flag(
            Arc::clone(&library),
            Arc::clone(&private),
            |_| {},
        )
        .unwrap();

        let first = writer.started(&song(1), START_MS);
        private.store(true, Ordering::SeqCst);
        // Play started before private session still closes cleanly.
        writer.ended(first, Duration::from_secs(20), EndReason::Finished);

        // Play started during private session is skipped entirely.
        let skipped = writer.started(&song(2), START_MS + 25_000);
        assert_eq!(skipped, 0);
        private.store(false, Ordering::SeqCst);
        writer.ended(skipped, Duration::from_secs(15), EndReason::Finished);

        // Play started after private session resumes normal logging.
        let third = writer.started(&song(3), START_MS + 45_000);
        writer.ended(third, Duration::from_secs(10), EndReason::Skipped);
        assert!(writer.finish());

        let plays = library.plays();
        assert_eq!(plays.len(), 2);
        assert_eq!(plays[0].track_id, song(1).id);
        assert_eq!(plays[0].listened_ms, 20_000);
        assert_eq!(plays[1].track_id, song(3).id);
        assert_eq!(plays[1].listened_ms, 10_000);
    }
}
