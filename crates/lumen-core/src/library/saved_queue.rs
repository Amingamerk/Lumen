//! The queue and the song it was on, written down so a new launch can put them
//! back paused where they were.

use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use super::{Library, LibraryError, sql_int};

/// The roles a saved row can have. The current song's place is kept once: it
/// is the number of history rows before it.
const ROLE_HISTORY: &str = "history";
const ROLE_CURRENT: &str = "current";
const ROLE_UPCOMING: &str = "upcoming";

/// One saved place in the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SavedEntry {
    pub track: Uuid,
    /// Whether the Recommender picked it, rather than the user.
    pub autoplay: bool,
}

/// A song the user put in the queue.
impl From<Uuid> for SavedEntry {
    fn from(track: Uuid) -> Self {
        Self {
            track,
            autoplay: false,
        }
    }
}

/// The queue as the last write left it: the songs around the current one, in
/// play order, and how far into the current one playback had got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedQueue {
    /// The songs played before the current one, oldest first.
    pub history: Vec<SavedEntry>,
    /// The song the queue was on.
    pub current: SavedEntry,
    /// The songs after the current one, in play order.
    pub upcoming: Vec<SavedEntry>,
    /// How far into the current song playback had got.
    pub position_ms: u64,
}

impl SavedQueue {
    /// The place of the current song in the whole queue.
    pub fn current_index(&self) -> usize {
        self.history.len()
    }

    /// Every entry in play order, the current one included.
    pub fn entries(&self) -> Vec<SavedEntry> {
        self.rows().map(|(entry, _)| *entry).collect()
    }

    /// Whether writing this and `other` gives the same rows: all but the
    /// position.
    pub(super) fn same_rows(&self, other: &Self) -> bool {
        self.rows().eq(other.rows())
    }

    /// The songs in play order, each with the role the table keeps for it.
    fn rows(&self) -> impl Iterator<Item = (&SavedEntry, &'static str)> {
        self.history
            .iter()
            .map(|entry| (entry, ROLE_HISTORY))
            .chain(std::iter::once((&self.current, ROLE_CURRENT)))
            .chain(self.upcoming.iter().map(|entry| (entry, ROLE_UPCOMING)))
    }
}

impl Library {
    /// Writes `queue` down in one transaction, replacing the queue saved
    /// before, so a crash leaves either the old queue or the new one.
    pub fn save_queue(&self, queue: &SavedQueue) -> Result<(), LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM saved_queue", [])?;
        {
            let mut insert = tx.prepare_cached(
                "INSERT INTO saved_queue (position, track_id, role, autoplay)
                 VALUES (?1, ?2, ?3, ?4)",
            )?;
            for (position, (entry, role)) in queue.rows().enumerate() {
                let track = entry.track.to_string();
                insert.execute(params![sql_int(position), track, role, entry.autoplay])?;
            }
        }
        write_position(&tx, queue.position_ms)?;
        tx.commit()?;
        Ok(())
    }

    /// Moves the position of the queue saved last, leaving its songs.
    pub(super) fn save_queue_position(&self, position_ms: u64) -> Result<(), LibraryError> {
        write_position(&self.conn(), position_ms)
    }

    /// Forgets the saved queue, so the next start restores nothing. An empty
    /// queue is saved this way.
    pub fn clear_saved_queue(&self) -> Result<(), LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM saved_queue", [])?;
        tx.execute("DELETE FROM saved_queue_state", [])?;
        tx.commit()?;
        Ok(())
    }

    /// The queue last written down, without the songs the library no longer
    /// keeps. A queue with no current song, or one a row does not fit, gives
    /// nothing.
    pub fn saved_queue(&self) -> Result<Option<SavedQueue>, LibraryError> {
        let conn = self.conn();
        let position_ms: Option<i64> = conn
            .query_row(
                "SELECT position_ms FROM saved_queue_state WHERE id = 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        let Some(position_ms) = position_ms else {
            return Ok(None);
        };
        let rows: Vec<(String, String, bool)> = conn
            .prepare_cached(
                "SELECT e.track_id, e.role, e.autoplay FROM saved_queue e
                 JOIN tracks t ON t.id = e.track_id
                 ORDER BY e.position",
            )?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<_, _>>()?;
        let mut history = Vec::new();
        let mut upcoming = Vec::new();
        let mut current = None;
        for (track, role, autoplay) in rows {
            let Ok(track) = Uuid::parse_str(&track) else {
                return Ok(None);
            };
            let entry = SavedEntry { track, autoplay };
            match role.as_str() {
                ROLE_HISTORY if current.is_none() => history.push(entry),
                ROLE_CURRENT if current.is_none() => current = Some(entry),
                ROLE_UPCOMING if current.is_some() => upcoming.push(entry),
                _ => return Ok(None),
            }
        }
        let Some(current) = current else {
            return Ok(None);
        };
        Ok(Some(SavedQueue {
            history,
            current,
            upcoming,
            position_ms: u64::try_from(position_ms).unwrap_or(0),
        }))
    }
}

fn write_position(conn: &Connection, position_ms: u64) -> Result<(), LibraryError> {
    conn.execute(
        "INSERT INTO saved_queue_state (id, position_ms) VALUES (1, ?1)
         ON CONFLICT (id) DO UPDATE SET position_ms = excluded.position_ms",
        [sql_int(position_ms)],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use uuid::Uuid;

    use super::*;
    use crate::library::testing::{library_at, memory, reopen, song};

    fn saved(history: &[u128], current: u128, upcoming: &[u128], position_ms: u64) -> SavedQueue {
        SavedQueue {
            history: history.iter().map(|n| Uuid::from_u128(*n).into()).collect(),
            current: Uuid::from_u128(current).into(),
            upcoming: upcoming
                .iter()
                .map(|n| Uuid::from_u128(*n).into())
                .collect(),
            position_ms,
        }
    }

    /// Deletes kept songs, as only a test does, so the queue's snapshot names
    /// them no longer.
    fn forget(path: &Path, songs: &[u128]) {
        let conn = Connection::open(path).unwrap();
        for n in songs {
            let id = Uuid::from_u128(*n).to_string();
            conn.execute_batch(&format!(
                "DELETE FROM track_sources WHERE track_id = '{id}';
                 DELETE FROM tracks WHERE id = '{id}';"
            ))
            .unwrap();
        }
    }

    #[test]
    fn the_queue_and_its_position_survive_a_new_launch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        for n in 1..=4 {
            library.keep(&song(n)).unwrap();
        }
        let queue = saved(&[1, 2], 3, &[4], 61_500);

        library.save_queue(&queue).unwrap();
        drop(library);
        let library = reopen(&path);

        let restored = library.saved_queue().unwrap().unwrap();
        assert_eq!(restored, queue);
        assert_eq!(restored.current_index(), 2);
        assert_eq!(
            restored.entries(),
            [song(1).id, song(2).id, song(3).id, song(4).id].map(SavedEntry::from)
        );
    }

    #[test]
    fn which_songs_autoplay_picked_survives_a_new_launch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        for n in 1..=5 {
            library.keep(&song(n)).unwrap();
        }
        let mut queue = saved(&[1, 2], 3, &[4, 5], 1_000);
        queue.history[1].autoplay = true;
        queue.current.autoplay = true;
        queue.upcoming[1].autoplay = true;

        library.save_queue(&queue).unwrap();
        drop(library);

        assert_eq!(reopen(&path).saved_queue().unwrap(), Some(queue));
    }

    #[test]
    fn a_later_write_replaces_the_queue_before_it() {
        let (library, _) = memory();
        for n in 1..=3 {
            library.keep(&song(n)).unwrap();
        }
        library.save_queue(&saved(&[1], 2, &[3], 1_000)).unwrap();

        library.save_queue(&saved(&[], 3, &[], 2_000)).unwrap();

        assert_eq!(
            library.saved_queue().unwrap(),
            Some(saved(&[], 3, &[], 2_000))
        );
    }

    #[test]
    fn songs_the_library_no_longer_keeps_are_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        for n in 1..=4 {
            library.keep(&song(n)).unwrap();
        }
        library.save_queue(&saved(&[1], 2, &[3, 4], 5_000)).unwrap();
        drop(library);
        forget(&path, &[1, 4]);

        let restored = reopen(&path).saved_queue().unwrap().unwrap();

        assert_eq!(restored, saved(&[], 2, &[3], 5_000));
        assert_eq!(restored.current_index(), 0);
    }

    #[test]
    fn a_queue_whose_current_song_is_gone_restores_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        for n in 1..=2 {
            library.keep(&song(n)).unwrap();
        }
        library.save_queue(&saved(&[], 2, &[1], 9_000)).unwrap();
        drop(library);
        forget(&path, &[2]);

        assert_eq!(reopen(&path).saved_queue().unwrap(), None);
    }

    #[test]
    fn an_empty_saved_queue_restores_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        library.keep(&song(1)).unwrap();
        assert_eq!(library.saved_queue().unwrap(), None);

        library.save_queue(&saved(&[], 1, &[], 900)).unwrap();
        drop(library);
        // The state row is kept, the songs are not: there is nothing to put
        // back.
        Connection::open(&path)
            .unwrap()
            .execute_batch("DELETE FROM saved_queue;")
            .unwrap();
        let library = reopen(&path);
        assert_eq!(library.saved_queue().unwrap(), None);

        library.save_queue(&saved(&[], 1, &[], 900)).unwrap();
        library.clear_saved_queue().unwrap();

        assert_eq!(library.saved_queue().unwrap(), None);
    }

    #[test]
    fn saved_rows_without_a_state_row_restore_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        library.keep(&song(1)).unwrap();
        library.save_queue(&saved(&[], 1, &[], 900)).unwrap();
        drop(library);
        // The songs are kept, the state is not: there is no position to start
        // at.
        Connection::open(&path)
            .unwrap()
            .execute_batch("DELETE FROM saved_queue_state;")
            .unwrap();

        assert_eq!(reopen(&path).saved_queue().unwrap(), None);
    }

    #[test]
    fn a_row_that_does_not_fit_restores_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        library.keep(&song(1)).unwrap();
        library.save_queue(&saved(&[], 1, &[], 900)).unwrap();
        drop(library);
        // A second current song: the roles no longer tell one place.
        Connection::open(&path)
            .unwrap()
            .execute_batch(&format!(
                "INSERT INTO saved_queue (position, track_id, role)
                 VALUES (1, '{}', 'current');",
                Uuid::from_u128(1)
            ))
            .unwrap();

        assert_eq!(reopen(&path).saved_queue().unwrap(), None);
    }
}
