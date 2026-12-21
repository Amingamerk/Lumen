//! The songs imported from the SoundCloud likes, in SoundCloud's order, how far
//! the import has come, and the playlists it is still reading.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, Transaction, params, params_from_iter};
use uuid::Uuid;

use super::update::{Listable, ListedPlaylist, PlaylistKey, put_on_top};
use super::{Library, LibraryError, playlists, sql_int, tracks};
use crate::catalog::{MAX_SLICE, Playability, SourceKind, Track, TrackSlice, Unplayable};

/// A playlist as SoundCloud lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoundcloudPlaylist {
    pub soundcloud_id: String,
    pub name: String,
    pub cover_url: Option<String>,
    /// What changes with its songs, if SoundCloud says.
    pub marker: Option<String>,
}

/// A song as an import read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoundcloudSong {
    pub track: Track,
    pub playability: Playability,
}

/// A playlist whose songs are still being read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedSoundcloudPlaylist {
    pub playlist: SoundcloudPlaylist,
    /// Whether the list of its songs has been read, so only songs are missing.
    pub opened: bool,
}

/// How far an import has come, kept so it can go on after a restart. It reads
/// the likes, then the list of playlists, then each playlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoundcloudImport {
    /// Rises with every new import. Its songs are listed ahead of older ones.
    pub run: u32,
    /// Whose likes and playlists are read.
    pub user_id: u64,
    /// The address of the next page of the likes or of the list of playlists, as
    /// SoundCloud named it. `None` for a first page.
    pub next_page: Option<String>,
    /// How many pages of that list have been read.
    pub pages: usize,
    /// How many liked songs have been read.
    pub read: usize,
    pub liked_done: bool,
    pub list_done: bool,
    /// How many playlists the list has named.
    pub found: usize,
    /// Nothing is left to read.
    pub finished: bool,
}

impl Listable for SoundcloudPlaylist {
    fn listed(&self) -> ListedPlaylist<'_> {
        ListedPlaylist {
            service_id: &self.soundcloud_id,
            name: &self.name,
            cover_url: self.cover_url.as_deref(),
            marker: self.marker.as_deref(),
        }
    }
}

impl Library {
    pub fn soundcloud_import(&self) -> Result<Option<SoundcloudImport>, LibraryError> {
        read_import(&self.conn())
    }

    /// The unfinished import of this account, or else a new one from the start.
    pub fn begin_soundcloud_import(&self, user_id: u64) -> Result<SoundcloudImport, LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let last = read_import(&tx)?;
        if let Some(unfinished) = last
            .as_ref()
            .filter(|import| !import.finished && import.user_id == user_id)
        {
            return Ok(unfinished.clone());
        }
        let import = SoundcloudImport {
            run: last.map_or(1, |import| import.run.saturating_add(1)),
            user_id,
            next_page: None,
            pages: 0,
            read: 0,
            liked_done: false,
            list_done: false,
            found: 0,
            finished: false,
        };
        clear_queue(&tx)?;
        write_import(&tx, &import)?;
        tx.commit()?;
        Ok(import)
    }

    /// Stores one page of likes, each song with its place among them, and the
    /// progress after it, all or nothing.
    pub fn store_soundcloud_likes(
        &self,
        songs: &[(usize, SoundcloudSong)],
        after: &SoundcloudImport,
    ) -> Result<SoundcloudImport, LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        for (position, song) in songs {
            let id = keep(&tx, song)?;
            tx.execute(
                "INSERT INTO soundcloud_likes (track_id, run, position) VALUES (?1, ?2, ?3)
                 ON CONFLICT(track_id) DO UPDATE SET
                    run = excluded.run, position = excluded.position",
                params![id.to_string(), after.run, sql_int(*position)],
            )?;
        }
        let stored = settle(&tx, after)?;
        tx.commit()?;
        Ok(stored)
    }

    /// Queues the playlists of one page of the list, each with its place in the
    /// whole list, and gives the progress as stored.
    pub fn store_soundcloud_list(
        &self,
        playlists: &[(usize, SoundcloudPlaylist)],
        after: &SoundcloudImport,
    ) -> Result<SoundcloudImport, LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let mut after = after.clone();
        for (ordinal, playlist) in playlists {
            // A list that shifted between two pages can name one twice.
            after.found += tx.execute(
                QUEUE,
                params![
                    playlist.soundcloud_id,
                    sql_int(*ordinal),
                    playlist.name,
                    playlist.cover_url,
                    playlist.marker
                ],
            )?;
        }
        let stored = settle(&tx, &after)?;
        tx.commit()?;
        Ok(stored)
    }

    /// Puts the liked songs an update read, newest first, on top of those the
    /// import of `run` listed.
    pub fn add_soundcloud_likes(
        &self,
        songs: &[SoundcloudSong],
        run: u32,
    ) -> Result<(), LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let ids = songs
            .iter()
            .map(|song| keep(&tx, song))
            .collect::<Result<Vec<_>, _>>()?;
        put_on_top(&tx, SourceKind::SoundCloud, run, &ids)?;
        tx.commit()?;
        Ok(())
    }

    /// Queues the playlists an update has to read, as the rest of the finished
    /// import `last`, and gives the progress as stored.
    pub fn queue_soundcloud_update(
        &self,
        playlists: &[SoundcloudPlaylist],
        last: &SoundcloudImport,
    ) -> Result<SoundcloudImport, LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        clear_queue(&tx)?;
        for (ordinal, playlist) in playlists.iter().enumerate() {
            tx.execute(
                QUEUE,
                params![
                    playlist.soundcloud_id,
                    sql_int(ordinal),
                    playlist.name,
                    playlist.cover_url,
                    playlist.marker
                ],
            )?;
        }
        let after = SoundcloudImport {
            next_page: None,
            pages: 0,
            // An update has read the likes and the list, whatever an import
            // given up before it had.
            liked_done: true,
            list_done: true,
            found: playlists.len(),
            ..last.clone()
        };
        let stored = settle(&tx, &after)?;
        tx.commit()?;
        Ok(stored)
    }

    /// The playlist to read next, in the order SoundCloud lists them.
    pub fn next_soundcloud_playlist(
        &self,
    ) -> Result<Option<QueuedSoundcloudPlaylist>, LibraryError> {
        let next = self
            .conn()
            .query_row(
                "SELECT soundcloud_id, name, cover_url, marker, opened FROM soundcloud_queue
                 ORDER BY ordinal, rowid LIMIT 1",
                [],
                |row| {
                    Ok(QueuedSoundcloudPlaylist {
                        playlist: playlist_of(row)?,
                        opened: row.get(4)?,
                    })
                },
            )
            .optional()?;
        Ok(next)
    }

    /// Stages the songs of a queued playlist, named by their SoundCloud ids in
    /// order. Those in `songs`, those the library knows can be played and those
    /// this import has asked for already need no asking: the others are asked
    /// for, to learn whether they can be. One asked for that the library does
    /// not know is left out. Once none is missing the local playlist is written,
    /// and its id given.
    pub fn open_soundcloud_playlist(
        &self,
        soundcloud_id: &str,
        ids: &[String],
        songs: &[SoundcloudSong],
        after: &SoundcloudImport,
    ) -> Result<(SoundcloudImport, Option<String>), LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM soundcloud_staging WHERE soundcloud_id = ?1",
            [soundcloud_id],
        )?;
        for (position, id) in ids.iter().enumerate() {
            tx.execute(
                "INSERT INTO soundcloud_staging (soundcloud_id, position, song_id, track_id)
                 VALUES (?1, ?2, ?3, (
                    SELECT track_id FROM track_sources
                    WHERE kind = 'soundcloud' AND source_id = ?3 AND (
                        EXISTS (SELECT 1 FROM soundcloud_playability
                                WHERE source_id = ?3 AND unplayable IS NULL)
                        OR EXISTS (SELECT 1 FROM soundcloud_asked WHERE song_id = ?3)
                    )
                 ))",
                params![soundcloud_id, sql_int(position), id],
            )?;
        }
        fill(&tx, soundcloud_id, songs)?;
        tx.execute(
            "DELETE FROM soundcloud_staging
             WHERE soundcloud_id = ?1 AND track_id IS NULL
                AND song_id IN (SELECT song_id FROM soundcloud_asked)",
            [soundcloud_id],
        )?;
        tx.execute(
            "UPDATE soundcloud_queue SET opened = 1, failures = 0 WHERE soundcloud_id = ?1",
            [soundcloud_id],
        )?;
        let wrote = complete(&tx, soundcloud_id)?;
        let stored = settle(&tx, after)?;
        tx.commit()?;
        Ok((stored, wrote))
    }

    /// Up to `limit` songs of an opened playlist that have still to be read.
    pub fn missing_soundcloud_songs(
        &self,
        soundcloud_id: &str,
        limit: usize,
    ) -> Result<Vec<String>, LibraryError> {
        let conn = self.conn();
        let mut ask = conn.prepare_cached(
            "SELECT song_id FROM soundcloud_staging
             WHERE soundcloud_id = ?1 AND track_id IS NULL
             GROUP BY song_id ORDER BY MIN(position) LIMIT ?2",
        )?;
        let ids = ask
            .query_map(params![soundcloud_id, sql_int(limit)], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(ids)
    }

    /// Stores the songs SoundCloud gave for the `asked` ids. One it did not give
    /// stays in the playlist if the library knows it, marked as removed if it is
    /// among `gone` and nothing else was said of it. One the library does not
    /// know is left out. Once none is missing the local playlist is written, and
    /// its id given.
    pub fn fill_soundcloud_playlist(
        &self,
        soundcloud_id: &str,
        asked: &[String],
        songs: &[SoundcloudSong],
        gone: &[String],
        after: &SoundcloudImport,
    ) -> Result<(SoundcloudImport, Option<String>), LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        fill(&tx, soundcloud_id, songs)?;
        for id in gone {
            tx.execute(
                "INSERT INTO soundcloud_playability (source_id, unplayable)
                 SELECT source_id, ?2 FROM track_sources
                 WHERE kind = 'soundcloud' AND source_id = ?1
                 ON CONFLICT(source_id) DO UPDATE SET unplayable = excluded.unplayable
                 WHERE unplayable IS NULL",
                params![id, reason_name(Unplayable::Gone)],
            )?;
        }
        for id in asked {
            tx.execute(
                "INSERT OR IGNORE INTO soundcloud_asked (song_id) VALUES (?1)",
                [id],
            )?;
            tx.execute(FILL_ASKED_SONG, params![soundcloud_id, id])?;
            tx.execute(DROP_ASKED_SONG, params![soundcloud_id, id])?;
        }
        tx.execute(
            "UPDATE soundcloud_queue SET failures = 0 WHERE soundcloud_id = ?1",
            [soundcloud_id],
        )?;
        let wrote = complete(&tx, soundcloud_id)?;
        let stored = settle(&tx, after)?;
        tx.commit()?;
        Ok((stored, wrote))
    }

    /// Counts a failed try at reading a queued playlist, and gives how many
    /// there have been since its last good reply.
    pub fn fail_soundcloud_playlist(&self, soundcloud_id: &str) -> Result<usize, LibraryError> {
        let failures: i64 = self.conn().query_row(
            "UPDATE soundcloud_queue SET failures = failures + 1 WHERE soundcloud_id = ?1
             RETURNING failures",
            [soundcloud_id],
            |row| row.get(0),
        )?;
        Ok(usize::try_from(failures).unwrap_or(0))
    }

    /// Takes a playlist that cannot be read off the queue. A local copy from
    /// an earlier import stays.
    pub fn drop_soundcloud_playlist(
        &self,
        soundcloud_id: &str,
        after: &SoundcloudImport,
    ) -> Result<SoundcloudImport, LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO left_out_playlists (playlist_id, marker, left_at)
             SELECT ?3, marker, ?2 FROM soundcloud_queue WHERE soundcloud_id = ?1",
            params![
                soundcloud_id,
                sql_int(self.now_ms()),
                PlaylistKey {
                    kind: SourceKind::SoundCloud,
                    remote_id: soundcloud_id,
                }
                .local_id()
            ],
        )?;
        tx.execute(
            "DELETE FROM soundcloud_queue WHERE soundcloud_id = ?1",
            [soundcloud_id],
        )?;
        let stored = settle(&tx, after)?;
        tx.commit()?;
        Ok(stored)
    }

    /// How many playlists are still to be read.
    pub fn soundcloud_queued(&self) -> Result<usize, LibraryError> {
        queued(&self.conn())
    }

    /// Ends the import, complete or given up. What it put in the library stays.
    pub fn end_soundcloud_import(&self) -> Result<(), LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        clear_queue(&tx)?;
        tx.execute("UPDATE soundcloud_import SET finished = 1", [])?;
        tx.commit()?;
        Ok(())
    }

    /// Why SoundCloud will not stream what `track` plays from, if it will not.
    pub fn unplayable(&self, track: &Track) -> Result<Option<Unplayable>, LibraryError> {
        unplayable(&self.conn(), track)
    }

    /// Takes the marks off the SoundCloud songs `ids`, as SoundCloud has since
    /// said that they can be played. Songs matched to them are freed with them.
    pub fn clear_soundcloud_marks(&self, ids: &[String]) -> Result<(), LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        for id in ids {
            clear_mark(&tx, id)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn soundcloud_count(&self) -> Result<usize, LibraryError> {
        count(&self.conn())
    }

    /// Every imported liked song by id: the latest import's in SoundCloud's
    /// order, then those only an earlier one saw.
    pub fn soundcloud_list(&self) -> Result<Vec<Uuid>, LibraryError> {
        liked_ids(&self.conn(), -1, 0)
    }

    /// Up to `limit` imported liked songs from `offset`, in the same order.
    pub fn soundcloud_slice(
        &self,
        offset: usize,
        limit: usize,
    ) -> Result<TrackSlice, LibraryError> {
        let conn = self.conn();
        let ids = liked_ids(&conn, sql_int(limit.min(MAX_SLICE)), sql_int(offset))?;
        let rows = tracks::list_rows(&conn, &ids)?;
        Ok(TrackSlice {
            total: count(&conn)?,
            offset,
            tracks: rows,
        })
    }
}

/// Queues a playlist to read, unless the user deleted it.
const QUEUE: &str = "INSERT OR IGNORE INTO soundcloud_queue
    (soundcloud_id, ordinal, name, cover_url, marker)
    SELECT ?1, ?2, ?3, ?4, ?5 WHERE NOT EXISTS (
        SELECT 1 FROM ignored_playlists WHERE kind = 'soundcloud' AND remote_id = ?1)";

/// A negative `limit` is no limit.
fn liked_ids(conn: &Connection, limit: i64, offset: i64) -> Result<Vec<Uuid>, LibraryError> {
    let mut ask = conn.prepare_cached(
        "SELECT track_id FROM soundcloud_likes ORDER BY run DESC, position, rowid
         LIMIT ?1 OFFSET ?2",
    )?;
    let ids: Vec<String> = ask
        .query_map(params![limit, offset], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(ids
        .iter()
        .filter_map(|id| Uuid::parse_str(id).ok())
        .collect())
}

/// Why SoundCloud will not stream what `track` plays from, as far as Lumen last
/// heard. `None` too for a song that plays from elsewhere.
pub(super) fn unplayable(
    conn: &Connection,
    track: &Track,
) -> Result<Option<Unplayable>, LibraryError> {
    let source = track.playable_source();
    let Some(source) = source.filter(|source| source.kind == SourceKind::SoundCloud) else {
        return Ok(None);
    };
    let said: Option<Option<String>> = conn
        .prepare_cached("SELECT unplayable FROM soundcloud_playability WHERE source_id = ?1")?
        .query_row([&source.id], |row| row.get(0))
        .optional()?;
    Ok(said.flatten().as_deref().and_then(reason_of))
}

/// [`unplayable`] for many SoundCloud songs at once: why each of `ids` that
/// carries a mark will not be streamed.
pub(super) fn unplayable_among(
    conn: &Connection,
    ids: &[String],
) -> Result<HashMap<String, Unplayable>, LibraryError> {
    let mut ask = conn.prepare_cached(&format!(
        "SELECT source_id, unplayable FROM soundcloud_playability WHERE source_id IN ({})",
        tracks::chunk_params()
    ))?;
    let mut marks = HashMap::new();
    for chunk in ids.chunks(tracks::CHUNK) {
        let said = ask.query_map(params_from_iter(tracks::padded(chunk)), |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })?;
        for row in said {
            let (id, why) = row?;
            if let Some(why) = why.as_deref().and_then(reason_of) {
                marks.insert(id, why);
            }
        }
    }
    Ok(marks)
}

/// Records that the SoundCloud song `id` can be played, if it was marked.
pub(super) fn clear_mark(conn: &Connection, id: &str) -> Result<(), LibraryError> {
    conn.prepare_cached(
        "UPDATE soundcloud_playability SET unplayable = NULL
         WHERE source_id = ?1 AND unplayable IS NOT NULL",
    )?
    .execute([id])?;
    Ok(())
}

/// A reason as it is stored.
fn reason_name(why: Unplayable) -> &'static str {
    match why {
        Unplayable::Preview => "preview",
        Unplayable::Blocked => "blocked",
        Unplayable::Refused => "refused",
        Unplayable::Gone => "gone",
    }
}

fn reason_of(name: &str) -> Option<Unplayable> {
    [
        Unplayable::Preview,
        Unplayable::Blocked,
        Unplayable::Refused,
        Unplayable::Gone,
    ]
    .into_iter()
    .find(|&why| reason_name(why) == name)
}

/// Stores a song and what was said about playing it.
fn keep(tx: &Transaction<'_>, song: &SoundcloudSong) -> Result<Uuid, LibraryError> {
    let id = tracks::ensure(tx, &song.track)?;
    let reason = match song.playability {
        Playability::Whole => None,
        Playability::No(why) => Some(reason_name(why)),
        Playability::Unsaid => return Ok(id),
    };
    for reference in &song.track.sources {
        tx.execute(
            "INSERT OR REPLACE INTO soundcloud_playability (source_id, unplayable)
             VALUES (?1, ?2)",
            params![reference.id, reason],
        )?;
    }
    Ok(id)
}

// The look-ups of staged songs by id. Each runs once per song of a playlist, so
// each has to be served by `soundcloud_staging_by_song`.
pub(super) const FILL_SONG: &str = "UPDATE soundcloud_staging SET track_id = ?3
     WHERE soundcloud_id = ?1 AND song_id = ?2";
pub(super) const FILL_ASKED_SONG: &str = "UPDATE soundcloud_staging SET track_id = (
        SELECT track_id FROM track_sources
        WHERE kind = 'soundcloud' AND source_id = ?2
     )
     WHERE soundcloud_id = ?1 AND song_id = ?2 AND track_id IS NULL";
pub(super) const DROP_ASKED_SONG: &str = "DELETE FROM soundcloud_staging
     WHERE soundcloud_id = ?1 AND song_id = ?2 AND track_id IS NULL";

/// Gives the staged songs found in `songs` their Tracks.
fn fill(
    tx: &Transaction<'_>,
    soundcloud_id: &str,
    songs: &[SoundcloudSong],
) -> Result<(), LibraryError> {
    for song in songs {
        let track = keep(tx, song)?;
        for reference in &song.track.sources {
            tx.execute(
                FILL_SONG,
                params![soundcloud_id, reference.id, track.to_string()],
            )?;
        }
    }
    Ok(())
}

/// Writes the local playlist and takes it off the queue, if no song is missing.
fn complete(tx: &Transaction<'_>, soundcloud_id: &str) -> Result<Option<String>, LibraryError> {
    let ready = tx
        .query_row(
            "SELECT soundcloud_id, name, cover_url, marker FROM soundcloud_queue
             WHERE soundcloud_id = ?1 AND NOT EXISTS (
                SELECT 1 FROM soundcloud_staging
                WHERE soundcloud_id = ?1 AND track_id IS NULL
             )",
            [soundcloud_id],
            playlist_of,
        )
        .optional()?;
    let Some(playlist) = ready else {
        return Ok(None);
    };
    let local = playlists::replace_playlist(
        tx,
        SourceKind::SoundCloud,
        playlist.listed(),
        "FROM soundcloud_staging WHERE soundcloud_id = ?2 AND track_id IS NOT NULL",
    )?;
    tx.execute(
        "DELETE FROM soundcloud_queue WHERE soundcloud_id = ?1",
        [soundcloud_id],
    )?;
    Ok(Some(local))
}

fn playlist_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<SoundcloudPlaylist> {
    Ok(SoundcloudPlaylist {
        soundcloud_id: row.get(0)?,
        name: row.get(1)?,
        cover_url: row.get(2)?,
        marker: row.get(3)?,
    })
}

fn count(conn: &Connection) -> Result<usize, LibraryError> {
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM soundcloud_likes", [], |row| {
        row.get(0)
    })?;
    Ok(usize::try_from(count).unwrap_or(0))
}

fn queued(conn: &Connection) -> Result<usize, LibraryError> {
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM soundcloud_queue", [], |row| {
        row.get(0)
    })?;
    Ok(usize::try_from(count).unwrap_or(0))
}

/// The songs staged for the queued playlists go with them, and so does what has
/// been asked for.
fn clear_queue(conn: &Connection) -> Result<(), LibraryError> {
    conn.execute("DELETE FROM soundcloud_queue", [])?;
    conn.execute("DELETE FROM soundcloud_asked", [])?;
    Ok(())
}

/// Writes the progress, finished once nothing is left to read.
fn settle(conn: &Connection, after: &SoundcloudImport) -> Result<SoundcloudImport, LibraryError> {
    let finished = after.liked_done && after.list_done && queued(conn)? == 0;
    let stored = SoundcloudImport {
        finished,
        ..after.clone()
    };
    write_import(conn, &stored)?;
    Ok(stored)
}

fn read_import(conn: &Connection) -> Result<Option<SoundcloudImport>, LibraryError> {
    let number = |n: i64| usize::try_from(n).unwrap_or(0);
    let import = conn
        .query_row(
            "SELECT run, user_id, next_page, pages, read, liked_done, list_done, found, finished
             FROM soundcloud_import WHERE id = 1",
            [],
            |row| {
                Ok(SoundcloudImport {
                    run: row.get(0)?,
                    user_id: u64::try_from(row.get::<_, i64>(1)?).unwrap_or(0),
                    next_page: row.get(2)?,
                    pages: number(row.get(3)?),
                    read: number(row.get(4)?),
                    liked_done: row.get(5)?,
                    list_done: row.get(6)?,
                    found: number(row.get(7)?),
                    finished: row.get(8)?,
                })
            },
        )
        .optional()?;
    Ok(import)
}

fn write_import(conn: &Connection, import: &SoundcloudImport) -> Result<(), LibraryError> {
    conn.execute(
        "INSERT OR REPLACE INTO soundcloud_import
            (id, run, user_id, next_page, pages, read, liked_done, list_done, found, finished)
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            import.run,
            sql_int(import.user_id),
            import.next_page,
            sql_int(import.pages),
            sql_int(import.read),
            import.liked_done,
            import.list_done,
            sql_int(import.found),
            import.finished
        ],
    )?;
    Ok(())
}

#[cfg(test)]
#[path = "soundcloud_tests.rs"]
mod tests;
