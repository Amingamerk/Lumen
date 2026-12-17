//! The songs imported from the SoundCloud likes, in SoundCloud's order, how far
//! the import has come, and the playlists it is still reading.

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use uuid::Uuid;

use super::update::{Listable, ListedPlaylist, put_on_top};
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
             SELECT 'soundcloud-' || soundcloud_id, marker, ?2 FROM soundcloud_queue WHERE soundcloud_id = ?1",
            params![soundcloud_id, sql_int(self.now_ms())],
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
        let rows = liked_ids(&conn, sql_int(limit.min(MAX_SLICE)), sql_int(offset))?
            .into_iter()
            .filter_map(|id| tracks::find_row(&conn, id).transpose())
            .collect::<Result<_, _>>()?;
        Ok(TrackSlice {
            total: count(&conn)?,
            offset,
            tracks: rows,
        })
    }
}

const QUEUE: &str = "INSERT OR IGNORE INTO soundcloud_queue
    (soundcloud_id, ordinal, name, cover_url, marker) VALUES (?1, ?2, ?3, ?4, ?5)";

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
    let local = playlists::replace_from_soundcloud(tx, &playlist)?;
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
mod tests {
    use super::*;
    use crate::catalog::SourceRef;
    use crate::library::LibraryError;
    use crate::library::testing::{library_at, mark_soundcloud, memory, reopen, song};
    use crate::library::{Match, MatchScores};

    fn liked(n: u128) -> SoundcloudSong {
        let track = Track {
            sources: vec![SourceRef {
                kind: SourceKind::SoundCloud,
                id: n.to_string(),
            }],
            ..song(n)
        };
        SoundcloudSong {
            track,
            playability: Playability::Whole,
        }
    }

    fn mix(id: &str) -> SoundcloudPlaylist {
        SoundcloudPlaylist {
            marker: None,
            soundcloud_id: id.to_owned(),
            name: format!("Mix {id}"),
            cover_url: None,
        }
    }

    fn titles(library: &Library, playlist: &str) -> Vec<String> {
        let slice = library.playlist_slice(playlist, 0, 100).unwrap();
        slice.tracks.into_iter().map(|row| row.title).collect()
    }

    fn likes(library: &Library) -> Vec<String> {
        let slice = library.soundcloud_slice(0, 100).unwrap();
        slice.tracks.into_iter().map(|row| row.title).collect()
    }

    fn page(library: &Library, ids: &[u128], import: &SoundcloudImport, last: bool) {
        let songs: Vec<_> = ids
            .iter()
            .enumerate()
            .map(|(place, id)| (import.read + place, liked(*id)))
            .collect();
        let after = SoundcloudImport {
            next_page: (!last).then(|| "next".to_owned()),
            pages: import.pages + 1,
            read: import.read + ids.len(),
            liked_done: last,
            ..import.clone()
        };
        library.store_soundcloud_likes(&songs, &after).unwrap();
    }

    fn import(library: &Library) -> SoundcloudImport {
        library.soundcloud_import().unwrap().expect("an import")
    }

    #[test]
    fn two_pages_of_likes_keep_their_order_and_survive_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        let first = library.begin_soundcloud_import(7).unwrap();
        page(&library, &[3, 1], &first, false);
        drop(library);

        let library = reopen(&path);
        let resumed = library.begin_soundcloud_import(7).unwrap();
        assert_eq!(resumed.next_page.as_deref(), Some("next"));
        assert_eq!((resumed.read, resumed.run), (2, first.run));
        page(&library, &[4, 2], &resumed, true);

        assert_eq!(likes(&library), ["Song 3", "Song 1", "Song 4", "Song 2"]);
        assert_eq!(
            library.soundcloud_list().unwrap(),
            [3, 1, 4, 2].map(|n| song(n).id)
        );
        let slice = library.soundcloud_slice(1, 2).unwrap();
        assert_eq!((slice.total, slice.offset, slice.tracks.len()), (4, 1, 2));
        // Liked songs are the user's own: an import leaves them alone.
        assert_eq!(library.liked_count().unwrap(), 0);
    }

    #[test]
    fn a_new_import_adds_nothing_twice_and_leads_with_its_own_order() {
        let (library, _) = memory();
        let first = library.begin_soundcloud_import(7).unwrap();
        page(&library, &[1, 2], &first, true);
        library.end_soundcloud_import().unwrap();

        let second = library.begin_soundcloud_import(7).unwrap();
        assert!(second.run > first.run);
        assert_eq!((second.read, second.next_page.clone()), (0, None));
        page(&library, &[5, 1], &second, true);

        assert_eq!(likes(&library), ["Song 5", "Song 1", "Song 2"]);
        assert_eq!(library.soundcloud_count().unwrap(), 3);
    }

    #[test]
    fn another_account_starts_from_the_beginning() {
        let (library, _) = memory();
        let first = library.begin_soundcloud_import(7).unwrap();
        page(&library, &[1], &first, false);
        library
            .store_soundcloud_list(&[(0, mix("9"))], &import(&library))
            .unwrap();

        let other = library.begin_soundcloud_import(8).unwrap();

        assert!(other.run > first.run);
        assert_eq!((other.read, other.next_page, other.user_id), (0, None, 8));
        assert_eq!(library.soundcloud_queued().unwrap(), 0);
    }

    #[test]
    fn a_playlist_is_written_once_all_its_songs_are_read_and_is_read_only() {
        let (library, _) = memory();
        let started = library.begin_soundcloud_import(7).unwrap();
        let listed = SoundcloudImport {
            liked_done: true,
            list_done: true,
            ..started
        };
        let stored = library
            .store_soundcloud_list(&[(0, mix("9"))], &listed)
            .unwrap();
        assert_eq!((stored.found, stored.finished), (1, false));
        let queued = library.next_soundcloud_playlist().unwrap().unwrap();
        assert!(!queued.opened);

        let ids = ["1", "2", "3", "1"].map(str::to_owned);
        let (_, wrote) = library
            .open_soundcloud_playlist("9", &ids, &[liked(1)], &stored)
            .unwrap();
        assert_eq!(wrote, None);
        assert!(library.next_soundcloud_playlist().unwrap().unwrap().opened);
        let missing = library.missing_soundcloud_songs("9", 50).unwrap();
        assert_eq!(missing, ["2", "3"]);
        assert!(library.playlists().unwrap().is_empty());

        // Song 2 is gone from SoundCloud: it is left out.
        let (stored, wrote) = library
            .fill_soundcloud_playlist("9", &missing, &[liked(3)], &missing[..1], &stored)
            .unwrap();

        let wrote = wrote.expect("written");
        assert!(stored.finished);
        assert_eq!(titles(&library, &wrote), ["Song 1", "Song 3", "Song 1"]);
        let summary = library.playlist(&wrote).unwrap();
        assert_eq!(summary.imported_from, Some(SourceKind::SoundCloud));
        for refused in [
            library.rename_playlist(&wrote, "Mine").map(drop),
            library.add_to_playlist(&wrote, &song(2)).map(drop),
        ] {
            assert!(
                matches!(refused, Err(LibraryError::ReadOnly)),
                "{refused:?}"
            );
        }
    }

    #[test]
    fn a_new_import_writes_a_playlist_again_in_place_without_asking_for_known_songs() {
        let (library, _) = memory();
        let read = |ids: &[&str], songs: &[SoundcloudSong]| {
            let started = library.begin_soundcloud_import(7).unwrap();
            let listed = SoundcloudImport {
                liked_done: true,
                list_done: true,
                ..started
            };
            let stored = library
                .store_soundcloud_list(&[(0, mix("9"))], &listed)
                .unwrap();
            let ids: Vec<_> = ids.iter().map(|id| (*id).to_owned()).collect();
            let (_, wrote) = library
                .open_soundcloud_playlist("9", &ids, songs, &stored)
                .unwrap();
            wrote.expect("written")
        };
        let first = read(&["1", "2"], &[liked(1), liked(2)]);

        let again = read(&["2", "1"], &[]);

        assert_eq!(first, again);
        assert_eq!(titles(&library, &again), ["Song 2", "Song 1"]);
        assert_eq!(library.playlists().unwrap().len(), 1);
    }

    /// A Spotify song that plays from the SoundCloud song `n`, and that match.
    fn matched(library: &Library, n: u128) -> (Track, Match) {
        let from = SourceRef {
            kind: SourceKind::Spotify,
            id: "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
        };
        let track = Track {
            sources: vec![from.clone()],
            ..song(100)
        };
        library.keep(&track).unwrap();
        let found = Match {
            from,
            to: liked(n).track.sources[0].clone(),
            scores: MatchScores {
                artist: 100.0,
                title: 100.0,
                duration: 100.0,
                overall: 100.0,
            },
        };
        (track, found)
    }

    #[test]
    fn a_cleared_mark_frees_the_song_and_what_is_matched_to_it() {
        let (library, _) = memory();
        let barred = mark_soundcloud(&library, 1);
        let other = mark_soundcloud(&library, 2);
        let (spotify, found) = matched(&library, 1);
        library.keep_match(&found).unwrap();
        let why = |track: &Track| {
            let kept = library.track(track.id).unwrap().unwrap();
            library.unplayable(&kept).unwrap()
        };
        assert_eq!(why(&spotify), Some(Unplayable::Preview));

        library.clear_soundcloud_marks(&["1".to_owned()]).unwrap();

        assert_eq!(why(&barred), None);
        assert_eq!(why(&spotify), None);
        assert_eq!(why(&other), Some(Unplayable::Preview));
    }

    #[test]
    fn a_search_hit_kept_as_a_match_is_no_longer_marked() {
        let (library, _) = memory();
        let hit = mark_soundcloud(&library, 1);
        let (_, found) = matched(&library, 1);

        library.keep_soundcloud_match(&found, &hit).unwrap();

        assert_eq!(library.unplayable(&hit).unwrap(), None);
    }

    #[test]
    fn a_song_asked_for_is_not_asked_for_again_in_the_same_run() {
        let (library, _) = memory();
        let listed = |library: &Library| {
            let started = library.begin_soundcloud_import(7).unwrap();
            let listed = SoundcloudImport {
                liked_done: true,
                list_done: true,
                ..started
            };
            library
                .store_soundcloud_list(&[(0, mix("9")), (1, mix("10"))], &listed)
                .unwrap()
        };
        let ids = |ids: &[&str]| -> Vec<String> { ids.iter().map(|id| (*id).to_owned()).collect() };
        let stored = listed(&library);
        let first = ids(&["1", "2"]);
        library
            .open_soundcloud_playlist("9", &first, &[], &stored)
            .unwrap();
        // Song 1 cannot be played, and song 2 is gone and was never known.
        let barred = SoundcloudSong {
            playability: Playability::No(Unplayable::Blocked),
            ..liked(1)
        };
        library
            .fill_soundcloud_playlist("9", &first, &[barred], &first[1..], &stored)
            .unwrap();

        let (stored, wrote) = library
            .open_soundcloud_playlist("10", &ids(&["2", "1", "3"]), &[], &stored)
            .unwrap();

        assert_eq!(wrote, None);
        let missing = library.missing_soundcloud_songs("10", 50).unwrap();
        assert_eq!(missing, ["3"]);
        let (_, wrote) = library
            .fill_soundcloud_playlist("10", &missing, &[liked(3)], &[], &stored)
            .unwrap();
        let wrote = wrote.expect("written");
        assert_eq!(titles(&library, &wrote), ["Song 1", "Song 3"]);

        // The next import asks about them afresh.
        library.end_soundcloud_import().unwrap();
        let stored = listed(&library);
        library
            .open_soundcloud_playlist("9", &first, &[], &stored)
            .unwrap();
        let missing = library.missing_soundcloud_songs("9", 50).unwrap();
        assert_eq!(missing, first);
    }

    #[test]
    fn a_dropped_or_cancelled_playlist_leaves_the_local_copy() {
        let (library, _) = memory();
        let started = library.begin_soundcloud_import(7).unwrap();
        let listed = SoundcloudImport {
            liked_done: true,
            list_done: true,
            ..started
        };
        let stored = library
            .store_soundcloud_list(&[(0, mix("9")), (1, mix("10"))], &listed)
            .unwrap();
        assert_eq!(library.fail_soundcloud_playlist("9").unwrap(), 1);
        assert_eq!(library.fail_soundcloud_playlist("9").unwrap(), 2);

        let stored = library.drop_soundcloud_playlist("9", &stored).unwrap();
        assert_eq!(library.soundcloud_queued().unwrap(), 1);
        assert!(!stored.finished);
        library.end_soundcloud_import().unwrap();

        assert!(import(&library).finished);
        assert_eq!(library.soundcloud_queued().unwrap(), 0);
    }
}
