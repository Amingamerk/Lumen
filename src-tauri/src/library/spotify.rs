//! The songs imported from the Spotify liked songs, in Spotify's order, how far
//! the import has come, and the playlists it is still reading.

use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use super::update::{Listable, ListedPlaylist, PlaylistKey, put_on_top};
use super::{Library, LibraryError, matches, playlists, sql_int, tracks};
use crate::catalog::{MAX_SLICE, SourceKind, Track, TrackSlice};

/// A playlist as Spotify lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpotifyPlaylist {
    pub spotify_id: String,
    pub name: String,
    pub cover_url: Option<String>,
    /// The revision Spotify gives its songs.
    pub marker: Option<String>,
}

/// A playlist whose songs are still being read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedPlaylist {
    pub playlist: SpotifyPlaylist,
    /// Where in the playlist the next page starts.
    pub next_offset: usize,
}

/// How far an import has come, kept so it can go on after a restart. It reads
/// the liked songs, then the list of playlists, then each playlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpotifyImport {
    /// Rises with every new import. Its songs are listed ahead of older ones.
    pub run: u32,
    /// Where in the Spotify list the next page starts.
    pub next_offset: usize,
    /// How many songs Spotify says the list holds, once it has said.
    pub total: Option<usize>,
    pub liked_done: bool,
    /// Where in the list of playlists the next page starts.
    pub list_offset: usize,
    pub list_done: bool,
    /// How many playlists the list has named.
    pub found: usize,
    /// Nothing is left to read.
    pub finished: bool,
}

impl Listable for SpotifyPlaylist {
    fn listed(&self) -> ListedPlaylist<'_> {
        ListedPlaylist {
            service_id: &self.spotify_id,
            name: &self.name,
            cover_url: self.cover_url.as_deref(),
            marker: self.marker.as_deref(),
        }
    }
}

impl Library {
    pub fn spotify_import(&self) -> Result<Option<SpotifyImport>, LibraryError> {
        read_import(&self.conn())
    }

    /// The unfinished import, or else a new one from the start of the list.
    pub fn begin_spotify_import(&self) -> Result<SpotifyImport, LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let last = read_import(&tx)?;
        if let Some(unfinished) = last.filter(|import| !import.finished) {
            return Ok(unfinished);
        }
        let import = SpotifyImport {
            run: last.map_or(1, |import| import.run.saturating_add(1)),
            next_offset: 0,
            total: None,
            liked_done: false,
            list_offset: 0,
            list_done: false,
            found: 0,
            finished: false,
        };
        clear_queue(&tx)?;
        matches::retry_passed_over(&tx)?;
        write_import(&tx, import)?;
        tx.commit()?;
        Ok(import)
    }

    /// Stores one page, each song with its place in the Spotify list, and the
    /// progress after it, all or nothing.
    pub fn store_spotify_page(
        &self,
        songs: &[(usize, Track)],
        after: SpotifyImport,
    ) -> Result<(), LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        for (position, song) in songs {
            let id = tracks::ensure(&tx, song)?;
            tx.execute(
                "INSERT INTO spotify_likes (track_id, run, position) VALUES (?1, ?2, ?3)
                 ON CONFLICT(track_id) DO UPDATE SET
                    run = excluded.run, position = excluded.position",
                params![id.to_string(), after.run, sql_int(*position)],
            )?;
        }
        write_import(&tx, after)?;
        tx.commit()?;
        Ok(())
    }

    /// Queues the playlists of one page of the list, each with its place in the
    /// whole list, and gives the progress as stored.
    pub fn store_spotify_list(
        &self,
        playlists: &[(usize, SpotifyPlaylist)],
        mut after: SpotifyImport,
    ) -> Result<SpotifyImport, LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        for (ordinal, playlist) in playlists {
            // A list that shifted between two pages can name one twice.
            after.found += tx.execute(
                QUEUE,
                params![
                    playlist.spotify_id,
                    sql_int(*ordinal),
                    playlist.name,
                    playlist.cover_url,
                    playlist.marker
                ],
            )?;
        }
        let stored = settle(&tx, after)?;
        tx.commit()?;
        Ok(stored)
    }

    /// Puts the liked songs an update read, newest first, on top of those the
    /// import of `run` listed.
    pub fn add_spotify_likes(&self, songs: &[Track], run: u32) -> Result<(), LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let ids = songs
            .iter()
            .map(|song| tracks::ensure(&tx, song))
            .collect::<Result<Vec<_>, _>>()?;
        put_on_top(&tx, SourceKind::Spotify, run, &ids)?;
        tx.commit()?;
        Ok(())
    }

    /// Queues the playlists an update has to read, as the rest of the finished
    /// import `last`, and gives the progress as stored.
    pub fn queue_spotify_update(
        &self,
        playlists: &[SpotifyPlaylist],
        last: SpotifyImport,
    ) -> Result<SpotifyImport, LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        clear_queue(&tx)?;
        for (ordinal, playlist) in playlists.iter().enumerate() {
            tx.execute(
                QUEUE,
                params![
                    playlist.spotify_id,
                    sql_int(ordinal),
                    playlist.name,
                    playlist.cover_url,
                    playlist.marker
                ],
            )?;
        }
        let after = SpotifyImport {
            // An update has read the likes and the list, whatever an import
            // given up before it had.
            liked_done: true,
            list_done: true,
            found: playlists.len(),
            ..last
        };
        let stored = settle(&tx, after)?;
        tx.commit()?;
        Ok(stored)
    }

    /// The playlist to read next, in the order Spotify lists them.
    pub fn next_spotify_playlist(&self) -> Result<Option<QueuedPlaylist>, LibraryError> {
        let next = self
            .conn()
            .query_row(
                "SELECT spotify_id, name, cover_url, marker, next_offset FROM spotify_queue
                 ORDER BY ordinal, rowid LIMIT 1",
                [],
                |row| {
                    Ok(QueuedPlaylist {
                        playlist: SpotifyPlaylist {
                            spotify_id: row.get(0)?,
                            name: row.get(1)?,
                            cover_url: row.get(2)?,
                            marker: row.get(3)?,
                        },
                        next_offset: usize::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
                    })
                },
            )
            .optional()?;
        Ok(next)
    }

    /// Stores one page of a queued playlist, each song with its place in it;
    /// `queued` says where the page after it starts. The `complete` page also
    /// puts everything read in the local playlist, whose id is then given: until
    /// then that playlist stays as it was.
    pub fn store_spotify_entries(
        &self,
        queued: &QueuedPlaylist,
        songs: &[(usize, Track)],
        complete: bool,
        after: SpotifyImport,
    ) -> Result<(SpotifyImport, Option<String>), LibraryError> {
        let id = &queued.playlist.spotify_id;
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        for (position, song) in songs {
            let track = tracks::ensure(&tx, song)?;
            tx.execute(
                "INSERT OR REPLACE INTO spotify_staging (spotify_id, position, track_id)
                 VALUES (?1, ?2, ?3)",
                params![id, sql_int(*position), track.to_string()],
            )?;
        }
        let local = if complete {
            let local = playlists::replace_playlist(
                &tx,
                SourceKind::Spotify,
                queued.playlist.listed(),
                "FROM spotify_staging WHERE spotify_id = ?2",
            )?;
            tx.execute("DELETE FROM spotify_queue WHERE spotify_id = ?1", [id])?;
            Some(local)
        } else {
            tx.execute(
                "UPDATE spotify_queue SET next_offset = ?2, failures = 0 WHERE spotify_id = ?1",
                params![id, sql_int(queued.next_offset)],
            )?;
            None
        };
        let stored = settle(&tx, after)?;
        tx.commit()?;
        Ok((stored, local))
    }

    /// Counts a failed try at reading a queued playlist, and gives how many
    /// there have been since its last good page.
    pub fn fail_spotify_playlist(&self, spotify_id: &str) -> Result<usize, LibraryError> {
        let failures: i64 = self.conn().query_row(
            "UPDATE spotify_queue SET failures = failures + 1 WHERE spotify_id = ?1
             RETURNING failures",
            [spotify_id],
            |row| row.get(0),
        )?;
        Ok(usize::try_from(failures).unwrap_or(0))
    }

    /// Takes a playlist that cannot be read off the queue. A local copy from
    /// an earlier import stays.
    pub fn drop_spotify_playlist(
        &self,
        spotify_id: &str,
        after: SpotifyImport,
    ) -> Result<SpotifyImport, LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO left_out_playlists (playlist_id, marker, left_at)
             SELECT ?3, marker, ?2 FROM spotify_queue WHERE spotify_id = ?1",
            params![
                spotify_id,
                sql_int(self.now_ms()),
                PlaylistKey {
                    kind: SourceKind::Spotify,
                    remote_id: spotify_id,
                }
                .local_id()
            ],
        )?;
        tx.execute(
            "DELETE FROM spotify_queue WHERE spotify_id = ?1",
            [spotify_id],
        )?;
        let stored = settle(&tx, after)?;
        tx.commit()?;
        Ok(stored)
    }

    /// How many playlists are still to be read.
    pub fn spotify_queued(&self) -> Result<usize, LibraryError> {
        queued(&self.conn())
    }

    /// Ends the import, complete or given up. What it put in the library stays.
    pub fn end_spotify_import(&self) -> Result<(), LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        clear_queue(&tx)?;
        tx.execute("UPDATE spotify_import SET finished = 1", [])?;
        tx.commit()?;
        Ok(())
    }

    pub fn spotify_count(&self) -> Result<usize, LibraryError> {
        count(&self.conn())
    }

    /// Up to `limit` imported songs from `offset`: the latest import's in
    /// Spotify's order, then those only an earlier one saw.
    pub fn spotify_slice(&self, offset: usize, limit: usize) -> Result<TrackSlice, LibraryError> {
        let conn = self.conn();
        let mut ask = conn.prepare_cached(
            "SELECT track_id FROM spotify_likes ORDER BY run DESC, position, rowid
             LIMIT ?1 OFFSET ?2",
        )?;
        let ids: Vec<String> = ask
            .query_map(
                params![sql_int(limit.min(MAX_SLICE)), sql_int(offset)],
                |row| row.get(0),
            )?
            .collect::<Result<_, _>>()?;
        let ids: Vec<Uuid> = ids
            .iter()
            .filter_map(|id| Uuid::parse_str(id).ok())
            .collect();
        let rows = tracks::list_rows(&conn, &ids)?;
        Ok(TrackSlice {
            total: count(&conn)?,
            offset,
            tracks: rows,
        })
    }
}

/// Queues a playlist to read, unless the user deleted it.
const QUEUE: &str = "INSERT OR IGNORE INTO spotify_queue
    (spotify_id, ordinal, name, cover_url, marker)
    SELECT ?1, ?2, ?3, ?4, ?5 WHERE NOT EXISTS (
        SELECT 1 FROM ignored_playlists WHERE kind = 'spotify' AND remote_id = ?1)";

fn count(conn: &Connection) -> Result<usize, LibraryError> {
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM spotify_likes", [], |row| row.get(0))?;
    Ok(usize::try_from(count).unwrap_or(0))
}

fn queued(conn: &Connection) -> Result<usize, LibraryError> {
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM spotify_queue", [], |row| row.get(0))?;
    Ok(usize::try_from(count).unwrap_or(0))
}

/// The songs staged for the queued playlists go with them.
fn clear_queue(conn: &Connection) -> Result<(), LibraryError> {
    conn.execute("DELETE FROM spotify_queue", [])?;
    Ok(())
}

/// Writes the progress, finished once nothing is left to read.
fn settle(conn: &Connection, mut after: SpotifyImport) -> Result<SpotifyImport, LibraryError> {
    after.finished = after.liked_done && after.list_done && queued(conn)? == 0;
    write_import(conn, after)?;
    Ok(after)
}

fn read_import(conn: &Connection) -> Result<Option<SpotifyImport>, LibraryError> {
    let import = conn
        .query_row(
            "SELECT run, next_offset, total, finished, liked_done, list_offset, list_done, found
             FROM spotify_import WHERE id = 1",
            [],
            |row| {
                Ok(SpotifyImport {
                    run: row.get(0)?,
                    next_offset: usize::try_from(row.get::<_, i64>(1)?).unwrap_or(0),
                    total: row
                        .get::<_, Option<i64>>(2)?
                        .and_then(|total| usize::try_from(total).ok()),
                    finished: row.get(3)?,
                    liked_done: row.get(4)?,
                    list_offset: usize::try_from(row.get::<_, i64>(5)?).unwrap_or(0),
                    list_done: row.get(6)?,
                    found: usize::try_from(row.get::<_, i64>(7)?).unwrap_or(0),
                })
            },
        )
        .optional()?;
    Ok(import)
}

fn write_import(conn: &Connection, import: SpotifyImport) -> Result<(), LibraryError> {
    conn.execute(
        "INSERT OR REPLACE INTO spotify_import
            (id, run, next_offset, total, finished, liked_done, list_offset, list_done, found)
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            import.run,
            sql_int(import.next_offset),
            import.total.map(sql_int),
            import.finished,
            import.liked_done,
            sql_int(import.list_offset),
            import.list_done,
            sql_int(import.found)
        ],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{SourceKind, SourceRef};
    use crate::library::testing::{library_at, memory, reopen, song};

    fn imported(n: u128) -> Track {
        Track {
            sources: vec![SourceRef {
                kind: SourceKind::Spotify,
                id: format!("spotify{n:015}"),
            }],
            ..song(n)
        }
    }

    fn titles(library: &Library) -> Vec<String> {
        let slice = library.spotify_slice(0, 100).unwrap();
        slice.tracks.into_iter().map(|row| row.title).collect()
    }

    fn after(import: SpotifyImport, next_offset: usize, finished: bool) -> SpotifyImport {
        SpotifyImport {
            next_offset,
            total: Some(4),
            liked_done: finished,
            list_done: finished,
            finished,
            ..import
        }
    }

    #[test]
    fn two_pages_are_listed_in_spotifys_order_and_survive_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        let import = library.begin_spotify_import().unwrap();
        assert_eq!((import.next_offset, import.finished), (0, false));

        library
            .store_spotify_page(
                &[(0, imported(3)), (1, imported(1))],
                after(import, 2, false),
            )
            .unwrap();
        drop(library);
        let library = reopen(&path);
        let resumed = library.begin_spotify_import().unwrap();
        assert_eq!(resumed, after(import, 2, false));
        library
            .store_spotify_page(
                &[(2, imported(4)), (3, imported(2))],
                after(import, 4, true),
            )
            .unwrap();

        assert_eq!(titles(&library), ["Song 3", "Song 1", "Song 4", "Song 2"]);
        assert_eq!(library.spotify_count().unwrap(), 4);
        assert_eq!(
            library.spotify_import().unwrap(),
            Some(after(import, 4, true))
        );
        let slice = library.spotify_slice(1, 2).unwrap();
        assert_eq!((slice.total, slice.offset, slice.tracks.len()), (4, 1, 2));
        assert!(slice.tracks[0].unmatched);
        // Liked songs are the user's own: an import leaves them alone.
        assert_eq!(library.liked_count().unwrap(), 0);
    }

    #[test]
    fn a_new_import_adds_nothing_twice_and_leads_with_its_own_order() {
        let (library, _) = memory();
        let first = library.begin_spotify_import().unwrap();
        library
            .store_spotify_page(&[(0, imported(1)), (1, imported(2))], after(first, 2, true))
            .unwrap();

        let second = library.begin_spotify_import().unwrap();
        assert!(second.run > first.run);
        assert_eq!((second.next_offset, second.total), (0, None));
        // The same songs arrive under other ids, with a new one liked since.
        let mut again = imported(1);
        again.id = Uuid::from_u128(99);
        library
            .store_spotify_page(&[(0, imported(5)), (1, again)], after(second, 2, true))
            .unwrap();

        // Song 2 was not in this import: it stays, after the ones that were.
        assert_eq!(titles(&library), ["Song 5", "Song 1", "Song 2"]);
        assert_eq!(library.spotify_count().unwrap(), 3);
    }

    #[test]
    fn an_import_that_cannot_begin_changes_nothing() {
        let (library, _) = memory();
        let first = library.begin_spotify_import().unwrap();
        let finished = after(first, 1, true);
        library
            .store_spotify_page(&[(0, imported(1))], finished)
            .unwrap();
        library
            .conn()
            .execute_batch(
                "INSERT INTO spotify_queue (spotify_id, ordinal, name) VALUES ('left', 0, 'Left');
                 INSERT INTO spotify_unmatched (source_id, passed_over) VALUES ('passed', 1);
                 CREATE TEMP TRIGGER refuse_insert BEFORE INSERT ON main.spotify_import
                    BEGIN SELECT RAISE(ABORT, 'refused'); END;
                 CREATE TEMP TRIGGER refuse_update BEFORE UPDATE ON main.spotify_import
                    BEGIN SELECT RAISE(ABORT, 'refused'); END;",
            )
            .unwrap();

        assert!(library.begin_spotify_import().is_err());

        let kept: (i64, i64) = library
            .conn()
            .query_row(
                "SELECT (SELECT COUNT(*) FROM spotify_queue),
                        (SELECT COUNT(*) FROM spotify_unmatched WHERE passed_over)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(kept, (1, 1));
        assert_eq!(library.spotify_import().unwrap(), Some(finished));
    }

    #[test]
    fn giving_up_leaves_no_import_to_resume() {
        let (library, _) = memory();
        assert_eq!(library.spotify_import().unwrap(), None);
        let import = library.begin_spotify_import().unwrap();
        library
            .store_spotify_page(&[(0, imported(1))], after(import, 1, false))
            .unwrap();

        library.end_spotify_import().unwrap();

        assert!(library.spotify_import().unwrap().unwrap().finished);
        assert_eq!(library.spotify_count().unwrap(), 1);
    }
}
