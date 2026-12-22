//! The match cache: which YouTube (or SoundCloud) item plays a Spotify song, and
//! how sure the match was. With it, what matching has learned of each imported
//! song and which songs still wait.

use std::sync::atomic::Ordering;

use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use super::{Library, LibraryError, soundcloud, tracks};
use crate::catalog::{SourceRef, Track};

/// How well a candidate fit, each part from 0 to 100.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MatchScores {
    pub artist: f64,
    pub title: f64,
    pub duration: f64,
    /// What the weights made of the three.
    pub overall: f64,
}

/// What Spotify's track metadata says of a song, looked up once.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpotifyMeta {
    pub isrc: Option<String>,
    pub explicit: bool,
}

/// An imported song that has no match yet and has not been given up on.
#[derive(Debug, Clone, PartialEq)]
pub struct Waiting {
    pub spotify_id: String,
    pub track: Track,
    /// Its ISRC has been searched for, with no single hit.
    pub isrc_missed: bool,
}

/// A song of one service, and the playable item that stands in for it.
#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub from: SourceRef,
    pub to: SourceRef,
    pub scores: MatchScores,
}

/// Joins a row of `track_sources s` to its match.
pub(super) const MATCH_OF_SOURCE: &str =
    "JOIN matches m ON m.from_kind = s.kind AND m.from_id = s.source_id";

/// Every place an imported song has, to order them by: the liked songs in their
/// list's order, then those of the playlists, playlist by playlist. A song can
/// have several.
pub(super) const PLACES: &str = "(
    SELECT track_id, 0 AS part, -run AS first, position AS second, rowid AS third
    FROM spotify_likes
    UNION ALL
    SELECT e.track_id, 1, p.rowid, e.position, 0
    FROM playlist_entries e JOIN playlists p ON p.id = e.playlist_id
)";

/// The imported songs, each once: the liked ones, and those with a Spotify ref
/// that a playlist holds.
///
/// `CROSS JOIN` and the `+` make SQLite look up each entry's refs by its Track.
/// Left to choose, it reads every Spotify ref for every entry.
pub(super) const IMPORTED: &str = "(
    SELECT track_id FROM spotify_likes
    UNION
    SELECT e.track_id FROM playlist_entries e
    CROSS JOIN track_sources p ON p.track_id = e.track_id AND +p.kind = 'spotify'
)";

/// The places (`l`, with the song's Spotify ref `s`) of the songs still waiting:
/// neither matched nor given up on.
pub(super) fn waiting() -> String {
    format!(
        "FROM {PLACES} l
         JOIN track_sources s ON s.track_id = l.track_id AND s.kind = 'spotify'
         WHERE NOT EXISTS (
             SELECT 1 FROM matches m WHERE m.from_kind = s.kind AND m.from_id = s.source_id
         )
         AND s.source_id NOT IN (SELECT source_id FROM spotify_unmatched)"
    )
}

/// Whether any song of [`waiting`] has yet to be looked up, asked from the
/// song's side so that the first one ends it: [`PLACES`] is listed whole before
/// its first row. A song in any of those places counts.
///
/// `INDEXED BY` (the index of the primary key) walks the songs by their ids.
/// Where all are Spotify's, SQLite would read the table instead, in import order
/// and so past every song looked up so far.
const LOOKUPS_PENDING: &str = "SELECT EXISTS (
    SELECT 1 FROM track_sources s INDEXED BY sqlite_autoindex_track_sources_1
    WHERE s.kind = 'spotify'
    AND s.source_id NOT IN (SELECT source_id FROM spotify_isrc)
    AND NOT EXISTS (
        SELECT 1 FROM matches m WHERE m.from_kind = s.kind AND m.from_id = s.source_id
    )
    AND s.source_id NOT IN (SELECT source_id FROM spotify_unmatched)
    AND (
        EXISTS (SELECT 1 FROM spotify_likes l WHERE l.track_id = s.track_id)
        OR EXISTS (
            SELECT 1 FROM playlist_entries e JOIN playlists p ON p.id = e.playlist_id
            WHERE e.track_id = s.track_id
        )
    )
)";

/// How many of the imported songs have a match, and how many there are. One the
/// user keeps on Spotify has none.
fn progress_sql() -> String {
    format!(
        "SELECT COUNT(*) FILTER (WHERE EXISTS (
            SELECT 1 FROM track_sources s {MATCH_OF_SOURCE}
            WHERE s.track_id = i.track_id AND s.kind = 'spotify' AND m.to_kind <> 'spotify'
         )), COUNT(*)
         FROM {IMPORTED} i"
    )
}

/// The song of a queue's next row.
pub(super) fn waiting_song(
    conn: &Connection,
    spotify_id: String,
    track_id: &str,
    isrc_missed: bool,
) -> Result<Option<Waiting>, LibraryError> {
    // An id Lumen did not write would be the same one again and again.
    let id = Uuid::parse_str(track_id).map_err(|e| LibraryError::Corrupt(e.to_string()))?;
    Ok(tracks::find(conn, id)?.map(|track| Waiting {
        spotify_id,
        track,
        isrc_missed,
    }))
}

/// Writes a match by the matching queue, all in one atomic insert-if-absent:
/// the first one saved for a song stays. A later save of another kind is
/// dropped by the same rule, so an on-demand save cannot replace one the
/// queue saved a moment earlier, and one the user settled by hand stays.
pub(super) fn keep(
    conn: &Connection,
    found: &Match,
    item: Option<&Track>,
) -> Result<(), LibraryError> {
    let artists = item.map(|item| serde_json::to_string(&item.artists).unwrap_or_default());
    conn.execute(
        "INSERT INTO matches
            (from_kind, from_id, to_kind, to_id,
             artist_score, title_score, duration_score, overall_score,
             to_title, to_artists, to_duration_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT(from_kind, from_id) DO NOTHING",
        params![
            tracks::kind_name(found.from.kind),
            found.from.id,
            tracks::kind_name(found.to.kind),
            found.to.id,
            found.scores.artist,
            found.scores.title,
            found.scores.duration,
            found.scores.overall,
            item.map(|item| &item.title),
            artists,
            item.map(|item| item.duration_ms),
        ],
    )?;
    Ok(())
}

/// For a song about to enter a playlist that no import has brought, such as a
/// search hit: keeps an empty lookup for its Spotify ref, so the import's
/// sign-in is neither asked about it nor kept for it. Matching goes by its title
/// and artists.
pub(super) fn skip_lookup_unless_imported(
    conn: &Connection,
    track: Uuid,
) -> Result<(), LibraryError> {
    let none = SpotifyMeta::default();
    conn.execute(
        "INSERT OR IGNORE INTO spotify_isrc (source_id, isrc, explicit)
         SELECT source_id, ?2, ?3 FROM track_sources
         WHERE track_id = ?1 AND kind = 'spotify'
         AND NOT EXISTS (SELECT 1 FROM spotify_likes WHERE track_id = ?1)
         AND NOT EXISTS (SELECT 1 FROM playlist_entries WHERE track_id = ?1)
         AND NOT EXISTS (SELECT 1 FROM spotify_staging WHERE track_id = ?1)",
        params![track.to_string(), none.isrc, none.explicit],
    )?;
    Ok(())
}

/// Lets the songs passed over for their failures have their tries again.
pub(super) fn retry_passed_over(conn: &Connection) -> Result<(), LibraryError> {
    conn.execute("DELETE FROM spotify_unmatched WHERE passed_over", [])?;
    conn.execute("UPDATE spotify_tries SET failures = 0", [])?;
    Ok(())
}

/// Where the Matches a Search would make wait for their rows to be kept. It is
/// of this run only.
fn offers_table(conn: &Connection) -> Result<(), LibraryError> {
    conn.execute_batch(
        "CREATE TEMP TABLE IF NOT EXISTS offered_matches (
            from_id TEXT PRIMARY KEY, to_kind TEXT, to_id TEXT,
            artist_score REAL, title_score REAL, duration_score REAL, overall_score REAL,
            to_title TEXT, to_artists TEXT, to_duration_ms INTEGER
         )",
    )?;
    Ok(())
}

/// Makes the Match offered for the Spotify song `from_id`, if it is one with
/// `to` and the song has none yet. Says whether it did.
pub(super) fn keep_offered(
    conn: &Connection,
    from_id: &str,
    to: &SourceRef,
) -> Result<bool, LibraryError> {
    offers_table(conn)?;
    let kept = conn.execute(
        "INSERT INTO matches
            (from_kind, from_id, to_kind, to_id,
             artist_score, title_score, duration_score, overall_score,
             to_title, to_artists, to_duration_ms)
         SELECT 'spotify', from_id, to_kind, to_id,
             artist_score, title_score, duration_score, overall_score,
             to_title, to_artists, to_duration_ms
         FROM offered_matches WHERE from_id = ?1 AND to_kind = ?2 AND to_id = ?3
         ON CONFLICT(from_kind, from_id) DO NOTHING",
        params![from_id, tracks::kind_name(to.kind), to.id],
    )?;
    Ok(kept > 0)
}

impl Library {
    /// Takes what the Search on show measured between the Spotify song of a row
    /// and its stream, with what that stream's hit said. Nothing is a Match
    /// until the row is kept; each call replaces the offers of the view before
    /// it, and one of an older `revision` than that changes nothing.
    pub fn offer_matches(
        &self,
        revision: u64,
        offers: &[(Match, Track)],
    ) -> Result<(), LibraryError> {
        let mut conn = self.conn();
        // Read and written under the connection's lock.
        if revision < self.offered_at.load(Ordering::SeqCst) {
            return Ok(());
        }
        let tx = conn.transaction()?;
        offers_table(&tx)?;
        tx.execute("DELETE FROM offered_matches", [])?;
        for (found, item) in offers {
            tx.execute(
                "INSERT OR REPLACE INTO offered_matches
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    found.from.id,
                    tracks::kind_name(found.to.kind),
                    found.to.id,
                    found.scores.artist,
                    found.scores.title,
                    found.scores.duration,
                    found.scores.overall,
                    item.title,
                    serde_json::to_string(&item.artists).unwrap_or_default(),
                    item.duration_ms,
                ],
            )?;
        }
        tx.commit()?;
        self.offered_at.store(revision, Ordering::SeqCst);
        Ok(())
    }

    /// Keeps `found`, unless the song already has a match: the first one
    /// saved stays, whatever its kind.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn keep_match(&self, found: &Match) -> Result<(), LibraryError> {
        keep(&self.conn(), found, None)
    }

    /// As [`Self::keep_match`], with what the found item's row said.
    pub fn keep_found(&self, found: &Match, item: &Track) -> Result<(), LibraryError> {
        keep(&self.conn(), found, Some(item))
    }

    /// What is kept for `from`.
    pub fn match_for(&self, from: &SourceRef) -> Result<Option<Match>, LibraryError> {
        let row = self
            .conn()
            .query_row(
                "SELECT to_kind, to_id, artist_score, title_score, duration_score, overall_score
                 FROM matches WHERE from_kind = ?1 AND from_id = ?2",
                params![tracks::kind_name(from.kind), from.id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        MatchScores {
                            artist: row.get(2)?,
                            title: row.get(3)?,
                            duration: row.get(4)?,
                            overall: row.get(5)?,
                        },
                    ))
                },
            )
            .optional()?;
        // A kind this Lumen does not know came from a newer one: no match.
        Ok(row.and_then(|(kind, id, scores)| {
            Some(Match {
                from: from.clone(),
                to: SourceRef {
                    kind: tracks::kind_of(&kind)?,
                    id,
                },
                scores,
            })
        }))
    }

    /// The next song to match: the liked songs in the order their list shows
    /// them, then the playlists'.
    #[cfg(any(test, feature = "test-support"))]
    pub fn next_to_match(&self) -> Result<Option<Waiting>, LibraryError> {
        let conn = self.conn();
        let next: Option<(String, String, bool)> = conn
            .query_row(
                &format!(
                    "SELECT s.source_id, l.track_id, COALESCE(
                        (SELECT isrc_missed FROM spotify_tries t WHERE t.source_id = s.source_id), 0)
                     {}
                     ORDER BY l.part, l.first, l.second, l.third LIMIT 1",
                    waiting()
                ),
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((spotify_id, id, isrc_missed)) = next else {
            return Ok(None);
        };
        waiting_song(&conn, spotify_id, &id, isrc_missed)
    }

    /// The song `track`, if matching has yet to have its turn with it.
    pub fn song_to_match(&self, track: Uuid) -> Result<Option<Waiting>, LibraryError> {
        let conn = self.conn();
        let next: Option<(String, bool)> = conn
            .query_row(
                "SELECT s.source_id, COALESCE(
                    (SELECT isrc_missed FROM spotify_tries t WHERE t.source_id = s.source_id), 0)
                 FROM track_sources s
                 WHERE s.track_id = ?1 AND s.kind = 'spotify'
                 AND s.source_id NOT IN (SELECT source_id FROM spotify_unmatched)
                 AND NOT EXISTS (
                    SELECT 1 FROM track_sources o
                    JOIN matches m ON m.from_kind = o.kind AND m.from_id = o.source_id
                    WHERE o.track_id = ?1
                 )
                 LIMIT 1",
                [track.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((spotify_id, isrc_missed)) = next else {
            return Ok(None);
        };
        waiting_song(&conn, spotify_id, &track.to_string(), isrc_missed)
    }

    /// Remembers that the song's ISRC search gave no single hit, so it is not
    /// made again.
    pub fn keep_isrc_miss(&self, spotify_id: &str) -> Result<(), LibraryError> {
        self.conn().execute(
            "INSERT INTO spotify_tries (source_id, isrc_missed) VALUES (?1, 1)
             ON CONFLICT(source_id) DO UPDATE SET isrc_missed = 1",
            [spotify_id],
        )?;
        Ok(())
    }

    /// Counts a request for the song that gave no usable answer, and gives how
    /// many there have been.
    pub fn count_failed_match(&self, spotify_id: &str) -> Result<usize, LibraryError> {
        let failures: i64 = self.conn().query_row(
            "INSERT INTO spotify_tries (source_id, failures) VALUES (?1, 1)
             ON CONFLICT(source_id) DO UPDATE SET failures = failures + 1
             RETURNING failures",
            [spotify_id],
            |row| row.get(0),
        )?;
        Ok(usize::try_from(failures).unwrap_or(0))
    }

    /// Gives up on the song until the next import, because asking about it keeps
    /// failing.
    pub fn pass_over_matching(&self, spotify_id: &str) -> Result<(), LibraryError> {
        self.conn().execute(
            "INSERT OR IGNORE INTO spotify_unmatched (source_id, passed_over) VALUES (?1, 1)",
            [spotify_id],
        )?;
        Ok(())
    }

    /// Remembers that no match was found, so the song is not searched again.
    pub fn give_up_matching(&self, spotify_id: &str) -> Result<(), LibraryError> {
        self.conn().execute(
            "INSERT OR IGNORE INTO spotify_unmatched (source_id) VALUES (?1)",
            [spotify_id],
        )?;
        Ok(())
    }

    /// The next song YouTube Music had nothing for that has yet to be searched
    /// on SoundCloud, in the order of [`Self::next_to_match`]. One passed over
    /// for its failures has not had YouTube Music's answer.
    pub fn next_soundcloud_search(&self) -> Result<Option<Waiting>, LibraryError> {
        let conn = self.conn();
        let next: Option<(String, String)> = conn
            .query_row(
                &format!(
                    "SELECT s.source_id, l.track_id FROM {PLACES} l
                     JOIN track_sources s ON s.track_id = l.track_id AND s.kind = 'spotify'
                     JOIN spotify_unmatched u ON u.source_id = s.source_id
                     WHERE u.passed_over = 0 AND u.soundcloud_tried = 0 AND NOT EXISTS (
                        SELECT 1 FROM track_sources s {MATCH_OF_SOURCE}
                        WHERE s.track_id = l.track_id
                     )
                     ORDER BY l.part, l.first, l.second, l.third LIMIT 1"
                ),
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((spotify_id, id)) = next else {
            return Ok(None);
        };
        waiting_song(&conn, spotify_id, &id, true)
    }

    /// Counts a SoundCloud search for the song that gave no usable answer, and
    /// gives how many there have been. A song settled meanwhile (corrected by
    /// hand) counts as done: `usize::MAX`.
    pub fn count_failed_soundcloud(&self, spotify_id: &str) -> Result<usize, LibraryError> {
        let failures: Option<i64> = self
            .conn()
            .query_row(
                "UPDATE spotify_unmatched SET soundcloud_failures = soundcloud_failures + 1
                 WHERE source_id = ?1 RETURNING soundcloud_failures",
                [spotify_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(failures.map_or(usize::MAX, |n| usize::try_from(n).unwrap_or(0)))
    }

    /// Remembers that SoundCloud is not to be asked about the song again.
    pub fn end_soundcloud_search(&self, spotify_id: &str) -> Result<(), LibraryError> {
        self.conn().execute(
            "UPDATE spotify_unmatched SET soundcloud_tried = 1 WHERE source_id = ?1",
            [spotify_id],
        )?;
        Ok(())
    }

    /// As [`Self::keep_found`], for a song that had been given up on. The search
    /// that found it said it can be played.
    pub fn keep_soundcloud_match(&self, found: &Match, item: &Track) -> Result<(), LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        keep(&tx, found, Some(item))?;
        soundcloud::clear_mark(&tx, &found.to.id)?;
        tx.execute(
            "DELETE FROM spotify_unmatched WHERE source_id = ?1",
            [&found.from.id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Gives up on every Spotify song there is, matched or not yet.
    pub fn give_up_all_matching(&self) -> Result<(), LibraryError> {
        self.conn().execute(
            "INSERT OR IGNORE INTO spotify_unmatched (source_id, soundcloud_tried)
             SELECT source_id, 1 FROM track_sources WHERE kind = 'spotify'",
            [],
        )?;
        Ok(())
    }

    /// How many imported songs have a match, and how many there are.
    pub fn match_progress(&self) -> Result<(usize, usize), LibraryError> {
        self.scanned();
        let (matched, total): (i64, i64) = self
            .conn()
            .query_row(&progress_sql(), [], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let count = |n: i64| usize::try_from(n).unwrap_or(0);
        Ok((count(matched), count(total)))
    }

    /// The liked songs to queue, in their list's order: the ones that have had
    /// their turn, matched or given up on (which the player passes over), and
    /// with `every` also those still waiting.
    pub fn spotify_queue(&self, every: bool) -> Result<Vec<Uuid>, LibraryError> {
        let conn = self.conn();
        let mut ask = conn.prepare(&format!(
            "SELECT track_id FROM spotify_likes
             WHERE ?1 OR track_id NOT IN (SELECT l.track_id {})
             ORDER BY run DESC, position, rowid",
            waiting()
        ))?;
        let ids: Vec<String> = ask
            .query_map([every], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(ids
            .iter()
            .filter_map(|id| Uuid::parse_str(id).ok())
            .collect())
    }

    /// Whether matching has given up on the song.
    #[cfg(any(test, feature = "test-support"))]
    pub fn spotify_given_up(&self, spotify_id: &str) -> bool {
        self.conn()
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM spotify_unmatched WHERE source_id = ?1)",
                [spotify_id],
                |row| row.get(0),
            )
            .unwrap()
    }

    pub fn spotify_meta(&self, spotify_id: &str) -> Result<Option<SpotifyMeta>, LibraryError> {
        let meta = self
            .conn()
            .query_row(
                "SELECT isrc, explicit FROM spotify_isrc WHERE source_id = ?1",
                [spotify_id],
                |row| {
                    Ok(SpotifyMeta {
                        isrc: row.get(0)?,
                        explicit: row.get(1)?,
                    })
                },
            )
            .optional()?;
        Ok(meta)
    }

    /// Keeps what Spotify said of a song, for good, and gives its Track the
    /// ISRC.
    pub fn keep_spotify_meta(
        &self,
        spotify_id: &str,
        meta: &SpotifyMeta,
    ) -> Result<(), LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO spotify_isrc (source_id, isrc, explicit)
             VALUES (?1, ?2, ?3)",
            params![spotify_id, meta.isrc, meta.explicit],
        )?;
        tx.execute(
            "UPDATE tracks SET isrc = COALESCE(?2, isrc) WHERE id IN (
                SELECT track_id FROM track_sources
                WHERE kind = 'spotify' AND source_id = ?1
             )",
            params![spotify_id, meta.isrc],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Whether a song still waiting to be matched has not been looked up.
    pub fn spotify_lookups_pending(&self) -> Result<bool, LibraryError> {
        let pending = self
            .conn()
            .query_row(LOOKUPS_PENDING, [], |row| row.get(0))?;
        Ok(pending)
    }
}

#[cfg(test)]
#[path = "matches_tests.rs"]
mod tests;
