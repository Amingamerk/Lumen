//! The SQLite library: Tracks Lumen has met, liked songs and play history. It
//! stays on this machine and holds no secrets, only what a row shows.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::{Mutex, MutexGuard, PoisonError};

use rusqlite::Connection;
use uuid::Uuid;

use crate::catalog::Track;
use crate::sources::youtube::GateClock;

mod artists;
mod backup;
mod clean;
mod find;
mod history;
mod home;
#[cfg(test)]
mod index_tests;
mod likes;
mod listening;
mod lyrics;
mod match_queue;
mod matches;
mod panels;
mod playlists;
mod queue_writer;
mod radio;
mod review;
mod saved_queue;
mod schema;
mod settings;
mod soundcloud;
mod spotify;
mod spotify_gate;
mod stats;
mod streams;
mod tracks;
mod unlikes;
mod update;
mod writer;
mod youtube;

pub use artists::LibraryArtist;
pub use backup::{BackupError, Backups};
pub use history::{EndReason, HistoryChange, NoLog, PlayId, PlayLog};
pub use home::{HOME_CARDS, HOME_SONGS, HomeView};
pub use likes::LikeChange;
pub use listening::{LibrarySong, Listening, Play};
pub use lyrics::{CachedLyrics, CachedLyricsStatus};
pub use match_queue::{MatchQueue, WaitingCursor};
pub use matches::{Match, MatchScores, SpotifyMeta, Waiting};
pub use panels::PanelWidths;
pub use playlists::{IgnoredPlaylist, PlaylistSummary};
pub use queue_writer::{QueueSnapshot, SavedQueueWriter};
pub use review::ReviewLimits;
pub use saved_queue::{SavedEntry, SavedQueue};
pub use soundcloud::{
    QueuedSoundcloudPlaylist, SoundcloudImport, SoundcloudPlaylist, SoundcloudSong,
};
pub use spotify::{QueuedPlaylist, SpotifyImport, SpotifyPlaylist};
pub use stats::{ListeningStats, StatsRange};
pub use streams::StoredStream;
pub use tracks::Owner;
pub use update::{ImportedPlaylist, Listable, Listed, PlaylistContent};
pub use writer::HistoryWriter;
pub use youtube::{YoutubeEntry, YoutubeImport, YoutubePlaylist};

/// Why the library could not be used.
#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    /// Opening it as an older Lumen would change a file a newer Lumen made.
    #[error(
        "the library was made by a newer Lumen (schema {found}, this Lumen reads up to {supported}); it was left as it is"
    )]
    Newer { found: i64, supported: i64 },
    #[error("the library file is damaged; it was left as it is ({0})")]
    Corrupt(String),
    #[error("the library failed: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("the library folder could not be made: {0}")]
    Folder(#[from] std::io::Error),
    #[error("a playlist needs a name")]
    BlankName,
    #[error("there is nothing in the queue to save")]
    NothingToSave,
    #[error("that song is not one imported from Spotify with a match to change")]
    NotImported,
    #[error("there is no playlist with the id “{id}”")]
    NoPlaylist { id: String },
    #[error("the playlist is gone, so the song cannot be put back")]
    UndoNoPlaylist,
    #[error("the song is no longer in the library, so it cannot be put back")]
    UndoNoSong,
}

/// The time rows are stamped with. A seam so tests move it by hand.
pub trait WallClock: Send + Sync {
    /// Unix milliseconds.
    fn wall_ms(&self) -> u64;
}

impl<C: GateClock> WallClock for C {
    fn wall_ms(&self) -> u64 {
        GateClock::wall_ms(self)
    }
}

/// SQLite integers are signed; nothing stored here comes near the limit.
fn sql_int(n: impl TryInto<i64>) -> i64 {
    n.try_into().unwrap_or(i64::MAX)
}

/// A file that is not a database, or is broken, is damaged rather than a
/// failure of this call.
fn damaged(error: rusqlite::Error) -> LibraryError {
    use rusqlite::ErrorCode::{DatabaseCorrupt, NotADatabase};
    match error.sqlite_error_code() {
        Some(NotADatabase | DatabaseCorrupt) => LibraryError::Corrupt(error.to_string()),
        _ => LibraryError::Database(error),
    }
}

/// A library just opened, and what went wrong with its copy before a migration.
pub struct Opened {
    pub library: Library,
    /// Why the copy made before a schema step failed, if it did.
    pub backup_problem: Option<String>,
}

/// The library over one SQLite file.
pub struct Library {
    /// The file, for reads that must not keep the connection busy.
    path: PathBuf,
    conn: Mutex<Connection>,
    clock: Box<dyn WallClock>,
    /// The writes of what [`Library::listening`] reads.
    changes: listening::Changes,
    /// Whether this open read the whole file to check it.
    #[cfg(any(test, feature = "test-support"))]
    checked: bool,
    /// The search view whose offers of Matches are the ones held.
    offered_at: AtomicU64,
    /// The latest entry taken out of a playlist, for as long as this run.
    removals: Mutex<playlists::Removals>,
    /// The latest unlike, for as long as this run.
    unlikes: Mutex<unlikes::Unlikes>,
    /// How often matching's questions about the whole library were asked.
    #[cfg(any(test, feature = "test-support"))]
    scans: std::sync::atomic::AtomicUsize,
}

impl Library {
    /// Opens the file, making it if there is none, and brings it to the current
    /// schema. A newer or damaged file is reported and never changed.
    pub fn open(path: &Path, clock: impl WallClock + 'static) -> Result<Self, LibraryError> {
        Self::open_inner(path, clock, None).map(|opened| opened.library)
    }

    /// Like [`Library::open`], but a file that needs a schema step is copied to
    /// `backups` first. A copy that fails is reported in the result and never
    /// stops the open.
    pub fn open_backed_up(
        path: &Path,
        clock: impl WallClock + 'static,
        backups: &Backups,
    ) -> Result<Opened, LibraryError> {
        Self::open_inner(path, clock, Some(backups))
    }

    fn open_inner(
        path: &Path,
        clock: impl WallClock + 'static,
        backups: Option<&Backups>,
    ) -> Result<Opened, LibraryError> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        // Before the file is opened, as reading it can make its log.
        let closed_well = clean::take(path);
        let mut conn = Connection::open(path).map_err(damaged)?;
        // Reading first: a file that is not a database says so here, before
        // any setting below would write to it.
        let found: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(damaged)?;
        if found > schema::CURRENT {
            return Err(LibraryError::Newer {
                found,
                supported: schema::CURRENT,
            });
        }
        // The check reads the whole file, which holds up the window: it is
        // left out after a clean close, unless the schema is to change.
        let checked = !closed_well || found < schema::CURRENT;
        if checked {
            let check: String = conn
                .query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
                .map_err(damaged)?;
            if check != "ok" {
                return Err(LibraryError::Corrupt(check));
            }
        }
        conn.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;",
        )?;
        // A file with no schema yet has nothing to lose.
        let backup_problem = backups
            .filter(|_| found > 0 && found < schema::CURRENT)
            .and_then(|backups| {
                backups
                    .before_migration(&conn, found, clock.wall_ms())
                    .err()
                    .map(|error| error.to_string())
            });
        schema::migrate(&mut conn)?;
        conn.execute_batch("PRAGMA optimize=0x10002;")?;
        match_queue::watch(&conn)?;
        let changes = listening::Changes::default();
        changes.watch(&mut conn)?;
        let library = Self {
            path: path.to_owned(),
            conn: Mutex::new(conn),
            clock: Box::new(clock),
            changes,
            #[cfg(any(test, feature = "test-support"))]
            checked,
            offered_at: AtomicU64::new(0),
            removals: Default::default(),
            unlikes: Default::default(),
            #[cfg(any(test, feature = "test-support"))]
            scans: Default::default(),
        };
        library.close_interrupted()?;
        Ok(Opened {
            library,
            backup_problem,
        })
    }

    /// Says that the run ends well, so that the next start need not check the
    /// file. A write after this takes it back: it is in the log, which the next
    /// open sees.
    pub fn mark_clean(&self) -> Result<(), LibraryError> {
        let conn = self.conn();
        let busy: i64 = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
        if busy == 0 {
            clean::leave(&self.path)?;
        }
        Ok(())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn was_checked(&self) -> bool {
        self.checked
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn schema_version(&self) -> i64 {
        self.conn()
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap_or(0)
    }

    /// The Track kept under `id`, if the library has met it.
    pub fn track(&self, id: Uuid) -> Result<Option<Track>, LibraryError> {
        tracks::find(&self.conn(), id)
    }

    /// Stores a song without liking it, so the Queue can find it by id. Gives
    /// the id it is kept under.
    pub fn keep(&self, track: &Track) -> Result<Uuid, LibraryError> {
        tracks::ensure(&self.conn(), track)
    }

    /// As [`Self::keep`] for each of `tracks`, in one transaction. The ids are
    /// in the order of `tracks`.
    pub fn keep_all(&self, tracks: &[Track]) -> Result<Vec<Uuid>, LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let kept = tracks
            .iter()
            .map(|track| tracks::ensure(&tx, track))
            .collect::<Result<Vec<_>, _>>()?;
        tx.commit()?;
        Ok(kept)
    }

    /// Where the picture asked for under `id`, a Track's or an imported
    /// playlist's cover, comes from. The webview never sees it; the art cache
    /// fetches it.
    pub fn artwork_url(&self, id: Uuid) -> Result<Option<String>, LibraryError> {
        let conn = self.conn();
        match tracks::artwork_url(&conn, id)? {
            Some(url) => Ok(Some(url)),
            None => playlists::cover_url(&conn, id),
        }
    }

    /// Counts a query that reads the whole library for matching.
    fn scanned(&self) {
        #[cfg(any(test, feature = "test-support"))]
        self.scans
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn scans(&self) -> usize {
        self.scans.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keeps every other call waiting for as long as the result lives, as a
    /// long write would.
    #[cfg(any(test, feature = "test-support"))]
    pub fn hold(&self) -> impl Drop + '_ {
        self.conn()
    }
}

/// Stand-ins for the tests of this module and of the ones that use the library.
#[cfg(any(test, feature = "test-support"))]
pub mod testing {
    use std::path::Path;

    use uuid::Uuid;

    use super::*;
    use crate::catalog::{Playability, SourceKind, SourceRef, Unplayable};
    use crate::sources::youtube::testing::FakeClock;

    pub const START_MS: u64 = 1_700_000_000_000;

    /// A song with its own id and one YouTube ref.
    pub fn song(n: u128) -> Track {
        Track {
            id: Uuid::from_u128(n),
            title: format!("Song {n}"),
            artists: vec!["Mira Sol".to_owned()],
            album: None,
            duration_ms: 200_000,
            artwork_url: None,
            isrc: None,
            sources: vec![SourceRef {
                kind: SourceKind::YouTube,
                id: format!("video{n:06}"),
            }],
        }
    }

    /// The SoundCloud song `n`, kept as one an import heard Lumen may only
    /// preview.
    pub fn mark_soundcloud(library: &Library, n: u128) -> Track {
        let track = Track {
            sources: vec![SourceRef {
                kind: SourceKind::SoundCloud,
                id: n.to_string(),
            }],
            ..song(n)
        };
        let barred = SoundcloudSong {
            track: track.clone(),
            playability: Playability::No(Unplayable::Preview),
        };
        let started = library.begin_soundcloud_import(7).unwrap();
        library
            .store_soundcloud_likes(&[(0, barred)], &started)
            .unwrap();
        library.end_soundcloud_import().unwrap();
        track
    }

    pub fn library_at(path: &Path) -> (Library, FakeClock) {
        let clock = FakeClock::at(START_MS);
        (Library::open(path, clock.clone()).unwrap(), clock)
    }

    pub fn reopen(path: &Path) -> Library {
        library_at(path).0
    }

    /// A library in a file that goes away with the test thread's temp folder.
    pub fn memory() -> (Library, FakeClock) {
        let dir = tempfile::tempdir().unwrap().keep();
        library_at(&dir.join("lumen.db"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sources::youtube::testing::FakeClock;
    use std::fs;

    fn clock() -> FakeClock {
        FakeClock::at(1_700_000_000_000)
    }

    #[test]
    fn an_empty_database_is_brought_to_the_current_schema() {
        let dir = tempfile::tempdir().unwrap();

        let library = Library::open(&dir.path().join("lumen.db"), clock()).unwrap();

        assert_eq!(library.schema_version(), schema::CURRENT);
    }

    #[test]
    fn the_listening_version_moves_only_with_what_listening_reads() {
        let (library, _) = testing::memory();
        let at_start = library.listening_version();

        library.create_playlist("Mix").unwrap();
        assert_eq!(library.listening_version(), at_start);

        library.like(&testing::song(1)).unwrap();
        assert!(library.listening_version() > at_start);
    }

    /// A library with one song, closed as the app closes it.
    fn closed_cleanly() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let library = Library::open(&path, clock()).unwrap();
        library.like(&testing::song(1)).unwrap();
        library.mark_clean().unwrap();
        (dir, path)
    }

    fn opened(path: &Path) -> Library {
        Library::open(path, clock()).unwrap()
    }

    #[test]
    fn a_new_file_and_one_not_closed_cleanly_are_checked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");

        let first = opened(&path);
        assert!(first.was_checked());
        drop(first);

        assert!(opened(&path).was_checked());
    }

    #[test]
    fn a_clean_close_skips_the_check_once() {
        let (_dir, path) = closed_cleanly();

        let again = opened(&path);
        assert!(!again.was_checked());
        assert_eq!(again.liked_count().unwrap(), 1);
        drop(again);

        // That run did not say that it ended well.
        assert!(opened(&path).was_checked());
    }

    #[test]
    fn the_mark_holds_for_an_app_that_ends_with_the_library_open() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let library = opened(&path);
        library.like(&testing::song(1)).unwrap();
        library.mark_clean().unwrap();
        std::mem::forget(library);

        assert!(!opened(&path).was_checked());
    }

    #[test]
    fn a_write_after_the_clean_mark_is_checked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let library = opened(&path);
        library.mark_clean().unwrap();
        library.like(&testing::song(1)).unwrap();
        // Ended without closing, as a killed process does.
        std::mem::forget(library);

        assert!(opened(&path).was_checked());
    }

    #[test]
    fn a_file_changed_since_the_clean_close_is_checked() {
        let (_dir, path) = closed_cleanly();
        let other = Connection::open(&path).unwrap();
        other.execute_batch("CREATE TABLE more (x);").unwrap();
        drop(other);

        assert!(opened(&path).was_checked());
    }

    #[test]
    fn a_damaged_file_is_still_reported_after_a_clean_close() {
        let (_dir, path) = closed_cleanly();
        fs::write(
            &path,
            b"this is not a database, but it is long enough to be read as one.....",
        )
        .unwrap();

        let error = Library::open(&path, clock()).err().expect("refused");

        assert!(matches!(error, LibraryError::Corrupt(_)), "{error}");
    }

    #[test]
    fn a_newer_database_is_reported_and_left_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let newer = Connection::open(&path).unwrap();
        newer
            .execute_batch("CREATE TABLE future (x); PRAGMA user_version = 999;")
            .unwrap();
        drop(newer);
        let before = fs::read(&path).unwrap();

        let error = Library::open(&path, clock()).err().expect("refused");

        assert!(matches!(error, LibraryError::Newer { found: 999, .. }));
        assert_eq!(fs::read(&path).unwrap(), before);
    }

    #[test]
    fn a_corrupt_file_is_reported_and_left_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        fs::write(
            &path,
            b"this is not a database, but it is long enough to be read as one.....",
        )
        .unwrap();
        let before = fs::read(&path).unwrap();

        let error = Library::open(&path, clock()).err().expect("refused");

        assert!(matches!(error, LibraryError::Corrupt(_)), "{error}");
        assert_eq!(fs::read(&path).unwrap(), before);
    }

    #[test]
    fn the_library_gives_the_artwork_address_of_a_kept_track() {
        let (library, _) = testing::memory();
        let mut with = testing::song(1);
        with.artwork_url = Some("https://i.ytimg.com/vi/a/hq720.jpg".to_owned());
        library.like(&with).unwrap();
        library.like(&testing::song(2)).unwrap();

        assert_eq!(
            library.artwork_url(with.id).unwrap().as_deref(),
            with.artwork_url.as_deref()
        );
        assert_eq!(library.artwork_url(Uuid::from_u128(2)).unwrap(), None);
        assert_eq!(library.artwork_url(Uuid::from_u128(3)).unwrap(), None);
    }

    #[test]
    fn keeping_songs_together_gives_their_ids_in_the_order_they_came() {
        let (library, _) = testing::memory();
        let held = testing::song(1);
        library.keep(&held).unwrap();
        let mut again = testing::song(2);
        again.sources = held.sources.clone();
        let songs = [testing::song(5), again, testing::song(3), testing::song(5)];

        let kept = library.keep_all(&songs).unwrap();

        assert_eq!(kept, [5, 1, 3, 5].map(Uuid::from_u128));
        for id in kept {
            assert!(library.track(id).unwrap().is_some());
        }
        assert_eq!(library.track(Uuid::from_u128(2)).unwrap(), None);
    }

    #[test]
    fn keeping_a_song_makes_it_known_under_the_id_it_already_had() {
        let (library, _) = testing::memory();
        let first = testing::song(1);
        library.like(&first).unwrap();
        let mut again = testing::song(2);
        again.sources = first.sources.clone();

        assert_eq!(library.keep(&again).unwrap(), first.id);
        assert_eq!(library.keep(&testing::song(3)).unwrap(), Uuid::from_u128(3));

        assert_eq!(
            library.track(Uuid::from_u128(3)).unwrap().unwrap().title,
            "Song 3"
        );
        assert_eq!(library.liked_count().unwrap(), 1);
    }
}
