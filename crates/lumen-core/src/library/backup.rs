//! Copies of the library file, made with SQLite's online backup so a copy is a
//! whole database even while Lumen writes to it. One is made before a schema
//! step changes the file, one a day, and one whenever the user asks. The newest
//! [`KEEP`] stay, and the newest [`KEEP_BEFORE_MIGRATION`] of those made before a
//! schema step. Restoring is by hand: close Lumen and copy one over `library.db`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rusqlite::backup::Backup;
use rusqlite::{Connection, OpenFlags};
use time::OffsetDateTime;

use super::Library;

/// How many copies stay; older ones are removed after a new one is made.
pub const KEEP: usize = 7;
/// How many copies from before a schema step stay. They are counted apart, so
/// a week of daily copies does not take the last copy of the old schema away.
pub const KEEP_BEFORE_MIGRATION: usize = 3;

const PREFIX: &str = "library-";
const EXTENSION: &str = ".db";
const PART: &str = ".part";
/// Follows the stamp in the name of a copy made before a schema step.
const BEFORE_MIGRATION: &str = "-before-v";
/// `YYYYMMDDTHHMMSSZ`.
const STAMP_LEN: usize = 16;
const DAY_LEN: usize = 8;

/// Why a copy could not be made.
#[derive(Debug, thiserror::Error)]
pub enum BackupError {
    #[error("the backups folder could not be used: {0}")]
    Folder(#[from] std::io::Error),
    #[error("the library could not be copied: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("the copy of the library did not check out: {0}")]
    Invalid(String),
}

/// The folder the copies are kept in. Clones share one lock, so only one copy
/// is made at a time however many callers ask.
#[derive(Debug, Clone)]
pub struct Backups {
    dir: PathBuf,
    making: Arc<Mutex<()>>,
}

impl PartialEq for Backups {
    fn eq(&self, other: &Self) -> bool {
        self.dir == other.dir
    }
}

/// The UTC time as `YYYYMMDDTHHMMSSZ`, which sorts like the time itself.
fn stamp(now_ms: u64) -> String {
    let seconds = i64::try_from(now_ms / 1000).unwrap_or(i64::MAX);
    let at = OffsetDateTime::from_unix_timestamp(seconds).unwrap_or(OffsetDateTime::UNIX_EPOCH);
    format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}Z",
        at.year(),
        u8::from(at.month()),
        at.day(),
        at.hour(),
        at.minute(),
        at.second()
    )
}

/// Whether a copy of ours was made before a schema step.
fn is_before_migration(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix(PREFIX)?.get(STAMP_LEN..))
        .is_some_and(|tail| tail.starts_with(BEFORE_MIGRATION))
}

/// The stamp in a copy's file name, if the name is one of ours. Any other
/// name, however odd its characters, is not.
fn stamp_of(name: &str) -> Option<&str> {
    let rest = name.strip_prefix(PREFIX)?.strip_suffix(EXTENSION)?;
    let stamp = rest.get(..STAMP_LEN)?;
    let day = stamp.get(..DAY_LEN)?;
    let time = stamp.get(DAY_LEN..)?;
    let digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit());
    let shape = day.len() == DAY_LEN
        && digits(day)
        && time.as_bytes().first() == Some(&b'T')
        && time.as_bytes().last() == Some(&b'Z')
        && digits(time.get(1..time.len() - 1)?);
    let tail = rest.get(STAMP_LEN..)?;
    (shape && (tail.is_empty() || tail.starts_with('-'))).then_some(stamp)
}

impl Backups {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            making: Arc::default(),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Our copies, oldest first.
    pub fn list(&self) -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut found: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| stamp_of(name).is_some())
            })
            .collect();
        found.sort();
        found
    }

    /// A copy before a schema step moves the file from `from_version`.
    pub fn before_migration(
        &self,
        source: &Connection,
        from_version: i64,
        now_ms: u64,
    ) -> Result<PathBuf, BackupError> {
        let name = format!(
            "{PREFIX}{}{BEFORE_MIGRATION}{from_version}{EXTENSION}",
            stamp(now_ms)
        );
        let _one_at_a_time = self.making.lock().unwrap_or_else(PoisonError::into_inner);
        self.make(source, &name)
    }

    /// A copy because the user asked for one.
    pub fn back_up(&self, source: &Connection, now_ms: u64) -> Result<PathBuf, BackupError> {
        let _one_at_a_time = self.making.lock().unwrap_or_else(PoisonError::into_inner);
        self.make(source, &format!("{PREFIX}{}{EXTENSION}", stamp(now_ms)))
    }

    /// A copy unless one was made today (UTC). `None` when one was.
    pub fn back_up_daily(
        &self,
        source: &Connection,
        now_ms: u64,
    ) -> Result<Option<PathBuf>, BackupError> {
        let today = stamp(now_ms);
        // Held from the check to the copy, so two askers make one copy.
        let _one_at_a_time = self.making.lock().unwrap_or_else(PoisonError::into_inner);
        let made_today = self.list().iter().any(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .and_then(stamp_of)
                .is_some_and(|stamp| stamp[..DAY_LEN] == today[..DAY_LEN])
        });
        if made_today {
            return Ok(None);
        }
        self.make(source, &format!("{PREFIX}{today}{EXTENSION}"))
            .map(Some)
    }

    /// Makes the copy. The caller holds `making`.
    fn make(&self, source: &Connection, name: &str) -> Result<PathBuf, BackupError> {
        fs::create_dir_all(&self.dir)?;
        let part = self.dir.join(format!("{name}{PART}"));
        // A half-made copy is never taken for a whole one: it has another name
        // until it has been checked.
        let result = copy(source, &part);
        if result.is_err() {
            let _ = fs::remove_file(&part);
        }
        result?;
        let done = self.dir.join(name);
        fs::rename(&part, &done)?;
        self.prune();
        Ok(done)
    }

    /// Removes the oldest copies beyond [`KEEP`] and, counted apart, beyond
    /// [`KEEP_BEFORE_MIGRATION`], and leftovers of a copy that was cut short.
    /// Whatever cannot be removed stays for the next time.
    fn prune(&self) {
        let (before, others): (Vec<_>, Vec<_>) = self
            .list()
            .into_iter()
            .partition(|path| is_before_migration(path));
        for (copies, keep) in [(before, KEEP_BEFORE_MIGRATION), (others, KEEP)] {
            for old in copies.iter().take(copies.len().saturating_sub(keep)) {
                let _ = fs::remove_file(old);
            }
        }
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        for path in entries.filter_map(Result::ok).map(|entry| entry.path()) {
            let ours = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name.starts_with(PREFIX) && name.ends_with(&format!("{EXTENSION}{PART}"))
                });
            if ours {
                let _ = fs::remove_file(path);
            }
        }
    }
}

impl Library {
    /// Copies the library into `backups` now. It reads through a connection of
    /// its own, so the app keeps writing meanwhile.
    pub fn back_up(&self, backups: &Backups) -> Result<PathBuf, BackupError> {
        backups.back_up(&self.reader()?, self.clock.wall_ms())
    }

    /// Copies the library unless a copy was made today. `None` when one was.
    pub fn back_up_daily(&self, backups: &Backups) -> Result<Option<PathBuf>, BackupError> {
        backups.back_up_daily(&self.reader()?, self.clock.wall_ms())
    }

    fn reader(&self) -> Result<Connection, BackupError> {
        let reader = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        reader.busy_timeout(Duration::from_secs(5))?;
        Ok(reader)
    }
}

/// Copies the open database into a new file at `to` and checks the copy.
fn copy(source: &Connection, to: &Path) -> Result<(), BackupError> {
    let mut target = Connection::open(to)?;
    {
        let backup = Backup::new(source, &mut target)?;
        backup.run_to_completion(256, Duration::from_millis(5), None)?;
    }
    // One file, not a file with a log beside it.
    target.query_row("PRAGMA journal_mode = DELETE", [], |_| Ok(()))?;
    let check: String = target.query_row("PRAGMA quick_check(1)", [], |row| row.get(0))?;
    if check != "ok" {
        return Err(BackupError::Invalid(check));
    }
    target.close().map_err(|(_, error)| error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2023-11-14 22:13:20 UTC.
    const NOW: u64 = 1_700_000_000_000;
    const DAY: u64 = 86_400_000;

    fn library_with_rows(dir: &Path, rows: u32) -> Connection {
        let conn = Connection::open(dir.join("library.db")).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode = WAL; CREATE TABLE likes (id INTEGER, note TEXT);",
        )
        .unwrap();
        for n in 0..rows {
            conn.execute("INSERT INTO likes VALUES (?1, 'x')", [n])
                .unwrap();
        }
        conn
    }

    fn names(backups: &Backups) -> Vec<String> {
        backups
            .list()
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn a_backup_is_a_valid_database_with_the_same_rows() {
        let dir = tempfile::tempdir().unwrap();
        let source = library_with_rows(dir.path(), 50);
        let backups = Backups::new(dir.path().join("backups"));

        let path = backups.back_up(&source, NOW).unwrap();

        assert_eq!(
            path.file_name().unwrap().to_str().unwrap(),
            "library-20231114T221320Z.db"
        );
        let copy = Connection::open(&path).unwrap();
        let rows: i64 = copy
            .query_row("SELECT count(*) FROM likes", [], |row| row.get(0))
            .unwrap();
        let check: String = copy
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))
            .unwrap();
        assert_eq!((rows, check.as_str()), (50, "ok"));
        // One file: nothing is left beside it.
        assert_eq!(fs::read_dir(backups.dir()).unwrap().count(), 1);
    }

    #[test]
    fn a_copy_before_a_migration_keeps_the_old_version_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let source = library_with_rows(dir.path(), 3);
        source.execute_batch("PRAGMA user_version = 6").unwrap();
        let backups = Backups::new(dir.path().join("backups"));

        let path = backups.before_migration(&source, 6, NOW).unwrap();

        assert_eq!(
            path.file_name().unwrap().to_str().unwrap(),
            "library-20231114T221320Z-before-v6.db"
        );
        let copy = Connection::open(&path).unwrap();
        let version: i64 = copy
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, 6);
    }

    #[test]
    fn at_most_one_daily_backup_is_made_a_day() {
        let dir = tempfile::tempdir().unwrap();
        let source = library_with_rows(dir.path(), 1);
        let backups = Backups::new(dir.path().join("backups"));

        assert!(backups.back_up_daily(&source, NOW).unwrap().is_some());
        assert!(
            backups
                .back_up_daily(&source, NOW + 60_000)
                .unwrap()
                .is_none()
        );
        assert_eq!(backups.list().len(), 1);

        assert!(backups.back_up_daily(&source, NOW + DAY).unwrap().is_some());
        assert_eq!(backups.list().len(), 2);
    }

    #[test]
    fn a_copy_before_a_migration_counts_as_the_day_s_backup() {
        let dir = tempfile::tempdir().unwrap();
        let source = library_with_rows(dir.path(), 1);
        let backups = Backups::new(dir.path().join("backups"));
        backups.before_migration(&source, 2, NOW).unwrap();

        assert!(
            backups
                .back_up_daily(&source, NOW + 1000)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn only_the_newest_seven_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let source = library_with_rows(dir.path(), 1);
        let backups = Backups::new(dir.path().join("backups"));
        // A file of someone else's, and a leftover of a cut-short copy.
        fs::create_dir_all(backups.dir()).unwrap();
        fs::write(backups.dir().join("notes.txt"), "mine").unwrap();
        fs::write(backups.dir().join("library-20200101T000000Z.db.part"), "x").unwrap();

        for day in 0..10 {
            backups.back_up(&source, NOW + day * DAY).unwrap();
        }

        let kept = names(&backups);
        assert_eq!(kept.len(), KEEP);
        assert_eq!(kept.first().unwrap(), "library-20231117T221320Z.db");
        assert_eq!(kept.last().unwrap(), "library-20231123T221320Z.db");
        assert!(backups.dir().join("notes.txt").exists());
        assert!(
            !backups
                .dir()
                .join("library-20200101T000000Z.db.part")
                .exists()
        );
    }

    #[test]
    fn daily_copies_do_not_push_out_the_copy_from_before_a_migration() {
        let dir = tempfile::tempdir().unwrap();
        let source = library_with_rows(dir.path(), 1);
        let backups = Backups::new(dir.path().join("backups"));
        let before = backups.before_migration(&source, 6, NOW).unwrap();

        for day in 1..=10 {
            backups.back_up_daily(&source, NOW + day * DAY).unwrap();
        }

        assert!(before.exists());
        assert_eq!(backups.list().len(), KEEP + 1);
    }

    #[test]
    fn copies_from_before_migrations_do_not_push_out_daily_copies() {
        let dir = tempfile::tempdir().unwrap();
        let source = library_with_rows(dir.path(), 1);
        let backups = Backups::new(dir.path().join("backups"));
        let daily: Vec<PathBuf> = (0..KEEP as u64)
            .map(|day| backups.back_up(&source, NOW + day * DAY).unwrap())
            .collect();

        for version in 1..=5 {
            backups
                .before_migration(&source, version, NOW + (10 + version as u64) * DAY)
                .unwrap();
        }

        assert!(
            daily.iter().all(|copy| copy.exists()),
            "{:?}",
            names(&backups)
        );
        let before: Vec<String> = names(&backups)
            .into_iter()
            .filter_map(|name| {
                let (_, version) = name.split_once("-before-")?;
                Some(version.to_owned())
            })
            .collect();
        assert_eq!(before, ["v3.db", "v4.db", "v5.db"]);
    }

    #[test]
    fn a_copy_before_a_migration_waits_for_the_copy_being_made() {
        let dir = tempfile::tempdir().unwrap();
        library_with_rows(dir.path(), 1);
        let backups = Backups::new(dir.path().join("backups"));
        let making = backups.making.lock().unwrap();

        let (done, finished) = std::sync::mpsc::channel();
        let worker = {
            let backups = backups.clone();
            let path = dir.path().join("library.db");
            std::thread::spawn(move || {
                let source = Connection::open(path).unwrap();
                done.send(backups.before_migration(&source, 6, NOW).is_ok())
                    .unwrap();
            })
        };

        assert!(finished.recv_timeout(Duration::from_millis(500)).is_err());
        drop(making);
        assert!(finished.recv_timeout(Duration::from_secs(10)).unwrap());
        worker.join().unwrap();
    }

    #[test]
    fn a_corrupt_library_is_not_copied_and_takes_no_good_copy_away() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.db");
        let source = library_with_rows(dir.path(), 5_000);
        let backups = Backups::new(dir.path().join("backups"));
        for day in 0..KEEP as u64 {
            backups.back_up(&source, NOW + day * DAY).unwrap();
        }
        let good = names(&backups);
        source
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
        drop(source);
        // Everything after the first page, which holds the header and the schema.
        let mut bytes = fs::read(&path).unwrap();
        assert!(bytes.len() > 3 * 4096);
        bytes[4096..].fill(0xA5);
        fs::write(&path, bytes).unwrap();

        let source = Connection::open(&path).unwrap();
        let now = NOW + 30 * DAY;
        assert!(backups.back_up(&source, now).is_err());
        assert!(backups.back_up_daily(&source, now).is_err());
        assert!(backups.before_migration(&source, 6, now).is_err());

        assert_eq!(names(&backups), good);
        assert_eq!(fs::read_dir(backups.dir()).unwrap().count(), KEEP);
    }

    #[test]
    fn a_file_with_a_non_ascii_name_is_left_alone_and_does_not_break_backups() {
        let dir = tempfile::tempdir().unwrap();
        let source = library_with_rows(dir.path(), 1);
        let backups = Backups::new(dir.path().join("backups"));
        fs::create_dir_all(backups.dir()).unwrap();
        for name in [
            "library-a日日日日日.db",
            "library-2023111日日日日日日.db",
            "library-日.db",
        ] {
            fs::write(backups.dir().join(name), "mine").unwrap();
        }

        assert!(backups.back_up_daily(&source, NOW).unwrap().is_some());

        assert_eq!(backups.list().len(), 1);
        assert!(backups.dir().join("library-a日日日日日.db").exists());
    }

    #[test]
    fn only_our_own_leftovers_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let source = library_with_rows(dir.path(), 1);
        let backups = Backups::new(dir.path().join("backups"));
        fs::create_dir_all(backups.dir()).unwrap();
        fs::write(backups.dir().join("movie.part"), "mine").unwrap();
        fs::write(backups.dir().join("library-notes.part"), "mine").unwrap();
        fs::write(backups.dir().join("library-20200101T000000Z.db.part"), "x").unwrap();

        backups.back_up(&source, NOW).unwrap();

        assert!(backups.dir().join("movie.part").exists());
        assert!(backups.dir().join("library-notes.part").exists());
        assert!(
            !backups
                .dir()
                .join("library-20200101T000000Z.db.part")
                .exists()
        );
    }

    #[test]
    fn copies_asked_for_at_the_same_time_are_made_one_after_the_other() {
        let dir = tempfile::tempdir().unwrap();
        library_with_rows(dir.path(), 200);
        let backups = Backups::new(dir.path().join("backups"));
        let source_path = dir.path().join("library.db");

        let results: Vec<_> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..6)
                .map(|n| {
                    let backups = backups.clone();
                    let source_path = source_path.clone();
                    scope.spawn(move || {
                        let source = Connection::open(source_path).unwrap();
                        if n % 2 == 0 {
                            backups
                                .back_up_daily(&source, NOW)
                                .map(|made| made.is_some())
                        } else {
                            backups.back_up(&source, NOW).map(|_| true)
                        }
                    })
                })
                .collect();
            workers.into_iter().map(|w| w.join().unwrap()).collect()
        });

        assert!(results.iter().all(Result::is_ok), "{results:?}");
        // The same second gives the same name, so a copy replaced another at most.
        assert_eq!(backups.list().len(), 1);
        assert_eq!(fs::read_dir(backups.dir()).unwrap().count(), 1);
    }

    #[test]
    fn two_daily_requests_make_one_copy_even_when_asked_at_once() {
        let dir = tempfile::tempdir().unwrap();
        library_with_rows(dir.path(), 200);
        let backups = Backups::new(dir.path().join("backups"));
        let source_path = dir.path().join("library.db");

        let made: usize = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..4)
                .map(|n| {
                    let backups = backups.clone();
                    let source_path = source_path.clone();
                    // Different seconds, so only the day's rule can stop a second copy.
                    scope.spawn(move || {
                        let source = Connection::open(source_path).unwrap();
                        backups
                            .back_up_daily(&source, NOW + n * 1000)
                            .unwrap()
                            .is_some()
                    })
                })
                .collect();
            workers
                .into_iter()
                .map(|w| usize::from(w.join().unwrap()))
                .sum()
        });

        assert_eq!(made, 1);
        assert_eq!(backups.list().len(), 1);
    }

    #[test]
    fn a_failed_copy_leaves_no_file_that_looks_whole() {
        let dir = tempfile::tempdir().unwrap();
        let source = library_with_rows(dir.path(), 1);
        // A file where the folder should be.
        let blocked = dir.path().join("backups");
        fs::write(&blocked, "in the way").unwrap();
        let backups = Backups::new(blocked);

        assert!(backups.back_up(&source, NOW).is_err());
        assert!(backups.list().is_empty());
    }

    mod with_library {
        use super::*;
        use crate::library::testing::{library_at, song};
        use crate::library::{Library, schema};
        use crate::sources::youtube::testing::FakeClock;

        fn old_library(path: &Path, version: usize) {
            let conn = Connection::open(path).unwrap();
            schema::make_at(&conn, version);
            conn.execute(
                "INSERT INTO tracks (id, title, artists, duration_ms) VALUES ('a', 'T', '[]', 1)",
                [],
            )
            .unwrap();
        }

        #[test]
        fn a_library_that_needs_a_migration_is_copied_first() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("library.db");
            old_library(&path, 6);
            let backups = Backups::new(dir.path().join("backups"));

            let opened = Library::open_backed_up(&path, FakeClock::at(NOW), &backups).unwrap();

            assert_eq!(opened.backup_problem, None);
            assert_eq!(opened.library.schema_version(), schema::CURRENT);
            assert_eq!(names(&backups), ["library-20231114T221320Z-before-v6.db"]);
            let copy = Connection::open(&backups.list()[0]).unwrap();
            let (version, rows): (i64, i64) = copy
                .query_row(
                    "SELECT (SELECT user_version FROM pragma_user_version), count(*) FROM tracks",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!((version, rows), (6, 1));
        }

        #[test]
        fn the_copy_of_the_old_schema_outlives_weeks_of_daily_copies() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("library.db");
            old_library(&path, 6);
            let backups = Backups::new(dir.path().join("backups"));
            let clock = FakeClock::at(NOW);
            let opened = Library::open_backed_up(&path, clock.clone(), &backups).unwrap();

            for _ in 0..21 {
                clock.advance(Duration::from_millis(DAY));
                opened.library.back_up_daily(&backups).unwrap().unwrap();
            }

            let kept = names(&backups);
            assert_eq!(kept.len(), KEEP + 1);
            assert_eq!(kept[0], "library-20231114T221320Z-before-v6.db");
            let version: i64 = Connection::open(&backups.list()[0])
                .unwrap()
                .query_row("PRAGMA user_version", [], |row| row.get(0))
                .unwrap();
            assert_eq!(version, 6);
        }

        #[test]
        fn a_new_or_current_library_is_not_copied_on_open() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("library.db");
            let backups = Backups::new(dir.path().join("backups"));

            Library::open_backed_up(&path, FakeClock::at(NOW), &backups).unwrap();
            Library::open_backed_up(&path, FakeClock::at(NOW), &backups).unwrap();

            assert!(backups.list().is_empty());
        }

        #[test]
        fn a_failed_copy_is_reported_and_the_migration_still_runs() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("library.db");
            old_library(&path, 6);
            let blocked = dir.path().join("backups");
            fs::write(&blocked, "in the way").unwrap();

            let opened =
                Library::open_backed_up(&path, FakeClock::at(NOW), &Backups::new(blocked)).unwrap();

            assert!(opened.backup_problem.is_some());
            assert_eq!(opened.library.schema_version(), schema::CURRENT);
        }

        #[test]
        fn a_library_in_use_is_copied_whole_with_its_latest_rows() {
            let dir = tempfile::tempdir().unwrap();
            let (library, clock) = library_at(&dir.path().join("library.db"));
            library.like(&song(1)).unwrap();
            library.like(&song(2)).unwrap();
            let backups = Backups::new(dir.path().join("backups"));

            let first = library.back_up_daily(&backups).unwrap().unwrap();
            library.like(&song(3)).unwrap();
            assert_eq!(library.back_up_daily(&backups).unwrap(), None);
            clock.advance(Duration::from_millis(DAY));
            let second = library.back_up(&backups).unwrap();

            let liked = |path: &Path| -> i64 {
                Connection::open(path)
                    .unwrap()
                    .query_row("SELECT count(*) FROM likes", [], |row| row.get(0))
                    .unwrap()
            };
            assert_eq!((liked(&first), liked(&second)), (2, 3));
            assert_eq!(library.liked_count().unwrap(), 3);
        }
    }
}
