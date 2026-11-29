//! The songs imported from the Spotify liked songs, in Spotify's order, and how
//! far the import has come.

use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use super::{Library, LibraryError, sql_int, tracks};
use crate::catalog::{MAX_SLICE, Track, TrackRow, TrackSlice};

/// How far an import has come, kept so it can go on after a restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpotifyImport {
    /// Rises with every new import. Its songs are listed ahead of older ones.
    pub run: u32,
    /// Where in the Spotify list the next page starts.
    pub next_offset: usize,
    /// How many songs Spotify says the list holds, once it has said.
    pub total: Option<usize>,
    pub finished: bool,
}

impl Library {
    pub fn spotify_import(&self) -> Result<Option<SpotifyImport>, LibraryError> {
        read_import(&self.conn())
    }

    /// The unfinished import, or else a new one from the start of the list.
    pub fn begin_spotify_import(&self) -> Result<SpotifyImport, LibraryError> {
        let conn = self.conn();
        let last = read_import(&conn)?;
        if let Some(unfinished) = last.filter(|import| !import.finished) {
            return Ok(unfinished);
        }
        let import = SpotifyImport {
            run: last.map_or(1, |import| import.run.saturating_add(1)),
            next_offset: 0,
            total: None,
            finished: false,
        };
        write_import(&conn, import)?;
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

    /// Gives up on an unfinished import. What it stored stays.
    pub fn end_spotify_import(&self) -> Result<(), LibraryError> {
        self.conn()
            .execute("UPDATE spotify_import SET finished = 1", [])?;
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
        let rows = ids
            .iter()
            .filter_map(|id| Uuid::parse_str(id).ok())
            .filter_map(|id| tracks::find(&conn, id).transpose())
            .map(|track| track.map(|track| TrackRow::from(&track)))
            .collect::<Result<_, _>>()?;
        Ok(TrackSlice {
            total: count(&conn)?,
            offset,
            tracks: rows,
        })
    }
}

fn count(conn: &Connection) -> Result<usize, LibraryError> {
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM spotify_likes", [], |row| row.get(0))?;
    Ok(usize::try_from(count).unwrap_or(0))
}

fn read_import(conn: &Connection) -> Result<Option<SpotifyImport>, LibraryError> {
    let import = conn
        .query_row(
            "SELECT run, next_offset, total, finished FROM spotify_import WHERE id = 1",
            [],
            |row| {
                Ok(SpotifyImport {
                    run: row.get(0)?,
                    next_offset: usize::try_from(row.get::<_, i64>(1)?).unwrap_or(0),
                    total: row
                        .get::<_, Option<i64>>(2)?
                        .and_then(|total| usize::try_from(total).ok()),
                    finished: row.get(3)?,
                })
            },
        )
        .optional()?;
    Ok(import)
}

fn write_import(conn: &Connection, import: SpotifyImport) -> Result<(), LibraryError> {
    conn.execute(
        "INSERT OR REPLACE INTO spotify_import (id, run, next_offset, total, finished)
         VALUES (1, ?1, ?2, ?3, ?4)",
        params![
            import.run,
            sql_int(import.next_offset),
            import.total.map(sql_int),
            import.finished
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
