//! The pacing history of the Spotify safety gate, kept between launches. The
//! gate writes it as one text and reads it back; it holds times and a reason,
//! nothing about the account.

use rusqlite::OptionalExtension;

use super::{Library, LibraryError};

impl Library {
    /// The history as it was last saved, if it ever was.
    pub fn spotify_gate(&self) -> Result<Option<String>, LibraryError> {
        let history = self
            .conn()
            .query_row("SELECT history FROM spotify_gate WHERE id = 1", [], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(history)
    }

    pub fn save_spotify_gate(&self, history: &str) -> Result<(), LibraryError> {
        self.conn().execute(
            "INSERT INTO spotify_gate (id, history) VALUES (1, ?1)
             ON CONFLICT (id) DO UPDATE SET history = excluded.history",
            [history],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    use crate::library::testing::{library_at, reopen, song};

    #[test]
    fn the_gate_history_is_kept_between_launches_and_replaced_by_a_newer_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        assert_eq!(library.spotify_gate().unwrap(), None);

        library.save_spotify_gate("first").unwrap();
        library.save_spotify_gate("second").unwrap();
        drop(library);

        assert_eq!(
            reopen(&path).spotify_gate().unwrap().as_deref(),
            Some("second")
        );
    }

    #[test]
    fn a_version_12_library_gains_the_gate_history_and_keeps_its_likes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        library.like(&song(1)).unwrap();
        drop(library);
        Connection::open(&path)
            .unwrap()
            .execute_batch(
                "DROP TABLE spotify_gate; DROP TABLE radios; DROP TABLE saved_queue;
                 DROP TABLE saved_queue_state; ALTER TABLE playlists DROP COLUMN played_at;
                 ALTER TABLE playlist_entries DROP COLUMN added_at;
                 DROP TABLE youtube_likes; DROP TABLE youtube_import;
                 DROP TABLE youtube_staging; DROP TABLE youtube_queue;
                 DROP INDEX playlists_by_youtube;
                 ALTER TABLE playlists DROP COLUMN youtube_id;
                 ALTER TABLE playlists DROP COLUMN marker;
                 DROP TABLE left_out_playlists;
                 DROP TABLE removed_playlist_entries; DROP TABLE ignored_playlists;
                 ALTER TABLE playlists DROP COLUMN hidden;
                 ALTER TABLE playlists DROP COLUMN locally_renamed;
                 ALTER TABLE spotify_queue DROP COLUMN marker;
                 ALTER TABLE soundcloud_queue DROP COLUMN marker;
                 PRAGMA user_version = 12;",
            )
            .unwrap();

        let library = reopen(&path);

        library.save_spotify_gate("kept").unwrap();
        assert_eq!(library.spotify_gate().unwrap().as_deref(), Some("kept"));
        assert_eq!(library.liked_count().unwrap(), 1);
    }

    #[test]
    fn a_history_that_cannot_be_read_is_an_error_not_an_empty_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        Connection::open(&path)
            .unwrap()
            .execute_batch("DROP TABLE spotify_gate;")
            .unwrap();

        assert!(library.spotify_gate().is_err());
        assert!(library.save_spotify_gate("x").is_err());
    }
}
