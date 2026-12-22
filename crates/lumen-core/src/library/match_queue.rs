//! The songs that wait for matching, read a batch at a time. Finding them means
//! reading every imported song, so that is done once per batch, and each song of
//! a batch is only checked again by its id when its turn comes. A write that can
//! put another song in front ends the batch.

use std::collections::VecDeque;

use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use super::matches::{MATCH_OF_SOURCE, PLACES, waiting, waiting_song};
use super::{Library, LibraryError, Waiting, sql_int};

/// How many songs one read of the library gives.
const BATCH: usize = 50;

/// Counts, for this connection, the writes after which a batch may no longer be
/// the front of its queue: songs that arrive or wait again (`places`), and songs
/// YouTube Music had nothing for, which then wait for SoundCloud (`unmatched`).
const WATCH: &str = "
    CREATE TEMP TABLE match_queue_changes (places INTEGER NOT NULL, unmatched INTEGER NOT NULL);
    INSERT INTO match_queue_changes VALUES (0, 0);
    CREATE TEMP TRIGGER match_queue_like_added AFTER INSERT ON main.spotify_likes
        BEGIN UPDATE match_queue_changes SET places = places + 1; END;
    CREATE TEMP TRIGGER match_queue_like_moved AFTER UPDATE ON main.spotify_likes
        BEGIN UPDATE match_queue_changes SET places = places + 1; END;
    CREATE TEMP TRIGGER match_queue_entry_added AFTER INSERT ON main.playlist_entries
        BEGIN UPDATE match_queue_changes SET places = places + 1; END;
    CREATE TEMP TRIGGER match_queue_entry_moved AFTER UPDATE ON main.playlist_entries
        BEGIN UPDATE match_queue_changes SET places = places + 1; END;
    CREATE TEMP TRIGGER match_queue_ref_added AFTER INSERT ON main.track_sources
        WHEN NEW.kind = 'spotify'
        BEGIN UPDATE match_queue_changes SET places = places + 1; END;
    CREATE TEMP TRIGGER match_queue_ref_moved AFTER UPDATE ON main.track_sources
        BEGIN UPDATE match_queue_changes SET places = places + 1; END;
    CREATE TEMP TRIGGER match_queue_match_gone AFTER DELETE ON main.matches
        BEGIN UPDATE match_queue_changes SET places = places + 1; END;
    CREATE TEMP TRIGGER match_queue_match_changed AFTER UPDATE ON main.matches
        BEGIN UPDATE match_queue_changes SET places = places + 1; END;
    CREATE TEMP TRIGGER match_queue_waits_again AFTER DELETE ON main.spotify_unmatched
        BEGIN UPDATE match_queue_changes SET places = places + 1; END;
    CREATE TEMP TRIGGER match_queue_given_up AFTER INSERT ON main.spotify_unmatched
        BEGIN UPDATE match_queue_changes SET unmatched = unmatched + 1; END;
    CREATE TEMP TRIGGER match_queue_search_again
        AFTER UPDATE OF passed_over, soundcloud_tried ON main.spotify_unmatched
        WHEN NEW.passed_over = 0 AND NEW.soundcloud_tried = 0
        BEGIN UPDATE match_queue_changes SET unmatched = unmatched + 1; END;
";

/// Sets the counting up on the library's own connection, once it has its schema.
pub(super) fn watch(conn: &Connection) -> Result<(), LibraryError> {
    conn.execute_batch(WATCH)?;
    Ok(())
}

/// Which of matching's two queues.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MatchQueue {
    /// Songs that have not had their turn.
    YouTube,
    /// Songs YouTube Music had nothing for, not yet searched on SoundCloud.
    SoundCloud,
}

/// How far a run of matching has come in one [`MatchQueue`].
#[derive(Debug, Default)]
pub struct WaitingCursor {
    /// The count of changes the batch was read at. `None` before the first read.
    read_at: Option<i64>,
    /// Spotify id and Track id, in the queue's order.
    batch: VecDeque<(String, String)>,
    /// The batch reaches the end of the queue.
    last: bool,
}

impl MatchQueue {
    fn changes_sql(self) -> &'static str {
        match self {
            Self::YouTube => "SELECT places FROM temp.match_queue_changes",
            Self::SoundCloud => "SELECT places + unmatched FROM temp.match_queue_changes",
        }
    }

    /// Every waiting place, in the queue's order.
    fn all_sql(self) -> String {
        let from = match self {
            Self::YouTube => waiting(),
            Self::SoundCloud => format!(
                "FROM {PLACES} l
                 JOIN track_sources s ON s.track_id = l.track_id AND s.kind = 'spotify'
                 JOIN spotify_unmatched u ON u.source_id = s.source_id
                 WHERE u.passed_over = 0 AND u.soundcloud_tried = 0 AND NOT EXISTS (
                    SELECT 1 FROM track_sources s {MATCH_OF_SOURCE}
                    WHERE s.track_id = l.track_id
                 )"
            ),
        };
        format!(
            "SELECT s.source_id, l.track_id {from}
             ORDER BY l.part, l.first, l.second, l.third"
        )
    }

    /// Whether the song `?1` of the Track `?2` still waits, and if so whether
    /// its ISRC has been searched for.
    fn still_sql(self) -> String {
        const PLACED: &str = "(
            EXISTS (SELECT 1 FROM spotify_likes WHERE track_id = ?2)
            OR EXISTS (
                SELECT 1 FROM playlist_entries e JOIN playlists p ON p.id = e.playlist_id
                WHERE e.track_id = ?2
            )
        )";
        let waits = match self {
            Self::YouTube => "NOT EXISTS (
                    SELECT 1 FROM matches m WHERE m.from_kind = s.kind AND m.from_id = s.source_id
                )
                AND s.source_id NOT IN (SELECT source_id FROM spotify_unmatched)"
                .to_owned(),
            Self::SoundCloud => format!(
                "EXISTS (
                    SELECT 1 FROM spotify_unmatched u WHERE u.source_id = s.source_id
                    AND u.passed_over = 0 AND u.soundcloud_tried = 0
                )
                AND NOT EXISTS (
                    SELECT 1 FROM track_sources s {MATCH_OF_SOURCE} WHERE s.track_id = ?2
                )"
            ),
        };
        let missed = match self {
            Self::YouTube => {
                "COALESCE(
                    (SELECT isrc_missed FROM spotify_tries t WHERE t.source_id = s.source_id), 0)"
            }
            Self::SoundCloud => "1",
        };
        format!(
            "SELECT {missed} FROM track_sources s
             WHERE s.kind = 'spotify' AND s.source_id = ?1 AND s.track_id = ?2
             AND {PLACED} AND {waits}"
        )
    }
}

fn front(
    conn: &Connection,
    queue: MatchQueue,
    cursor: &mut WaitingCursor,
) -> Result<Option<Waiting>, LibraryError> {
    while let Some((spotify_id, track_id)) = cursor.batch.front() {
        if let Some(song) = still_waiting(conn, queue, spotify_id, track_id)? {
            return Ok(Some(song));
        }
        cursor.batch.pop_front();
    }
    Ok(None)
}

/// The song `spotify_id` of the Track `track_id`, if it waits in `queue`.
fn still_waiting(
    conn: &Connection,
    queue: MatchQueue,
    spotify_id: &str,
    track_id: &str,
) -> Result<Option<Waiting>, LibraryError> {
    let still: Option<bool> = conn
        .prepare_cached(&queue.still_sql())?
        .query_row(params![spotify_id, track_id], |row| row.get(0))
        .optional()?;
    let Some(isrc_missed) = still else {
        return Ok(None);
    };
    waiting_song(conn, spotify_id.to_owned(), track_id, isrc_missed)
}

impl Library {
    /// The song of the Track `track`, if it waits in `queue`, wherever in it.
    pub fn waiting_in(
        &self,
        queue: MatchQueue,
        track: Uuid,
    ) -> Result<Option<Waiting>, LibraryError> {
        let conn = self.conn();
        let track = track.to_string();
        let mut ask = conn.prepare_cached(
            "SELECT source_id FROM track_sources WHERE track_id = ?1 AND kind = 'spotify'",
        )?;
        let ids = ask.query_map([&track], |row| row.get::<_, String>(0))?;
        for spotify_id in ids {
            if let Some(song) = still_waiting(&conn, queue, &spotify_id?, &track)? {
                return Ok(Some(song));
            }
        }
        Ok(None)
    }

    /// The next song of `queue`. It stays the next one until it has been
    /// settled, or another has come in front of it.
    pub fn next_waiting(
        &self,
        queue: MatchQueue,
        cursor: &mut WaitingCursor,
    ) -> Result<Option<Waiting>, LibraryError> {
        let conn = self.conn();
        let changes: i64 = conn.query_row(queue.changes_sql(), [], |row| row.get(0))?;
        if cursor.read_at != Some(changes) {
            *cursor = WaitingCursor::default();
        }
        if let Some(song) = front(&conn, queue, cursor)? {
            return Ok(Some(song));
        }
        if cursor.read_at.is_some() && cursor.last {
            return Ok(None);
        }
        self.scanned();
        let mut ask = conn.prepare_cached(&queue.all_sql())?;
        let mut rows = ask.query([])?;
        // A song with several places is taken at its first.
        let mut seen = std::collections::HashSet::new();
        cursor.last = true;
        while let Some(row) = rows.next()? {
            let spotify_id: String = row.get(0)?;
            if seen.contains(&spotify_id) {
                continue;
            }
            if cursor.batch.len() == sql_int(BATCH) as usize {
                cursor.last = false;
                break;
            }
            seen.insert(spotify_id.clone());
            cursor.batch.push_back((spotify_id, row.get(1)?));
        }
        cursor.read_at = Some(changes);
        front(&conn, queue, cursor)
    }
}
