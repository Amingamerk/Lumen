//! Local playlists: named lists of Tracks the user puts together. An entry is a
//! place in a playlist, so the same Track can be there more than once.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::Serialize;
use uuid::Uuid;

use super::update::{ListedPlaylist, PlaylistKey, cover_id};
use super::{Library, LibraryError, matches, tracks};
use crate::catalog::{MAX_SLICE, SourceKind, Track, TrackSlice};

/// A playlist as the sidebar and its page show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistSummary {
    pub id: String,
    pub name: String,
    pub track_count: usize,
    /// The length of all its entries together.
    pub duration_ms: u64,
    /// How many of its entries have no known length, so `duration_ms` falls
    /// short of the real total.
    pub without_length: usize,
    /// What the playlist's cover is asked for under: the id of its own picture,
    /// else of the first of its songs that has one.
    pub cover_track: Option<Uuid>,
    /// The service it was imported from. Here it is edited like any other
    /// playlist, and nothing is sent back to the service.
    pub imported_from: Option<SourceKind>,
}

/// An imported playlist the user deleted, so no update brings it back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IgnoredPlaylist {
    pub kind: SourceKind,
    /// The id the service knows it by.
    pub remote_id: String,
    /// The name it had when it was deleted.
    pub name: String,
    /// When it was deleted, in Unix milliseconds.
    pub ignored_at: u64,
}

/// A name as it is kept: trimmed, and never empty.
fn clean(name: &str) -> Result<String, LibraryError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(LibraryError::BlankName);
    }
    Ok(name.to_owned())
}

fn exists(conn: &Connection, id: &str) -> Result<bool, LibraryError> {
    Ok(conn
        .query_row("SELECT 1 FROM playlists WHERE id = ?1", [id], |_| Ok(()))
        .optional()?
        .is_some())
}

fn require(conn: &Connection, id: &str) -> Result<(), LibraryError> {
    if exists(conn, id)? {
        Ok(())
    } else {
        Err(LibraryError::NoPlaylist { id: id.to_owned() })
    }
}

fn count_entries(conn: &Connection, id: &str) -> Result<usize, LibraryError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM playlist_entries WHERE playlist_id = ?1",
        [id],
        |row| row.get(0),
    )?;
    Ok(usize::try_from(count).unwrap_or(0))
}

/// The service and the id there of an imported playlist, with its name here.
/// `None` for a playlist of the user's own.
pub(super) fn origin(
    conn: &Connection,
    id: &str,
) -> Result<Option<(SourceKind, String, String)>, LibraryError> {
    let found = conn
        .query_row(
            "SELECT CASE WHEN spotify_id IS NOT NULL THEN 'spotify'
                         WHEN soundcloud_id IS NOT NULL THEN 'soundcloud'
                         WHEN youtube_id IS NOT NULL THEN 'youtube' END,
                    COALESCE(spotify_id, soundcloud_id, youtube_id), name
             FROM playlists WHERE id = ?1",
            [id],
            |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?;
    let Some((kind, remote_id, name)) = found else {
        return Err(LibraryError::NoPlaylist { id: id.to_owned() });
    };
    Ok(kind
        .and_then(|kind| tracks::kind_of(&kind))
        .zip(remote_id)
        .map(|(kind, remote_id)| (kind, remote_id, name)))
}

/// Whether the user deleted the playlist `remote_id` of `kind`.
fn is_ignored(conn: &Connection, kind: SourceKind, remote_id: &str) -> Result<bool, LibraryError> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM ignored_playlists WHERE kind = ?1 AND remote_id = ?2",
            params![tracks::kind_name(kind), remote_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Puts the Track at the end of the playlist and gives its position.
fn append(
    tx: &Transaction<'_>,
    id: &str,
    track: &Track,
    added_at: Option<u64>,
) -> Result<usize, LibraryError> {
    let track_id = tracks::ensure(tx, track)?;
    append_stored(tx, id, track_id, added_at)
}

/// Like `append`, for a Track already stored under `track_id`.
fn append_stored(
    tx: &Transaction<'_>,
    id: &str,
    track_id: Uuid,
    added_at: Option<u64>,
) -> Result<usize, LibraryError> {
    let position = count_entries(tx, id)?;
    tx.execute(
        "INSERT INTO playlist_entries (playlist_id, position, track_id, added_at)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            id,
            super::sql_int(position),
            track_id.to_string(),
            added_at.map(super::sql_int),
        ],
    )?;
    Ok(position)
}

/// Where the own picture of the playlist with this cover id comes from.
pub(super) fn cover_url(conn: &Connection, cover: Uuid) -> Result<Option<String>, LibraryError> {
    let url = conn
        .query_row(
            "SELECT cover_url FROM playlists WHERE cover_id = ?1",
            [cover.to_string()],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?;
    Ok(url.flatten())
}

/// Makes the local copy of the playlist `listed` by `kind`, or brings it up to
/// date in place, with the songs staged for it in their order. `staging` is the
/// `FROM` and `WHERE` that pick those songs, with the service's id as `?2`.
/// Gives the local id.
///
/// Only adds: a song the playlist already holds stays where it is, and one the
/// user took out stays out. The songs it has not seen go after the others. A
/// name the user gave it, and whether it is hidden, are kept. A playlist the
/// user deleted is not written at all.
pub(super) fn replace_playlist(
    tx: &Transaction<'_>,
    kind: SourceKind,
    listed: ListedPlaylist<'_>,
    staging: &'static str,
) -> Result<String, LibraryError> {
    let column = match kind {
        SourceKind::Spotify => "spotify_id",
        SourceKind::SoundCloud => "soundcloud_id",
        SourceKind::YouTube => "youtube_id",
    };
    let id = PlaylistKey {
        kind,
        remote_id: listed.service_id,
    }
    .local_id();
    if is_ignored(tx, kind, listed.service_id)? {
        return Ok(id);
    }
    tx.execute(
        &format!(
            "INSERT INTO playlists (id, name, {column}, cover_id, cover_url, marker)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET
                name = CASE WHEN playlists.locally_renamed = 1
                            THEN playlists.name ELSE excluded.name END,
                cover_id = excluded.cover_id,
                cover_url = excluded.cover_url, marker = excluded.marker"
        ),
        params![
            id,
            listed.name,
            listed.service_id,
            cover_id(listed.cover_url),
            listed.cover_url,
            listed.marker
        ],
    )?;
    // A playlist that has been read is no longer one that was left out.
    tx.execute(
        "DELETE FROM left_out_playlists WHERE playlist_id = ?1",
        [&id],
    )?;
    let held = count_entries(tx, &id)?;
    // Left out items leave gaps in the staged places; entries have none.
    tx.execute(
        &format!(
            "INSERT INTO playlist_entries (playlist_id, position, track_id)
             SELECT ?1, ?3 + ROW_NUMBER() OVER (ORDER BY position) - 1, track_id
             {staging}
               AND track_id NOT IN (SELECT track_id FROM playlist_entries WHERE playlist_id = ?1)
               AND track_id NOT IN
                   (SELECT track_id FROM removed_playlist_entries WHERE playlist_id = ?1)"
        ),
        params![id, listed.service_id, super::sql_int(held)],
    )?;
    Ok(id)
}

const PLAYLIST_HAS_SOURCE: &str = "CASE
        WHEN p.spotify_id IS NOT NULL THEN ?1 = 'spotify'
        WHEN p.soundcloud_id IS NOT NULL THEN ?1 = 'soundcloud'
        WHEN p.youtube_id IS NOT NULL THEN ?1 = 'youtube'
        ELSE EXISTS (
            SELECT 1 FROM playlist_entries pe
            WHERE pe.playlist_id = p.id
              AND (
                  EXISTS (
                      SELECT 1 FROM track_sources ts
                      WHERE ts.track_id = pe.track_id AND ts.kind = ?1
                  )
                  OR EXISTS (
                      SELECT 1 FROM track_sources ts
                      JOIN matches m ON m.from_kind = ts.kind AND m.from_id = ts.source_id
                      WHERE ts.track_id = pe.track_id AND m.to_kind = ?1
                  )
              )
        )
    END";

const SUMMARY: &str = "SELECT p.id, p.name, COUNT(e.id), COALESCE(SUM(t.duration_ms), 0),
            COALESCE(p.cover_id,
             (SELECT c.id FROM playlist_entries ce JOIN tracks c ON c.id = ce.track_id
               WHERE ce.playlist_id = p.id AND c.artwork_url IS NOT NULL
               ORDER BY ce.position LIMIT 1)),
            CASE WHEN p.spotify_id IS NOT NULL THEN 'spotify'
                 WHEN p.soundcloud_id IS NOT NULL THEN 'soundcloud'
                 WHEN p.youtube_id IS NOT NULL THEN 'youtube' END,
            COUNT(CASE WHEN e.id IS NOT NULL AND COALESCE(t.duration_ms, 0) = 0 THEN 1 END)
     FROM playlists p
     LEFT JOIN playlist_entries e ON e.playlist_id = p.id
     LEFT JOIN tracks t ON t.id = e.track_id";

fn summary_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<PlaylistSummary> {
    Ok(PlaylistSummary {
        id: row.get(0)?,
        name: row.get(1)?,
        track_count: usize::try_from(row.get::<_, i64>(2)?).unwrap_or(0),
        duration_ms: u64::try_from(row.get::<_, i64>(3)?).unwrap_or(0),
        without_length: usize::try_from(row.get::<_, i64>(6)?).unwrap_or(0),
        cover_track: row
            .get::<_, Option<String>>(4)?
            .and_then(|id| Uuid::parse_str(&id).ok()),
        imported_from: row
            .get::<_, Option<String>>(5)?
            .and_then(|kind| tracks::kind_of(&kind)),
    })
}

fn summary(conn: &Connection, id: &str) -> Result<PlaylistSummary, LibraryError> {
    conn.query_row(
        &format!("{SUMMARY} WHERE p.id = ?1 GROUP BY p.id"),
        [id],
        summary_of,
    )
    .optional()?
    .ok_or_else(|| LibraryError::NoPlaylist { id: id.to_owned() })
}

impl Library {
    /// Makes an empty playlist after the others.
    pub fn create_playlist(&self, name: &str) -> Result<PlaylistSummary, LibraryError> {
        let name = clean(name)?;
        let id = Uuid::new_v4().to_string();
        let conn = self.conn();
        conn.execute(
            "INSERT INTO playlists (id, name) VALUES (?1, ?2)",
            params![id, name],
        )?;
        summary(&conn, &id)
    }

    /// Makes a playlist under an id of its own, holding `tracks`. Used to fill a
    /// throwaway library with sample data.
    pub fn create_playlist_with(
        &self,
        id: &str,
        name: &str,
        tracks: &[Track],
    ) -> Result<PlaylistSummary, LibraryError> {
        let name = clean(name)?;
        let now = self.now_ms();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO playlists (id, name) VALUES (?1, ?2)",
            params![id, name],
        )?;
        for track in tracks {
            append(&tx, id, track, Some(now))?;
        }
        tx.commit()?;
        summary(&conn, id)
    }

    /// Renames a playlist. Giving it the name it has changes nothing.
    pub fn rename_playlist(&self, id: &str, name: &str) -> Result<PlaylistSummary, LibraryError> {
        let name = clean(name)?;
        let conn = self.conn();
        require(&conn, id)?;
        // A name chosen here is kept when a service lists the playlist again.
        conn.execute(
            "UPDATE playlists SET name = ?2, locally_renamed = 1 WHERE id = ?1 AND name <> ?2",
            params![id, name],
        )?;
        summary(&conn, id)
    }

    /// Removes the playlist and its entries. The Tracks, likes and history stay.
    /// An imported playlist is also remembered as ignored, so no update brings
    /// it back.
    pub fn delete_playlist(&self, id: &str) -> Result<(), LibraryError> {
        let now = super::sql_int(self.now_ms());
        let mut conn = self.conn();
        require(&conn, id)?;
        let tx = conn.transaction()?;
        if let Some((kind, remote_id, name)) = origin(&tx, id)? {
            tx.execute(
                "INSERT OR REPLACE INTO ignored_playlists (kind, remote_id, name, ignored_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![tracks::kind_name(kind), remote_id, name, now],
            )?;
        }
        tx.execute("DELETE FROM playlists WHERE id = ?1", [id])?;
        tx.execute(
            "DELETE FROM left_out_playlists WHERE playlist_id = ?1",
            [id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn has_playlist(&self, id: &str) -> Result<bool, LibraryError> {
        exists(&self.conn(), id)
    }

    /// Every playlist that is not hidden, in the order they were made.
    pub fn playlists(&self) -> Result<Vec<PlaylistSummary>, LibraryError> {
        let conn = self.conn();
        let mut ask = conn.prepare(&format!(
            "{SUMMARY} WHERE p.hidden = 0 GROUP BY p.id ORDER BY p.rowid"
        ))?;
        let all = ask.query_map([], summary_of)?.collect::<Result<_, _>>()?;
        Ok(all)
    }

    /// Every playlist, the hidden ones too, in the order they were made.
    pub fn playlists_including_hidden(&self) -> Result<Vec<PlaylistSummary>, LibraryError> {
        let conn = self.conn();
        let mut ask = conn.prepare(&format!("{SUMMARY} GROUP BY p.id ORDER BY p.rowid"))?;
        let all = ask.query_map([], summary_of)?.collect::<Result<_, _>>()?;
        Ok(all)
    }

    /// The hidden playlists, in the order they were made.
    pub fn hidden_playlists(&self) -> Result<Vec<PlaylistSummary>, LibraryError> {
        let conn = self.conn();
        let mut ask = conn.prepare(&format!(
            "{SUMMARY} WHERE p.hidden = 1 GROUP BY p.id ORDER BY p.rowid"
        ))?;
        let all = ask.query_map([], summary_of)?.collect::<Result<_, _>>()?;
        Ok(all)
    }

    /// Hides the playlist from the sidebar, the Library, Home and Discover, or
    /// shows it again. Updates leave the choice as it is.
    pub fn set_playlist_hidden(&self, id: &str, hidden: bool) -> Result<(), LibraryError> {
        let conn = self.conn();
        let changed = conn.execute(
            "UPDATE playlists SET hidden = ?2 WHERE id = ?1",
            params![id, hidden],
        )?;
        if changed == 0 {
            return Err(LibraryError::NoPlaylist { id: id.to_owned() });
        }
        Ok(())
    }

    /// The imported playlists the user deleted, the latest first.
    pub fn ignored_playlists(&self) -> Result<Vec<IgnoredPlaylist>, LibraryError> {
        let conn = self.conn();
        let mut ask = conn.prepare(
            "SELECT kind, remote_id, name, ignored_at FROM ignored_playlists
             ORDER BY ignored_at DESC, rowid DESC",
        )?;
        let rows: Vec<(String, String, String, i64)> = ask
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|(kind, remote_id, name, at)| {
                Some(IgnoredPlaylist {
                    kind: tracks::kind_of(&kind)?,
                    remote_id,
                    name,
                    ignored_at: u64::try_from(at).unwrap_or(0),
                })
            })
            .collect())
    }

    /// Lets updates import the playlist again. Whether it was ignored.
    pub fn unignore_playlist(
        &self,
        kind: SourceKind,
        remote_id: &str,
    ) -> Result<bool, LibraryError> {
        let removed = self.conn().execute(
            "DELETE FROM ignored_playlists WHERE kind = ?1 AND remote_id = ?2",
            params![tracks::kind_name(kind), remote_id],
        )?;
        Ok(removed > 0)
    }

    /// Records that `id` was played now, so Home can offer recently played
    /// playlists as quick picks. An unknown id is ignored.
    pub fn mark_playlist_played(&self, id: &str) -> Result<(), LibraryError> {
        let now = super::sql_int(self.now_ms());
        self.conn().execute(
            "UPDATE playlists SET played_at = ?2 WHERE id = ?1",
            params![id, now],
        )?;
        Ok(())
    }

    /// Up to `limit` playlists, narrowed to `source` when given, in the order
    /// they were made.
    pub(crate) fn playlists_for(
        &self,
        source: Option<SourceKind>,
        limit: usize,
    ) -> Result<Vec<PlaylistSummary>, LibraryError> {
        let conn = self.conn();
        match source {
            None => {
                let mut ask = conn.prepare_cached(&format!(
                    "{SUMMARY} WHERE p.hidden = 0 GROUP BY p.id ORDER BY p.rowid LIMIT ?1"
                ))?;
                let found = ask
                    .query_map([super::sql_int(limit)], summary_of)?
                    .collect::<Result<_, _>>()?;
                Ok(found)
            }
            Some(kind) => {
                let mut ask = conn.prepare_cached(&format!(
                    "{SUMMARY} WHERE p.hidden = 0 AND {PLAYLIST_HAS_SOURCE}
                     GROUP BY p.id ORDER BY p.rowid LIMIT ?2"
                ))?;
                let found = ask
                    .query_map(
                        params![tracks::kind_name(kind), super::sql_int(limit)],
                        summary_of,
                    )?
                    .collect::<Result<_, _>>()?;
                Ok(found)
            }
        }
    }

    /// When each playlist that has been played last was, in Unix milliseconds.
    pub(crate) fn playlists_played_at(&self) -> Result<HashMap<String, u64>, LibraryError> {
        let conn = self.conn();
        let mut ask =
            conn.prepare_cached("SELECT id, played_at FROM playlists WHERE played_at IS NOT NULL")?;
        let found = ask
            .query_map([], |row| {
                let at: i64 = row.get(1)?;
                Ok((row.get(0)?, u64::try_from(at).unwrap_or(0)))
            })?
            .collect::<Result<_, _>>()?;
        Ok(found)
    }

    /// Up to `limit` playlists that have been played, the latest first,
    /// narrowed to `source` when given.
    pub(super) fn played_playlists_for(
        &self,
        source: Option<SourceKind>,
        limit: usize,
    ) -> Result<Vec<PlaylistSummary>, LibraryError> {
        let conn = self.conn();
        match source {
            None => {
                let mut ask = conn.prepare_cached(&format!(
                    "{SUMMARY} WHERE p.hidden = 0 AND p.played_at IS NOT NULL
                     GROUP BY p.id ORDER BY p.played_at DESC, p.rowid DESC LIMIT ?1"
                ))?;
                let found = ask
                    .query_map([super::sql_int(limit)], summary_of)?
                    .collect::<Result<_, _>>()?;
                Ok(found)
            }
            Some(kind) => {
                let mut ask = conn.prepare_cached(&format!(
                    "{SUMMARY} WHERE p.hidden = 0 AND p.played_at IS NOT NULL
                     AND {PLAYLIST_HAS_SOURCE}
                     GROUP BY p.id ORDER BY p.played_at DESC, p.rowid DESC LIMIT ?2"
                ))?;
                let found = ask
                    .query_map(
                        params![tracks::kind_name(kind), super::sql_int(limit)],
                        summary_of,
                    )?
                    .collect::<Result<_, _>>()?;
                Ok(found)
            }
        }
    }

    #[cfg(test)]
    pub fn playlist(&self, id: &str) -> Result<PlaylistSummary, LibraryError> {
        summary(&self.conn(), id)
    }

    /// Puts `track` at the end of the playlist, storing it first. The same
    /// Track added again is a second entry. Gives its position.
    pub fn add_to_playlist(&self, id: &str, track: &Track) -> Result<usize, LibraryError> {
        let now = self.now_ms();
        let mut conn = self.conn();
        require(&conn, id)?;
        let tx = conn.transaction()?;
        let track_id = tracks::ensure(&tx, track)?;
        matches::skip_lookup_unless_imported(&tx, track_id)?;
        let position = append_stored(&tx, id, track_id, Some(now))?;
        // A song put back is wanted again: updates may add it too.
        tx.execute(
            "DELETE FROM removed_playlist_entries WHERE playlist_id = ?1 AND track_id = ?2",
            params![id, track_id.to_string()],
        )?;
        tx.commit()?;
        Ok(position)
    }

    /// Takes out the entry at `position`, if it still holds `track_id`: the
    /// list may have changed since the caller looked. The entries after it move
    /// up. Whether anything was removed.
    pub fn remove_from_playlist(
        &self,
        id: &str,
        position: usize,
        track_id: Uuid,
    ) -> Result<bool, LibraryError> {
        let mut conn = self.conn();
        require(&conn, id)?;
        let tx = conn.transaction()?;
        let at = super::sql_int(position);
        let removed = tx.execute(
            "DELETE FROM playlist_entries
             WHERE playlist_id = ?1 AND position = ?2 AND track_id = ?3",
            params![id, at, track_id.to_string()],
        )?;
        if removed > 0 {
            tx.execute(
                "UPDATE playlist_entries SET position = position - 1
                 WHERE playlist_id = ?1 AND position > ?2",
                params![id, at],
            )?;
            // From an imported playlist, the last of a song is remembered as
            // taken out, so an update does not put it back.
            if origin(&tx, id)?.is_some() {
                tx.execute(
                    "INSERT OR IGNORE INTO removed_playlist_entries (playlist_id, track_id)
                     SELECT ?1, ?2 WHERE NOT EXISTS (
                        SELECT 1 FROM playlist_entries WHERE playlist_id = ?1 AND track_id = ?2)",
                    params![id, track_id.to_string()],
                )?;
            }
        }
        tx.commit()?;
        Ok(removed > 0)
    }

    /// Moves the entry at `from`, if it still holds `track_id`, to the place
    /// `to`; the entries between make room. Whether anything moved: not when the
    /// list has moved on, `to` is no place of it, or the entry is already there.
    pub fn move_playlist_entry(
        &self,
        id: &str,
        from: usize,
        to: usize,
        track_id: Uuid,
    ) -> Result<bool, LibraryError> {
        let mut conn = self.conn();
        require(&conn, id)?;
        let tx = conn.transaction()?;
        let held = super::sql_int(count_entries(&tx, id)?);
        let (from, to) = (super::sql_int(from), super::sql_int(to));
        if from == to || to >= held {
            return Ok(false);
        }
        let entry: Option<i64> = tx
            .query_row(
                "SELECT id FROM playlist_entries
                 WHERE playlist_id = ?1 AND position = ?2 AND track_id = ?3",
                params![id, from, track_id.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        let Some(entry) = entry else {
            return Ok(false);
        };
        if from < to {
            tx.execute(
                "UPDATE playlist_entries SET position = position - 1
                 WHERE playlist_id = ?1 AND position > ?2 AND position <= ?3",
                params![id, from, to],
            )?;
        } else {
            tx.execute(
                "UPDATE playlist_entries SET position = position + 1
                 WHERE playlist_id = ?1 AND position >= ?3 AND position < ?2",
                params![id, from, to],
            )?;
        }
        tx.execute(
            "UPDATE playlist_entries SET position = ?2 WHERE id = ?1",
            params![entry, to],
        )?;
        tx.commit()?;
        Ok(true)
    }

    /// How many entries the playlist holds.
    pub fn playlist_entry_count(&self, id: &str) -> Result<usize, LibraryError> {
        let conn = self.conn();
        require(&conn, id)?;
        count_entries(&conn, id)
    }

    /// Every Track of the playlist by id, in its order, repeats included.
    pub fn playlist_track_ids(&self, id: &str) -> Result<Vec<Uuid>, LibraryError> {
        let conn = self.conn();
        require(&conn, id)?;
        let mut ask = conn.prepare_cached(
            "SELECT track_id FROM playlist_entries WHERE playlist_id = ?1 ORDER BY position",
        )?;
        let ids = ask
            .query_map([id], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids
            .iter()
            .filter_map(|id| Uuid::parse_str(id).ok())
            .collect())
    }

    /// Up to `limit` entries from `offset`, in the playlist's order.
    pub fn playlist_slice(
        &self,
        id: &str,
        offset: usize,
        limit: usize,
    ) -> Result<TrackSlice, LibraryError> {
        let conn = self.conn();
        require(&conn, id)?;
        let mut ask = conn.prepare_cached(
            "SELECT track_id, added_at FROM playlist_entries WHERE playlist_id = ?1
             ORDER BY position LIMIT ?2 OFFSET ?3",
        )?;
        let entries: Vec<(String, Option<i64>)> = ask
            .query_map(
                params![
                    id,
                    super::sql_int(limit.min(MAX_SLICE)),
                    super::sql_int(offset)
                ],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?
            .collect::<Result<_, _>>()?;
        let (ids, added_at): (Vec<Uuid>, Vec<Option<i64>>) = entries
            .iter()
            .filter_map(|(track, added_at)| {
                Uuid::parse_str(track).ok().map(|uuid| (uuid, *added_at))
            })
            .unzip();
        let rows = tracks::find_rows(&conn, &ids)?
            .into_iter()
            .zip(added_at)
            .filter_map(|(found, added_at)| {
                found.map(|mut row| {
                    row.added_at = added_at.and_then(|ts| u64::try_from(ts).ok());
                    row
                })
            })
            .collect();
        Ok(TrackSlice {
            total: count_entries(&conn, id)?,
            offset,
            tracks: rows,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use uuid::Uuid;

    use crate::library::testing::{START_MS, library_at, memory, reopen, song};
    use crate::library::update::ListedPlaylist;
    use crate::library::{EndReason, LibraryError, Listed, SpotifyPlaylist};

    #[test]
    fn a_playlist_row_says_when_its_song_was_added() {
        let dir = tempfile::tempdir().unwrap();
        let (library, clock) = library_at(&dir.path().join("lumen.db"));
        let playlist = library.create_playlist("Dated").unwrap();
        library.add_to_playlist(&playlist.id, &song(1)).unwrap();
        clock.advance(Duration::from_secs(60));
        library.add_to_playlist(&playlist.id, &song(2)).unwrap();

        let slice = library.playlist_slice(&playlist.id, 0, 10).unwrap();

        let added: Vec<_> = slice.tracks.iter().map(|row| row.added_at).collect();
        assert_eq!(added, [Some(START_MS), Some(START_MS + 60_000)]);
    }

    #[test]
    fn a_playlist_is_covered_by_its_first_song_with_a_picture() {
        let (library, _) = memory();
        let playlist = library.create_playlist("Covers").unwrap();
        assert_eq!(playlist.cover_track, None);
        library.add_to_playlist(&playlist.id, &song(1)).unwrap();
        let mut drawn = song(2);
        drawn.artwork_url = Some("https://i.ytimg.com/vi/b/hq720.jpg".to_owned());
        library.add_to_playlist(&playlist.id, &drawn).unwrap();
        let mut later = song(3);
        later.artwork_url = Some("https://i.ytimg.com/vi/c/hq720.jpg".to_owned());
        library.add_to_playlist(&playlist.id, &later).unwrap();

        let summary = library.playlists().unwrap();

        assert_eq!(summary[0].cover_track, Some(drawn.id));
    }

    use crate::catalog::{SourceKind, Track};
    use crate::library::{Library, SpotifyImport};

    fn spotify(name: &str) -> SpotifyPlaylist {
        SpotifyPlaylist {
            marker: None,
            spotify_id: "abc".to_owned(),
            name: name.to_owned(),
            cover_url: None,
        }
    }

    const FINISHED: SpotifyImport = SpotifyImport {
        run: 1,
        next_offset: 0,
        total: None,
        liked_done: true,
        list_offset: 0,
        list_done: true,
        found: 0,
        finished: true,
    };

    /// Reads the Spotify playlist "abc" as it is listed now, holding the songs
    /// `songs`, the way an update does. Its local id, unless the playlist is
    /// ignored and so is not read at all.
    fn read_spotify(library: &Library, name: &str, songs: &[u128]) -> Option<String> {
        library
            .queue_spotify_update(&[spotify(name)], FINISHED)
            .unwrap();
        let queued = library.next_spotify_playlist().unwrap()?;
        let songs: Vec<(usize, Track)> = songs.iter().map(|n| song(*n)).enumerate().collect();
        let (_, id) = library
            .store_spotify_entries(&queued, &songs, true, FINISHED)
            .unwrap();
        id
    }

    fn songs_of(library: &Library, id: &str) -> Vec<String> {
        let slice = library.playlist_slice(id, 0, 50).unwrap();
        slice.tracks.into_iter().map(|row| row.title).collect()
    }

    #[test]
    fn putting_back_a_song_under_another_id_clears_its_removal() {
        let (library, _) = memory();
        let id = read_spotify(&library, "Theirs", &[1, 2]).expect("written");
        assert!(library.remove_from_playlist(&id, 0, song(1).id).unwrap());
        let again = Track {
            id: Uuid::from_u128(99),
            ..song(1)
        };

        library.add_to_playlist(&id, &again).unwrap();

        let left: i64 = library
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM removed_playlist_entries WHERE playlist_id = ?1",
                [&id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn renaming_to_the_same_name_does_not_pin_it() {
        let (library, _) = memory();
        let playlist = library.create_playlist("Same").unwrap();

        library.rename_playlist(&playlist.id, " Same ").unwrap();

        let pinned: i64 = library
            .conn()
            .query_row(
                "SELECT locally_renamed FROM playlists WHERE id = ?1",
                [&playlist.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(pinned, 0);
    }

    #[test]
    fn an_imported_playlist_can_be_changed_here() {
        let (library, _) = memory();
        let id = read_spotify(&library, "Theirs", &[1, 2, 3]).expect("written");

        library.rename_playlist(&id, "Mine").unwrap();
        library.add_to_playlist(&id, &song(9)).unwrap();
        assert!(library.remove_from_playlist(&id, 0, song(1).id).unwrap());
        assert!(library.move_playlist_entry(&id, 1, 0, song(3).id).unwrap());

        let kept = library.playlist(&id).unwrap();
        assert_eq!((kept.name.as_str(), kept.track_count), ("Mine", 3));
        assert_eq!(songs_of(&library, &id), ["Song 3", "Song 2", "Song 9"]);
    }

    #[test]
    fn an_entry_moves_to_a_new_place_and_the_others_make_room() {
        let (library, _) = memory();
        let playlist = library.create_playlist("Order").unwrap();
        for n in 1..=4 {
            library.add_to_playlist(&playlist.id, &song(n)).unwrap();
        }
        let id = &playlist.id;

        assert!(library.move_playlist_entry(id, 0, 2, song(1).id).unwrap());
        assert_eq!(
            songs_of(&library, id),
            ["Song 2", "Song 3", "Song 1", "Song 4"]
        );
        assert!(library.move_playlist_entry(id, 3, 1, song(4).id).unwrap());
        assert_eq!(
            songs_of(&library, id),
            ["Song 2", "Song 4", "Song 3", "Song 1"]
        );

        // Nothing moves for a stale song, a place that is not there, or no move.
        assert!(!library.move_playlist_entry(id, 0, 1, song(9).id).unwrap());
        assert!(!library.move_playlist_entry(id, 0, 4, song(2).id).unwrap());
        assert!(!library.move_playlist_entry(id, 9, 0, song(2).id).unwrap());
        assert!(!library.move_playlist_entry(id, 1, 1, song(4).id).unwrap());
        assert_eq!(
            songs_of(&library, id),
            ["Song 2", "Song 4", "Song 3", "Song 1"]
        );
    }

    #[test]
    fn an_update_never_removes_songs_and_only_appends_new_ones() {
        let (library, _) = memory();
        let id = read_spotify(&library, "Theirs", &[1, 2, 3]).expect("written");
        library.add_to_playlist(&id, &song(9)).unwrap();
        library.move_playlist_entry(&id, 2, 0, song(3).id).unwrap();

        // Spotify dropped song 1, reordered the rest and has a new song 4.
        read_spotify(&library, "Theirs", &[4, 3, 2]).unwrap();

        assert_eq!(
            songs_of(&library, &id),
            ["Song 3", "Song 1", "Song 2", "Song 9", "Song 4"]
        );
        assert_eq!(library.playlist(&id).unwrap().track_count, 5);
    }

    #[test]
    fn a_song_taken_out_stays_out_until_it_is_added_again() {
        let (library, _) = memory();
        let id = read_spotify(&library, "Theirs", &[1, 2]).expect("written");
        assert!(library.remove_from_playlist(&id, 0, song(1).id).unwrap());

        read_spotify(&library, "Theirs", &[1, 2, 3]).unwrap();
        assert_eq!(songs_of(&library, &id), ["Song 2", "Song 3"]);

        library.add_to_playlist(&id, &song(1)).unwrap();
        library.remove_from_playlist(&id, 2, song(1).id).unwrap();
        library.add_to_playlist(&id, &song(1)).unwrap();
        read_spotify(&library, "Theirs", &[1, 2, 3, 4]).unwrap();
        assert_eq!(
            songs_of(&library, &id),
            ["Song 2", "Song 3", "Song 1", "Song 4"]
        );
    }

    #[test]
    fn a_name_the_user_chose_is_kept_by_updates() {
        let (library, _) = memory();
        let id = read_spotify(&library, "Theirs", &[1]).expect("written");
        read_spotify(&library, "Theirs, renamed there", &[1]).unwrap();
        assert_eq!(library.playlist(&id).unwrap().name, "Theirs, renamed there");

        library.rename_playlist(&id, "Mine").unwrap();
        read_spotify(&library, "Renamed again there", &[1, 2]).unwrap();

        assert_eq!(library.playlist(&id).unwrap().name, "Mine");
        // An update that finds the songs unchanged leaves it too.
        let listed = ListedPlaylist {
            service_id: "abc",
            name: "Third name",
            cover_url: Some("https://i.example/c.jpg"),
            marker: Some("m"),
        };
        library.execute_for_test("UPDATE playlists SET marker = 'm' WHERE id = 'spotify-abc'");
        let seen = library
            .see_listed_playlist(SourceKind::Spotify, listed)
            .unwrap();
        assert!(
            matches!(seen, Listed::Refreshed { renamed: false, .. }),
            "{seen:?}"
        );
        assert_eq!(library.playlist(&id).unwrap().name, "Mine");
    }

    #[test]
    fn a_hidden_playlist_leaves_every_list_and_stays_hidden_through_updates() {
        let (library, _) = memory();
        let id = read_spotify(&library, "Theirs", &[1]).expect("written");
        library.create_playlist("Own").unwrap();
        library.mark_playlist_played(&id).unwrap();

        library.set_playlist_hidden(&id, true).unwrap();

        let names = |lists: Vec<super::PlaylistSummary>| -> Vec<String> {
            lists.into_iter().map(|list| list.name).collect()
        };
        assert_eq!(names(library.playlists().unwrap()), ["Own"]);
        assert_eq!(names(library.playlists_for(None, 10).unwrap()), ["Own"]);
        let spotify_only = library
            .playlists_for(Some(SourceKind::Spotify), 10)
            .unwrap();
        assert!(spotify_only.is_empty());
        assert!(library.played_playlists_for(None, 10).unwrap().is_empty());
        assert_eq!(names(library.hidden_playlists().unwrap()), ["Theirs"]);
        assert_eq!(library.playlists_including_hidden().unwrap().len(), 2);

        read_spotify(&library, "Theirs", &[1, 2]).unwrap();
        assert_eq!(names(library.hidden_playlists().unwrap()), ["Theirs"]);
        assert_eq!(library.playlist(&id).unwrap().track_count, 2);

        library.set_playlist_hidden(&id, false).unwrap();
        assert_eq!(library.playlists().unwrap().len(), 2);
        assert!(library.hidden_playlists().unwrap().is_empty());
        assert!(matches!(
            library.set_playlist_hidden("nope", true),
            Err(LibraryError::NoPlaylist { .. })
        ));
    }

    #[test]
    fn deleting_an_imported_playlist_ignores_it_until_it_is_restored() {
        let (library, clock) = memory();
        let id = read_spotify(&library, "Theirs", &[1, 2]).expect("written");
        library.rename_playlist(&id, "Mine").unwrap();
        clock.advance(Duration::from_secs(5));

        library.delete_playlist(&id).unwrap();

        assert!(!library.has_playlist(&id).unwrap());
        let ignored = library.ignored_playlists().unwrap();
        assert_eq!(ignored.len(), 1);
        assert_eq!(
            (ignored[0].kind, ignored[0].remote_id.as_str()),
            (SourceKind::Spotify, "abc")
        );
        assert_eq!(ignored[0].name, "Mine");
        assert_eq!(ignored[0].ignored_at, START_MS + 5_000);

        // No update reads it, queues it or writes it.
        assert_eq!(read_spotify(&library, "Theirs", &[1, 2]), None);
        assert!(!library.has_playlist(&id).unwrap());
        let listed = ListedPlaylist {
            service_id: "abc",
            name: "Theirs",
            cover_url: None,
            marker: None,
        };
        assert!(matches!(
            library
                .see_listed_playlist(SourceKind::Spotify, listed)
                .unwrap(),
            Listed::Unchanged
        ));
        let import = library.begin_spotify_import().unwrap();
        library
            .store_spotify_list(&[(0, spotify("Theirs"))], import)
            .unwrap();
        assert!(library.next_spotify_playlist().unwrap().is_none());

        // Restored, the next update brings it back.
        assert!(
            library
                .unignore_playlist(SourceKind::Spotify, "abc")
                .unwrap()
        );
        assert!(
            !library
                .unignore_playlist(SourceKind::Spotify, "abc")
                .unwrap()
        );
        assert!(library.ignored_playlists().unwrap().is_empty());
        let back = read_spotify(&library, "Theirs", &[1, 2]).expect("written again");
        assert_eq!(back, id);
        assert_eq!(library.playlist(&id).unwrap().name, "Theirs");
    }

    #[test]
    fn deleting_a_playlist_of_your_own_ignores_nothing() {
        let (library, _) = memory();
        let own = library.create_playlist("Own").unwrap();

        library.delete_playlist(&own.id).unwrap();

        assert!(library.ignored_playlists().unwrap().is_empty());
    }

    #[test]
    fn positions_stay_in_order_after_a_removal() {
        let (library, _) = memory();
        let playlist = library.create_playlist("Night shift").unwrap();
        for n in 1..=4 {
            library.add_to_playlist(&playlist.id, &song(n)).unwrap();
        }

        let removed = library
            .remove_from_playlist(&playlist.id, 1, song(2).id)
            .unwrap();

        assert!(removed);
        let slice = library.playlist_slice(&playlist.id, 0, 10).unwrap();
        let titles: Vec<&str> = slice.tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["Song 1", "Song 3", "Song 4"]);
        assert_eq!(slice.total, 3);
        library.add_to_playlist(&playlist.id, &song(5)).unwrap();
        let again = library.playlist_slice(&playlist.id, 2, 10).unwrap();
        let titles: Vec<&str> = again.tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["Song 4", "Song 5"]);
    }

    #[test]
    fn a_playlist_counts_its_songs_without_a_length() {
        let (library, _) = memory();
        let playlist = library.create_playlist("Mixed").unwrap();
        let timed = crate::catalog::Track {
            duration_ms: 200_000,
            ..song(1)
        };
        let untimed = crate::catalog::Track {
            duration_ms: 0,
            ..song(2)
        };
        library.add_to_playlist(&playlist.id, &timed).unwrap();
        library.add_to_playlist(&playlist.id, &untimed).unwrap();

        let summary = library.playlist(&playlist.id).unwrap();

        assert_eq!(summary.duration_ms, 200_000);
        assert_eq!(summary.without_length, 1);
        assert_eq!(library.playlists().unwrap()[0].without_length, 1);
    }

    #[test]
    fn the_same_track_added_twice_is_two_entries() {
        let (library, _) = memory();
        let playlist = library.create_playlist("Loop").unwrap();

        assert_eq!(library.add_to_playlist(&playlist.id, &song(1)).unwrap(), 0);
        assert_eq!(library.add_to_playlist(&playlist.id, &song(1)).unwrap(), 1);

        let summary = library.playlist(&playlist.id).unwrap();
        assert_eq!(summary.track_count, 2);
        assert_eq!(summary.duration_ms, 400_000);
        // Taking one out leaves the other.
        assert!(
            library
                .remove_from_playlist(&playlist.id, 0, song(1).id)
                .unwrap()
        );
        let slice = library.playlist_slice(&playlist.id, 0, 10).unwrap();
        assert_eq!(slice.total, 1);
        assert_eq!(slice.tracks[0].id, song(1).id);
    }

    #[test]
    fn a_stale_removal_changes_nothing() {
        let (library, _) = memory();
        let playlist = library.create_playlist("Mix").unwrap();
        library.add_to_playlist(&playlist.id, &song(1)).unwrap();
        library.add_to_playlist(&playlist.id, &song(2)).unwrap();

        // Position 0 holds song 1, not song 2; and position 5 holds nothing.
        assert!(
            !library
                .remove_from_playlist(&playlist.id, 0, song(2).id)
                .unwrap()
        );
        assert!(
            !library
                .remove_from_playlist(&playlist.id, 5, song(2).id)
                .unwrap()
        );

        assert_eq!(library.playlist(&playlist.id).unwrap().track_count, 2);
    }

    #[test]
    fn playlists_and_their_order_survive_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        let first = library.create_playlist("First").unwrap();
        let second = library.create_playlist("Second").unwrap();
        library.add_to_playlist(&second.id, &song(1)).unwrap();
        library.add_to_playlist(&second.id, &song(2)).unwrap();
        library.rename_playlist(&first.id, "  Renamed ").unwrap();
        drop(library);

        let library = reopen(&path);

        let kept = library.playlists().unwrap();
        let names: Vec<(&str, usize)> = kept
            .iter()
            .map(|p| (p.name.as_str(), p.track_count))
            .collect();
        assert_eq!(names, [("Renamed", 0), ("Second", 2)]);
        let slice = library.playlist_slice(&second.id, 0, 10).unwrap();
        assert_eq!(slice.tracks[1].title, "Song 2");
    }

    #[test]
    fn deleting_a_playlist_keeps_tracks_likes_and_history() {
        let (library, _) = memory();
        let playlist = library.create_playlist("Gone soon").unwrap();
        library.add_to_playlist(&playlist.id, &song(1)).unwrap();
        library.like(&song(1)).unwrap();
        let play = library.next_play_id().unwrap();
        library.begin_play(play, &song(1), 1_000).unwrap();
        library
            .end_play(play, std::time::Duration::from_secs(5), EndReason::Finished)
            .unwrap();

        library.delete_playlist(&playlist.id).unwrap();

        assert!(library.playlists().unwrap().is_empty());
        assert!(!library.has_playlist(&playlist.id).unwrap());
        assert_eq!(library.track(song(1).id).unwrap(), Some(song(1)));
        assert_eq!(library.liked_count().unwrap(), 1);
        assert_eq!(library.played_count().unwrap(), 1);
        assert!(matches!(
            library.playlist_slice(&playlist.id, 0, 10),
            Err(LibraryError::NoPlaylist { .. })
        ));
    }

    #[test]
    fn a_playlist_needs_a_name_and_must_exist() {
        let (library, _) = memory();
        let playlist = library.create_playlist("Real").unwrap();

        assert!(matches!(
            library.create_playlist("   "),
            Err(LibraryError::BlankName)
        ));
        assert!(matches!(
            library.rename_playlist(&playlist.id, ""),
            Err(LibraryError::BlankName)
        ));
        assert!(matches!(
            library.add_to_playlist("nope", &song(1)),
            Err(LibraryError::NoPlaylist { .. })
        ));
        assert!(matches!(
            library.delete_playlist("nope"),
            Err(LibraryError::NoPlaylist { .. })
        ));
        assert_eq!(library.playlist(&playlist.id).unwrap().name, "Real");
    }

    #[test]
    fn a_playlist_can_be_made_whole_under_an_id_of_its_own() {
        let (library, _) = memory();
        let tracks: Vec<_> = (1..=3).map(song).collect();

        let made = library
            .create_playlist_with("long-haul", "The long haul", &tracks)
            .unwrap();

        assert_eq!((made.id.as_str(), made.track_count), ("long-haul", 3));
        assert!(library.has_playlist("long-haul").unwrap());
    }

    #[test]
    fn a_playlist_lists_every_track_in_order_repeats_included() {
        let (library, _) = memory();
        let playlist = library.create_playlist("Mix").unwrap();
        for n in [3, 1, 3, 2] {
            library.add_to_playlist(&playlist.id, &song(n)).unwrap();
        }

        let ids = library.playlist_track_ids(&playlist.id).unwrap();

        assert_eq!(ids, [song(3).id, song(1).id, song(3).id, song(2).id]);
        assert!(matches!(
            library.playlist_track_ids("nope"),
            Err(LibraryError::NoPlaylist { .. })
        ));
    }
}
