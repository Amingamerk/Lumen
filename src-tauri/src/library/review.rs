//! The review list: the imported songs matching could not place well, and what
//! the user decides about them.

use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use super::matches::{self, IMPORTED};
use super::{Library, LibraryError, Match, MatchScores, sql_int, tracks};
use crate::catalog::{
    Candidate, MAX_SLICE, ReviewRow, ReviewSlice, SourceKind, SourceRef, Track, TrackRow,
};

/// Below either of these, an automatic match is doubtful.
#[derive(Debug, Clone, Copy)]
pub struct ReviewLimits {
    pub min_duration: f64,
    pub min_overall: f64,
}

/// The doubtful matches (part 0), then the songs without a match (part 1), one
/// row for each Track.
fn listed() -> String {
    format!(
        "WITH refs AS (
            SELECT s.track_id, s.source_id FROM {IMPORTED} i
            JOIN track_sources s ON s.track_id = i.track_id AND s.kind = 'spotify'
        ), listed AS (
            SELECT r.track_id, 0 AS part, m.to_kind, m.to_id, m.to_title, m.to_artists, m.to_duration_ms
            FROM refs r
            JOIN matches m ON m.from_kind = 'spotify' AND m.from_id = r.source_id
            WHERE m.manual = 0 AND m.to_kind IN ('youtube', 'soundcloud') AND (
                (m.duration_score > 0 AND m.duration_score < ?1) OR m.overall_score < ?2
            )
            UNION ALL
            SELECT r.track_id, 1, NULL, NULL, NULL, NULL, NULL
            FROM refs r
            JOIN spotify_unmatched u ON u.source_id = r.source_id
            WHERE NOT EXISTS (
                SELECT 1 FROM track_sources s
                JOIN matches m ON m.from_kind = s.kind AND m.from_id = s.source_id
                WHERE s.track_id = r.track_id
            )
        )"
    )
}

/// The Spotify ids of an imported song.
fn spotify_ids(conn: &Connection, track: Uuid) -> Result<Vec<String>, LibraryError> {
    let mut ask = conn
        .prepare("SELECT source_id FROM track_sources WHERE track_id = ?1 AND kind = 'spotify'")?;
    let ids = ask.query_map([track.to_string()], |row| row.get(0))?;
    Ok(ids.collect::<Result<_, _>>()?)
}

impl Library {
    /// Whether matching has yet to have its turn with the song.
    pub fn spotify_waiting(&self, track: Uuid) -> Result<bool, LibraryError> {
        let waiting = self.conn().query_row(
            "SELECT EXISTS (
                SELECT 1 FROM track_sources s
                WHERE s.track_id = ?1 AND s.kind = 'spotify'
                AND s.source_id NOT IN (SELECT source_id FROM spotify_unmatched)
             ) AND NOT EXISTS (
                SELECT 1 FROM track_sources s
                JOIN matches m ON m.from_kind = s.kind AND m.from_id = s.source_id
                WHERE s.track_id = ?1
             )",
            [track.to_string()],
            |row| row.get(0),
        )?;
        Ok(waiting)
    }

    /// What a match of the imported song plays under the id `video`, if one
    /// does.
    pub fn match_ref(&self, track: Uuid, video: &str) -> Result<Option<SourceRef>, LibraryError> {
        let kind: Option<String> = self
            .conn()
            .query_row(
                "SELECT m.to_kind FROM track_sources s
                 JOIN matches m ON m.from_kind = s.kind AND m.from_id = s.source_id
                 WHERE s.track_id = ?1 AND s.kind = 'spotify' AND m.to_id = ?2
                 AND m.to_kind <> 'spotify'",
                params![track.to_string(), video],
                |row| row.get(0),
            )
            .optional()?;
        Ok(kind.and_then(|kind| {
            Some(SourceRef {
                kind: tracks::kind_of(&kind)?,
                id: video.to_owned(),
            })
        }))
    }

    /// Takes the match with `video`, the one shown for the song, as the right
    /// one.
    pub fn accept_match(&self, track: Uuid, shown: &SourceRef) -> Result<(), LibraryError> {
        let video = &shown.id;
        let accepted = self.conn().execute(
            "UPDATE matches SET manual = 1
             WHERE from_kind = 'spotify' AND to_kind = ?3 AND to_id = ?2
             AND from_id IN (
                SELECT source_id FROM track_sources WHERE track_id = ?1 AND kind = 'spotify'
             )",
            params![track.to_string(), video, tracks::kind_name(shown.kind)],
        )?;
        match accepted {
            0 => Err(LibraryError::NotImported),
            _ => Ok(()),
        }
    }

    /// Makes `item`, a YouTube Music song, what plays the imported song,
    /// whatever matching says.
    pub fn correct_match(&self, track: Uuid, item: &Track) -> Result<(), LibraryError> {
        let video = item
            .sources
            .iter()
            .find(|source| source.kind == SourceKind::YouTube)
            .ok_or(LibraryError::NotImported)?;
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let ids = spotify_ids(&tx, track)?;
        if ids.is_empty() {
            return Err(LibraryError::NotImported);
        }
        for id in ids {
            tx.execute(
                "DELETE FROM matches WHERE from_kind = 'spotify' AND from_id = ?1",
                [&id],
            )?;
            let chosen = Match {
                from: SourceRef {
                    kind: SourceKind::Spotify,
                    id: id.clone(),
                },
                to: video.clone(),
                // The user's word, not a measurement.
                scores: MatchScores {
                    artist: 100.0,
                    title: 100.0,
                    duration: 100.0,
                    overall: 100.0,
                },
            };
            matches::keep(&tx, &chosen, Some(item))?;
            tx.execute(
                "UPDATE matches SET manual = 1 WHERE from_kind = 'spotify' AND from_id = ?1",
                [&id],
            )?;
            tx.execute("DELETE FROM spotify_unmatched WHERE source_id = ?1", [&id])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Leaves the imported song to Spotify: what matched it goes, and matching
    /// never places it again. Each of its Spotify ids is kept as a match to
    /// itself that the user settled, which gives it nothing else to play from.
    pub fn keep_spotify(&self, track: Uuid) -> Result<(), LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let ids = spotify_ids(&tx, track)?;
        if ids.is_empty() {
            return Err(LibraryError::NotImported);
        }
        for id in ids {
            tx.execute(
                "DELETE FROM matches WHERE from_kind = 'spotify' AND from_id = ?1",
                [&id],
            )?;
            tx.execute(
                "INSERT INTO matches
                    (from_kind, from_id, to_kind, to_id,
                     artist_score, title_score, duration_score, overall_score, manual)
                 VALUES ('spotify', ?1, 'spotify', ?1, 100, 100, 100, 100, 1)",
                [&id],
            )?;
            tx.execute("DELETE FROM spotify_unmatched WHERE source_id = ?1", [&id])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Whether the user chose Spotify's own version of the song.
    pub fn kept_on_spotify(&self, track: Uuid) -> Result<bool, LibraryError> {
        let kept = self.conn().query_row(
            "SELECT EXISTS (
                SELECT 1 FROM track_sources s
                JOIN matches m ON m.from_kind = s.kind AND m.from_id = s.source_id
                WHERE s.track_id = ?1 AND s.kind = 'spotify' AND m.to_kind = 'spotify'
             )",
            [track.to_string()],
            |row| row.get(0),
        )?;
        Ok(kept)
    }

    /// Some consecutive rows of the review list: the doubtful matches, then the
    /// songs without one, each part by title.
    pub fn review_slice(
        &self,
        limits: ReviewLimits,
        offset: usize,
        limit: usize,
    ) -> Result<ReviewSlice, LibraryError> {
        let conn = self.conn();
        let total: i64 = conn.query_row(
            &format!("{} SELECT COUNT(DISTINCT track_id) FROM listed", listed()),
            params![limits.min_duration, limits.min_overall],
            |row| row.get(0),
        )?;
        let mut ask = conn.prepare(&format!(
            "{} SELECT l.track_id, MIN(l.part), l.to_id, l.to_title, l.to_artists,
                    l.to_duration_ms, l.to_kind
             FROM listed l JOIN tracks t ON t.id = l.track_id
             GROUP BY l.track_id
             ORDER BY 2, t.title COLLATE NOCASE, l.track_id
             LIMIT ?3 OFFSET ?4",
            listed()
        ))?;
        let found: Vec<(String, Option<Candidate>)> = ask
            .query_map(
                params![
                    limits.min_duration,
                    limits.min_overall,
                    sql_int(limit.min(MAX_SLICE)),
                    sql_int(offset)
                ],
                |row| {
                    let video: Option<String> = row.get(2)?;
                    let title: Option<String> = row.get(3)?;
                    let artists: Option<String> = row.get(4)?;
                    let duration_ms: Option<u32> = row.get(5)?;
                    let kind: Option<String> = row.get(6)?;
                    let source = kind.and_then(|kind| tracks::kind_of(&kind));
                    let candidate = video.zip(source).map(|(video, source)| Candidate {
                        source,
                        video,
                        title: title.unwrap_or_default(),
                        artists: artists
                            .and_then(|text| serde_json::from_str(&text).ok())
                            .unwrap_or_default(),
                        duration_ms: duration_ms.unwrap_or(0),
                    });
                    Ok((row.get(0)?, candidate))
                },
            )?
            .collect::<Result<_, _>>()?;
        let found: Vec<(Uuid, Option<Candidate>)> = found
            .into_iter()
            .filter_map(|(id, candidate)| Uuid::parse_str(&id).ok().map(|id| (id, candidate)))
            .collect();
        let ids: Vec<Uuid> = found.iter().map(|(id, _)| *id).collect();
        let held = tracks::find_many(&conn, &ids)?;
        let rows = found
            .into_iter()
            .filter_map(|(id, candidate)| {
                held.get(&id).map(|track| ReviewRow {
                    track: TrackRow::from(track),
                    candidate,
                })
            })
            .collect();
        Ok(ReviewSlice {
            total: usize::try_from(total).unwrap_or(0),
            offset,
            tracks: rows,
        })
    }
}

#[cfg(test)]
#[path = "review_tests.rs"]
mod tests;
