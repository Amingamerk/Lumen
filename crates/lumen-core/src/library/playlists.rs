//! Local playlists: named lists of Tracks the user puts together. An entry is a
//! place in a playlist, so the same Track can be there more than once.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::Serialize;
use uuid::Uuid;

use super::update::{ListedPlaylist, PlaylistKey, cover_id};
use super::{Library, LibraryError, find, matches, tracks};
use crate::catalog::{FoundSlice, MAX_SLICE, SourceKind, Track, TrackSlice};
use crate::sync::lock;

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

/// What taking an entry out changed, enough to put it back.
struct Removed {
    /// What it is asked for under.
    number: u64,
    playlist_id: String,
    position: usize,
    track_id: Uuid,
    added_at: Option<i64>,
    /// Whether the removal marked the song as taken out of an imported playlist.
    set_mark: bool,
}

/// The one removal that can be undone: a newer one takes its place.
#[derive(Default)]
pub(super) struct Removals {
    last_number: u64,
    latest: Option<Removed>,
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

    /// Makes a playlist after the others holding `first`, kept if the library
    /// has not got it, and then the songs `ids`, in their order and as often as
    /// given. An id the library does not keep is left out. All of it is written,
    /// or nothing: also when no song is left to write.
    pub fn create_playlist_of(
        &self,
        name: &str,
        first: Option<&Track>,
        ids: &[Uuid],
    ) -> Result<PlaylistSummary, LibraryError> {
        let name = clean(name)?;
        let now = super::sql_int(self.now_ms());
        let id = Uuid::new_v4().to_string();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO playlists (id, name) VALUES (?1, ?2)",
            params![id, name],
        )?;
        let first = first.map(|track| tracks::ensure(&tx, track)).transpose()?;
        let mut position: usize = 0;
        {
            // The place is counted here: asking the table for each song would
            // make a long queue slow to save.
            let mut insert = tx.prepare(
                "INSERT INTO playlist_entries (playlist_id, position, track_id, added_at)
                 SELECT ?1, ?2, id, ?4 FROM tracks WHERE id = ?3",
            )?;
            for track in first.iter().chain(ids) {
                // Before the entry goes in: it asks whether one is there.
                matches::skip_lookup_unless_imported(&tx, *track)?;
                let track = track.to_string();
                position += insert.execute(params![id, super::sql_int(position), track, now])?;
            }
        }
        if position == 0 {
            return Err(LibraryError::NothingToSave);
        }
        tx.commit()?;
        summary(&conn, &id)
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
    pub fn playlists_for(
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
    pub fn playlists_played_at(&self) -> Result<HashMap<String, u64>, LibraryError> {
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

    #[cfg(any(test, feature = "test-support"))]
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
    /// up. The number [`Library::undo_removal`] puts it back by, or `None` when
    /// nothing was removed.
    pub fn remove_from_playlist(
        &self,
        id: &str,
        position: usize,
        track_id: Uuid,
    ) -> Result<Option<u64>, LibraryError> {
        // Taken before the connection, here as in the undo.
        let mut removals = lock(&self.removals);
        let mut conn = self.conn();
        require(&conn, id)?;
        let tx = conn.transaction()?;
        let at = super::sql_int(position);
        let removed: Option<Option<i64>> = tx
            .query_row(
                "DELETE FROM playlist_entries
                 WHERE playlist_id = ?1 AND position = ?2 AND track_id = ?3
                 RETURNING added_at",
                params![id, at, track_id.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        let Some(added_at) = removed else {
            return Ok(None);
        };
        tx.execute(
            "UPDATE playlist_entries SET position = position - 1
             WHERE playlist_id = ?1 AND position > ?2",
            params![id, at],
        )?;
        // From an imported playlist, the last of a song is remembered as
        // taken out, so an update does not put it back.
        let set_mark = origin(&tx, id)?.is_some()
            && tx.execute(
                "INSERT OR IGNORE INTO removed_playlist_entries (playlist_id, track_id)
                 SELECT ?1, ?2 WHERE NOT EXISTS (
                    SELECT 1 FROM playlist_entries WHERE playlist_id = ?1 AND track_id = ?2)",
                params![id, track_id.to_string()],
            )? > 0;
        tx.commit()?;
        removals.last_number += 1;
        let number = removals.last_number;
        removals.latest = Some(Removed {
            number,
            playlist_id: id.to_owned(),
            position,
            track_id,
            added_at,
            set_mark,
        });
        Ok(Some(number))
    }

    /// Puts back the entry the removal `number` took out, with its date added,
    /// at its old place or the nearest one the playlist still has. Only the
    /// latest removal can be undone, and only once. The playlist it went back
    /// into, or `None` when there was nothing left to undo.
    pub fn undo_removal(&self, number: u64) -> Result<Option<String>, LibraryError> {
        let mut removals = lock(&self.removals);
        let Some(removed) = removals.latest.as_ref().filter(|r| r.number == number) else {
            return Ok(None);
        };
        let id = removed.playlist_id.as_str();
        let track_id = removed.track_id.to_string();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        if !exists(&tx, id)? {
            return Err(LibraryError::UndoNoPlaylist);
        }
        let known = tx
            .query_row(
                "SELECT 1 FROM tracks WHERE id = ?1",
                [&track_id],
                |_| Ok(()),
            )
            .optional()?;
        if known.is_none() {
            return Err(LibraryError::UndoNoSong);
        }
        let at = super::sql_int(removed.position.min(count_entries(&tx, id)?));
        tx.execute(
            "UPDATE playlist_entries SET position = position + 1
             WHERE playlist_id = ?1 AND position >= ?2",
            params![id, at],
        )?;
        tx.execute(
            "INSERT INTO playlist_entries (playlist_id, position, track_id, added_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![id, at, track_id, removed.added_at],
        )?;
        if removed.set_mark {
            tx.execute(
                "DELETE FROM removed_playlist_entries WHERE playlist_id = ?1 AND track_id = ?2",
                params![id, track_id],
            )?;
        }
        tx.commit()?;
        Ok(removals.latest.take().map(|removed| removed.playlist_id))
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

    /// Up to `limit` from `offset` of the entries whose title, artist or album
    /// holds every word of `text`, whatever their case, each with its place in
    /// the playlist.
    pub fn find_in_playlist(
        &self,
        id: &str,
        text: &str,
        offset: usize,
        limit: usize,
    ) -> Result<FoundSlice, LibraryError> {
        let conn = self.conn();
        require(&conn, id)?;
        let mut songs = conn.prepare_cached(
            "SELECT e.track_id, t.title, t.artists, t.album, e.added_at
             FROM playlist_entries e JOIN tracks t ON t.id = e.track_id
             WHERE e.playlist_id = ?1 ORDER BY e.position",
        )?;
        find::find(&conn, &mut songs, [id], text, offset, limit)
    }
}

#[cfg(test)]
#[path = "playlists_tests.rs"]
mod tests;
