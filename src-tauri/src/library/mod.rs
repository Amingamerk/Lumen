//! The SQLite library: Tracks Lumen has met, liked songs and play history. It
//! stays on this machine and holds no secrets, only what a row shows.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rusqlite::Connection;
use uuid::Uuid;

use crate::catalog::Track;
use crate::sources::youtube::GateClock;

mod backup;
mod history;
mod home;
mod likes;
mod listening;
mod matches;
mod playlists;
mod radio;
mod review;
mod schema;
mod settings;
mod soundcloud;
mod spotify;
mod spotify_gate;
mod streams;
mod tracks;
mod writer;

pub use backup::{BackupError, Backups};
pub use history::{EndReason, HistoryChange, NoLog, PlayId, PlayLog};
pub use home::{HOME_CARDS, HomeView};
pub use likes::LikeChange;
pub use listening::{LibrarySong, Listening, Play};
pub use matches::{Match, MatchScores, SpotifyMeta, Waiting};
pub use playlists::PlaylistSummary;
pub use review::ReviewLimits;
pub use soundcloud::{
    QueuedSoundcloudPlaylist, SoundcloudImport, SoundcloudPlaylist, SoundcloudSong,
};
pub use spotify::{QueuedPlaylist, SpotifyImport, SpotifyPlaylist};
pub use streams::StoredStream;
pub use writer::HistoryWriter;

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
    #[error("an imported playlist cannot be changed here")]
    ReadOnly,
    #[error("that song is not one imported from Spotify with a match to change")]
    NotImported,
    #[error("there is no playlist with the id “{id}”")]
    NoPlaylist { id: String },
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

/// How long a connection waits for another connection's write before failing
/// at all; the default is to fail at once with `SQLITE_BUSY`.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// The one setting every connection the library opens shares: wait out a
/// write in progress, rather than fail against it.
fn configure(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.busy_timeout(BUSY_TIMEOUT)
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
        let mut conn = Connection::open(path).map_err(damaged)?;
        configure(&conn)?;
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
        let check: String = conn
            .query_row("PRAGMA quick_check(1)", [], |row| row.get(0))
            .map_err(damaged)?;
        if check != "ok" {
            return Err(LibraryError::Corrupt(check));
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
        let library = Self {
            path: path.to_owned(),
            conn: Mutex::new(conn),
            clock: Box::new(clock),
        };
        library.close_interrupted()?;
        Ok(Opened {
            library,
            backup_problem,
        })
    }

    #[cfg(test)]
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

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keeps every other call waiting for as long as the result lives, as a
    /// long write would.
    #[cfg(test)]
    pub fn hold(&self) -> impl Drop + '_ {
        self.conn()
    }
}

/// Stand-ins for the tests of this module and of the ones that use the library.
#[cfg(test)]
pub(crate) mod testing {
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
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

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
    fn a_write_waits_the_busy_timeout_and_does_not_fail_with_sqlite_busy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        // One connection holds a write...
        let mut holding = Connection::open(&path).unwrap();
        holding
            .execute_batch("CREATE TABLE t (n INTEGER NOT NULL) BEGIN IMMEDIATE")
            .unwrap();
        let writing = Arc::new(AtomicBool::new(false));
        let seen = writing.clone();
        let holder = std::thread::spawn(move || {
            // ...and commits only after a wait that squares up the timeout that
            // the default (at once) only makes irrelevant, since nothing waits.
            seen.store(true, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(200));
            holding
                .execute_batch("INSERT INTO t VALUES (1); COMMIT")
                .unwrap();
        });
        // The other connection starts only once the write is in fact held.
        while !writing.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let for_waiter = path.clone();
        let waiter = std::thread::spawn(move || {
            let mut waiting = Connection::open(&for_waiter).unwrap();
            configure(&waiting).unwrap();
            waiting.execute_batch("INSERT INTO t VALUES (2)").unwrap();
        });
        waiter.join().unwrap();
        holder.join().unwrap();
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
