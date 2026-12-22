//! The songs imported from the YouTube Music liked songs, in YouTube Music's
//! order, how far the import has come, and the playlists it is still reading.

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use uuid::Uuid;

use super::update::{Listable, ListedPlaylist, PlaylistKey, put_on_top};
use super::{Library, LibraryError, playlists, sql_int, tracks};
use crate::catalog::{MAX_SLICE, SourceKind, Track, TrackSlice};

/// A playlist as YouTube Music lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YoutubePlaylist {
    pub youtube_id: String,
    pub name: String,
    pub cover_url: Option<String>,
    /// What changes with its songs, if YouTube Music says.
    pub marker: Option<String>,
}

/// One row of a list of songs, as an import read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum YoutubeEntry {
    Song(Track),
    /// The video of a song that is gone or cannot be played. It is kept only if
    /// the library already knows it.
    Unavailable(String),
}

/// How far an import has come, kept so it can go on after a restart. It reads
/// the liked songs, then the list of playlists, then each playlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YoutubeImport {
    /// Rises with every new import. Its songs are listed ahead of older ones.
    pub run: u32,
    /// The sign-in it was last read with.
    pub login: String,
    /// A digest of the account it reads, once a reply has named it.
    pub owner: Option<String>,
    /// Where the list being read goes on. `None` for its first page.
    pub next_page: Option<String>,
    /// How many pages of that list have been read.
    pub pages: usize,
    /// Unreadable replies for that list, until it ends or gets past the page
    /// that failed.
    pub failures: usize,
    /// The furthest page of that list that failed, counted from 0.
    pub failed_page: Option<usize>,
    /// How many liked songs have been kept.
    pub read: usize,
    pub liked_done: bool,
    pub list_done: bool,
    /// How many playlists the list has named.
    pub found: usize,
    /// Nothing is left to read.
    pub finished: bool,
}

impl Listable for YoutubePlaylist {
    fn listed(&self) -> ListedPlaylist<'_> {
        ListedPlaylist {
            service_id: &self.youtube_id,
            name: &self.name,
            cover_url: self.cover_url.as_deref(),
            marker: self.marker.as_deref(),
        }
    }
}

impl Library {
    pub fn youtube_import(&self) -> Result<Option<YoutubeImport>, LibraryError> {
        read_import(&self.conn())
    }

    /// The unfinished import as it stands, or else a new one from the start for
    /// the sign-in `login`.
    pub fn begin_youtube_import(&self, login: &str) -> Result<YoutubeImport, LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let last = read_import(&tx)?;
        if let Some(unfinished) = last.as_ref().filter(|import| !import.finished) {
            return Ok(unfinished.clone());
        }
        let import = start_over(&tx, last.as_ref(), login, None)?;
        tx.commit()?;
        Ok(import)
    }

    /// Takes the unfinished import up with another sign-in, whose account is
    /// `owner`. It goes on where it was if that is the account it was reading;
    /// otherwise it starts over.
    pub fn take_up_youtube_import(
        &self,
        login: &str,
        owner: Option<&str>,
    ) -> Result<YoutubeImport, LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let last = read_import(&tx)?;
        let import = match &last {
            Some(import) if import.owner.is_some() && import.owner.as_deref() == owner => {
                let import = YoutubeImport {
                    login: login.to_owned(),
                    ..import.clone()
                };
                write_import(&tx, &import)?;
                import
            }
            _ => start_over(&tx, last.as_ref(), login, owner)?,
        };
        tx.commit()?;
        Ok(import)
    }

    /// Stores one page of liked songs and the progress after it, all or
    /// nothing. The songs take the places after those already read.
    pub fn store_youtube_likes(
        &self,
        entries: &[YoutubeEntry],
        after: &YoutubeImport,
    ) -> Result<YoutubeImport, LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let mut after = after.clone();
        for entry in entries {
            let Some(id) = keep(&tx, entry)? else {
                continue;
            };
            tx.execute(
                "INSERT INTO youtube_likes (track_id, run, position) VALUES (?1, ?2, ?3)
                 ON CONFLICT(track_id) DO UPDATE SET
                    run = excluded.run, position = excluded.position",
                params![id.to_string(), after.run, sql_int(after.read)],
            )?;
            after.read += 1;
        }
        let stored = settle(&tx, &after)?;
        tx.commit()?;
        Ok(stored)
    }

    /// Queues the playlists of one page of the list, after those already
    /// queued, and gives the progress as stored.
    pub fn store_youtube_list(
        &self,
        playlists: &[YoutubePlaylist],
        after: &YoutubeImport,
    ) -> Result<YoutubeImport, LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let mut after = after.clone();
        for playlist in playlists {
            // A list that shifted between two pages can name one twice.
            after.found += tx.execute(
                QUEUE,
                params![
                    playlist.youtube_id,
                    sql_int(after.found),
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
    pub fn add_youtube_likes(
        &self,
        entries: &[YoutubeEntry],
        run: u32,
    ) -> Result<(), LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let mut ids = Vec::with_capacity(entries.len());
        for entry in entries {
            ids.extend(keep(&tx, entry)?);
        }
        put_on_top(&tx, SourceKind::YouTube, run, &ids)?;
        tx.commit()?;
        Ok(())
    }

    /// Queues the playlists an update has to read, as the rest of the finished
    /// import `last`, and gives the progress as stored.
    pub fn queue_youtube_update(
        &self,
        playlists: &[YoutubePlaylist],
        last: &YoutubeImport,
    ) -> Result<YoutubeImport, LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM youtube_queue", [])?;
        for (ordinal, playlist) in playlists.iter().enumerate() {
            tx.execute(
                QUEUE,
                params![
                    playlist.youtube_id,
                    sql_int(ordinal),
                    playlist.name,
                    playlist.cover_url,
                    playlist.marker
                ],
            )?;
        }
        let after = YoutubeImport {
            next_page: None,
            pages: 0,
            failures: 0,
            failed_page: None,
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

    /// The playlist to read next, in the order YouTube Music lists them.
    pub fn next_youtube_playlist(&self) -> Result<Option<YoutubePlaylist>, LibraryError> {
        let next = self
            .conn()
            .query_row(
                "SELECT youtube_id, name, cover_url, marker FROM youtube_queue
                 ORDER BY ordinal, rowid LIMIT 1",
                [],
                playlist_of,
            )
            .optional()?;
        Ok(next)
    }

    /// Stages one page of a queued playlist's songs. With its `last` page the
    /// local playlist is written, and its id given.
    pub fn store_youtube_entries(
        &self,
        youtube_id: &str,
        entries: &[YoutubeEntry],
        last: bool,
        after: &YoutubeImport,
    ) -> Result<(YoutubeImport, Option<String>), LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        for entry in entries {
            let Some(id) = keep(&tx, entry)? else {
                continue;
            };
            tx.execute(
                "INSERT INTO youtube_staging (youtube_id, position, track_id)
                 SELECT ?1, COALESCE(MAX(position) + 1, 0), ?2
                 FROM youtube_staging WHERE youtube_id = ?1",
                params![youtube_id, id.to_string()],
            )?;
        }
        let wrote = if last {
            complete(&tx, youtube_id)?
        } else {
            None
        };
        let stored = settle(&tx, after)?;
        tx.commit()?;
        Ok((stored, wrote))
    }

    /// Takes a playlist that cannot be read off the queue. A local copy from
    /// an earlier import stays.
    pub fn drop_youtube_playlist(
        &self,
        youtube_id: &str,
        after: &YoutubeImport,
    ) -> Result<YoutubeImport, LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO left_out_playlists (playlist_id, marker, left_at)
             SELECT ?3, marker, ?2 FROM youtube_queue WHERE youtube_id = ?1",
            params![
                youtube_id,
                sql_int(self.now_ms()),
                PlaylistKey {
                    kind: SourceKind::YouTube,
                    remote_id: youtube_id,
                }
                .local_id()
            ],
        )?;
        tx.execute(
            "DELETE FROM youtube_queue WHERE youtube_id = ?1",
            [youtube_id],
        )?;
        let stored = settle(&tx, after)?;
        tx.commit()?;
        Ok(stored)
    }

    /// Stores the progress alone.
    pub fn keep_youtube_progress(
        &self,
        after: &YoutubeImport,
    ) -> Result<YoutubeImport, LibraryError> {
        settle(&self.conn(), after)
    }

    /// Sets the list being read back to its first page, for one whose way on no
    /// longer works.
    pub fn rewind_youtube_list(
        &self,
        after: &YoutubeImport,
    ) -> Result<YoutubeImport, LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let mut after = YoutubeImport {
            next_page: None,
            pages: 0,
            ..after.clone()
        };
        if !after.liked_done {
            after.read = 0;
        } else if !after.list_done {
            tx.execute("DELETE FROM youtube_queue", [])?;
            after.found = 0;
        } else {
            tx.execute(
                "DELETE FROM youtube_staging WHERE youtube_id = (
                    SELECT youtube_id FROM youtube_queue ORDER BY ordinal, rowid LIMIT 1
                 )",
                [],
            )?;
        }
        let stored = settle(&tx, &after)?;
        tx.commit()?;
        Ok(stored)
    }

    /// How many playlists are still to be read.
    pub fn youtube_queued(&self) -> Result<usize, LibraryError> {
        queued(&self.conn())
    }

    /// Ends the import, complete or given up. What it put in the library stays.
    pub fn end_youtube_import(&self) -> Result<(), LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        // The staged songs go with their playlists.
        tx.execute("DELETE FROM youtube_queue", [])?;
        tx.execute("UPDATE youtube_import SET finished = 1", [])?;
        tx.commit()?;
        Ok(())
    }

    pub fn youtube_count(&self) -> Result<usize, LibraryError> {
        count(&self.conn())
    }

    /// Every imported liked song by id: the latest import's in YouTube Music's
    /// order, then those only an earlier one saw.
    pub fn youtube_list(&self) -> Result<Vec<Uuid>, LibraryError> {
        liked_ids(&self.conn(), -1, 0)
    }

    /// Up to `limit` imported liked songs from `offset`, in the same order.
    pub fn youtube_slice(&self, offset: usize, limit: usize) -> Result<TrackSlice, LibraryError> {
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
const QUEUE: &str = "INSERT OR IGNORE INTO youtube_queue
    (youtube_id, ordinal, name, cover_url, marker)
    SELECT ?1, ?2, ?3, ?4, ?5 WHERE NOT EXISTS (
        SELECT 1 FROM ignored_playlists WHERE kind = 'youtube' AND remote_id = ?1)";

/// A new import from the start, in place of the `last` one.
fn start_over(
    conn: &Connection,
    last: Option<&YoutubeImport>,
    login: &str,
    owner: Option<&str>,
) -> Result<YoutubeImport, LibraryError> {
    let import = YoutubeImport {
        run: last.map_or(1, |import| import.run.saturating_add(1)),
        login: login.to_owned(),
        // With the same sign-in it is still the same account, should this
        // import be given up before a reply names it.
        owner: owner.map(str::to_owned).or_else(|| {
            last.filter(|import| import.login == login)
                .and_then(|import| import.owner.clone())
        }),
        next_page: None,
        pages: 0,
        failures: 0,
        failed_page: None,
        read: 0,
        liked_done: false,
        list_done: false,
        found: 0,
        finished: false,
    };
    conn.execute("DELETE FROM youtube_queue", [])?;
    write_import(conn, &import)?;
    Ok(import)
}

/// The Track an entry stands for, stored. `None` for a song that cannot be
/// played and that the library does not know.
fn keep(tx: &Transaction<'_>, entry: &YoutubeEntry) -> Result<Option<Uuid>, LibraryError> {
    match entry {
        YoutubeEntry::Song(track) => Ok(Some(tracks::ensure(tx, track)?)),
        YoutubeEntry::Unavailable(video) => {
            let known: Option<String> = tx
                .query_row(
                    "SELECT track_id FROM track_sources
                     WHERE kind = 'youtube' AND source_id = ?1",
                    [video],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(known.and_then(|id| Uuid::parse_str(&id).ok()))
        }
    }
}

/// A negative `limit` is no limit.
fn liked_ids(conn: &Connection, limit: i64, offset: i64) -> Result<Vec<Uuid>, LibraryError> {
    let mut ask = conn.prepare_cached(
        "SELECT track_id FROM youtube_likes ORDER BY run DESC, position, rowid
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

/// Writes the local playlist and takes it off the queue.
fn complete(tx: &Transaction<'_>, youtube_id: &str) -> Result<Option<String>, LibraryError> {
    let ready = tx
        .query_row(
            "SELECT youtube_id, name, cover_url, marker FROM youtube_queue WHERE youtube_id = ?1",
            [youtube_id],
            playlist_of,
        )
        .optional()?;
    let Some(playlist) = ready else {
        return Ok(None);
    };
    let local = playlists::replace_playlist(
        tx,
        SourceKind::YouTube,
        playlist.listed(),
        "FROM youtube_staging WHERE youtube_id = ?2",
    )?;
    tx.execute(
        "DELETE FROM youtube_queue WHERE youtube_id = ?1",
        [youtube_id],
    )?;
    Ok(Some(local))
}

fn playlist_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<YoutubePlaylist> {
    Ok(YoutubePlaylist {
        youtube_id: row.get(0)?,
        name: row.get(1)?,
        cover_url: row.get(2)?,
        marker: row.get(3)?,
    })
}

fn count(conn: &Connection) -> Result<usize, LibraryError> {
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM youtube_likes", [], |row| row.get(0))?;
    Ok(usize::try_from(count).unwrap_or(0))
}

fn queued(conn: &Connection) -> Result<usize, LibraryError> {
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM youtube_queue", [], |row| row.get(0))?;
    Ok(usize::try_from(count).unwrap_or(0))
}

/// Writes the progress, finished once nothing is left to read.
fn settle(conn: &Connection, after: &YoutubeImport) -> Result<YoutubeImport, LibraryError> {
    let finished = after.liked_done && after.list_done && queued(conn)? == 0;
    let stored = YoutubeImport {
        finished,
        ..after.clone()
    };
    write_import(conn, &stored)?;
    Ok(stored)
}

fn read_import(conn: &Connection) -> Result<Option<YoutubeImport>, LibraryError> {
    let number = |n: i64| usize::try_from(n).unwrap_or(0);
    let import = conn
        .query_row(
            "SELECT run, login, owner, next_page, pages, failures, read, liked_done, list_done,
                    found, finished, failed_page
             FROM youtube_import WHERE id = 1",
            [],
            |row| {
                Ok(YoutubeImport {
                    run: row.get(0)?,
                    login: row.get(1)?,
                    owner: row.get(2)?,
                    next_page: row.get(3)?,
                    pages: number(row.get(4)?),
                    failures: number(row.get(5)?),
                    read: number(row.get(6)?),
                    liked_done: row.get(7)?,
                    list_done: row.get(8)?,
                    found: number(row.get(9)?),
                    finished: row.get(10)?,
                    failed_page: row.get::<_, Option<i64>>(11)?.map(number),
                })
            },
        )
        .optional()?;
    Ok(import)
}

fn write_import(conn: &Connection, import: &YoutubeImport) -> Result<(), LibraryError> {
    conn.execute(
        "INSERT OR REPLACE INTO youtube_import
            (id, run, login, owner, next_page, pages, failures, read, liked_done, list_done,
             found, finished, failed_page)
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            import.run,
            import.login,
            import.owner,
            import.next_page,
            sql_int(import.pages),
            sql_int(import.failures),
            sql_int(import.read),
            import.liked_done,
            import.list_done,
            sql_int(import.found),
            import.finished,
            import.failed_page.map(sql_int)
        ],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::SourceKind;
    use crate::library::testing::{library_at, memory, reopen, song};

    fn read(n: u128) -> YoutubeEntry {
        YoutubeEntry::Song(song(n))
    }

    /// The video of [`song`] `n`, as a row that cannot be played names it.
    fn gone(n: u128) -> YoutubeEntry {
        YoutubeEntry::Unavailable(song(n).sources[0].id.clone())
    }

    fn mix(id: &str) -> YoutubePlaylist {
        YoutubePlaylist {
            marker: None,
            youtube_id: id.to_owned(),
            name: format!("Mix {id}"),
            cover_url: None,
        }
    }

    fn titles(library: &Library, playlist: &str) -> Vec<String> {
        let slice = library.playlist_slice(playlist, 0, 100).unwrap();
        slice.tracks.into_iter().map(|row| row.title).collect()
    }

    fn likes(library: &Library) -> Vec<String> {
        let slice = library.youtube_slice(0, 100).unwrap();
        slice.tracks.into_iter().map(|row| row.title).collect()
    }

    fn page(library: &Library, entries: &[YoutubeEntry], import: &YoutubeImport, last: bool) {
        let after = YoutubeImport {
            next_page: (!last).then(|| "b:next".to_owned()),
            pages: import.pages + 1,
            liked_done: last,
            ..import.clone()
        };
        library.store_youtube_likes(entries, &after).unwrap();
    }

    /// A new import that has read its likes and listed `ids`.
    fn listed(library: &Library, ids: &[&str]) -> YoutubeImport {
        let started = library.begin_youtube_import("login").unwrap();
        let done = YoutubeImport {
            liked_done: true,
            list_done: true,
            ..started
        };
        let playlists: Vec<_> = ids.iter().map(|id| mix(id)).collect();
        library.store_youtube_list(&playlists, &done).unwrap()
    }

    #[test]
    fn two_pages_of_likes_keep_their_order_and_survive_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        let first = library.begin_youtube_import("login").unwrap();
        page(&library, &[read(3), read(1)], &first, false);
        drop(library);

        let library = reopen(&path);
        let resumed = library.begin_youtube_import("login").unwrap();
        assert_eq!(resumed.next_page.as_deref(), Some("b:next"));
        assert_eq!((resumed.read, resumed.run), (2, first.run));
        page(&library, &[read(4), read(2)], &resumed, true);

        assert_eq!(likes(&library), ["Song 3", "Song 1", "Song 4", "Song 2"]);
        assert_eq!(
            library.youtube_list().unwrap(),
            [3, 1, 4, 2].map(|n| song(n).id)
        );
        let slice = library.youtube_slice(1, 2).unwrap();
        assert_eq!((slice.total, slice.offset, slice.tracks.len()), (4, 1, 2));
        // Liked songs are the user's own: an import leaves them alone.
        assert_eq!(library.liked_count().unwrap(), 0);
    }

    #[test]
    fn a_new_import_adds_nothing_twice_and_leads_with_its_own_order() {
        let (library, _) = memory();
        let first = library.begin_youtube_import("login").unwrap();
        page(&library, &[read(1), read(2)], &first, true);
        library.end_youtube_import().unwrap();

        let second = library.begin_youtube_import("login").unwrap();
        assert!(second.run > first.run);
        assert_eq!((second.read, second.next_page.clone()), (0, None));
        page(&library, &[read(5), read(1)], &second, true);

        assert_eq!(likes(&library), ["Song 5", "Song 1", "Song 2"]);
        assert_eq!(library.youtube_count().unwrap(), 3);
    }

    #[test]
    fn a_song_that_cannot_be_played_is_kept_only_if_it_is_known() {
        let (library, _) = memory();
        library.keep(&song(2)).unwrap();
        let first = library.begin_youtube_import("login").unwrap();

        page(&library, &[gone(1), gone(2), read(3)], &first, true);

        assert_eq!(likes(&library), ["Song 2", "Song 3"]);
        assert_eq!(library.youtube_import().unwrap().unwrap().read, 2);
        assert_eq!(library.track(song(1).id).unwrap(), None);
    }

    #[test]
    fn the_same_account_goes_on_and_another_one_starts_over() {
        let (library, _) = memory();
        let first = library.begin_youtube_import("login").unwrap();
        let first = YoutubeImport {
            owner: Some("owner".to_owned()),
            ..first
        };
        page(&library, &[read(1)], &first, false);

        let again = library
            .take_up_youtube_import("second", Some("owner"))
            .unwrap();
        assert_eq!((again.run, again.read), (first.run, 1));
        assert_eq!(again.next_page.as_deref(), Some("b:next"));
        assert_eq!(again.login, "second");

        let other = library
            .take_up_youtube_import("third", Some("someone else"))
            .unwrap();
        assert!(other.run > first.run);
        assert_eq!((other.read, other.next_page), (0, None));
        // What was imported stays.
        assert_eq!(library.youtube_count().unwrap(), 1);

        // An account that cannot be told apart starts over too.
        let unknown = library.take_up_youtube_import("fourth", None).unwrap();
        assert!(unknown.run > other.run);
    }

    #[test]
    fn a_playlist_is_written_with_its_last_page_and_can_be_changed() {
        let (library, _) = memory();
        let stored = listed(&library, &["PL9"]);
        assert_eq!((stored.found, stored.finished), (1, false));
        assert_eq!(library.next_youtube_playlist().unwrap(), Some(mix("PL9")));

        let (stored, wrote) = library
            .store_youtube_entries("PL9", &[read(1), read(2)], false, &stored)
            .unwrap();
        assert_eq!(wrote, None);
        assert!(library.playlists().unwrap().is_empty());

        let (stored, wrote) = library
            .store_youtube_entries("PL9", &[gone(7), read(1)], true, &stored)
            .unwrap();

        let wrote = wrote.expect("written");
        assert!(stored.finished);
        assert_eq!(wrote, "youtube-PL9");
        assert_eq!(titles(&library, &wrote), ["Song 1", "Song 2", "Song 1"]);
        let summary = library.playlist(&wrote).unwrap();
        assert_eq!(summary.imported_from, Some(SourceKind::YouTube));
        assert_eq!(summary.name, "Mix PL9");
        // It is the user's to change here, like any playlist.
        library.rename_playlist(&wrote, "Mine").unwrap();
        library.add_to_playlist(&wrote, &song(2)).unwrap();
        assert!(
            library
                .remove_from_playlist(&wrote, 0, song(1).id)
                .unwrap()
                .is_some()
        );
        library.delete_playlist(&wrote).unwrap();
        assert_eq!(library.ignored_playlists().unwrap().len(), 1);
    }

    #[test]
    fn a_new_import_writes_a_playlist_again_in_place() {
        let (library, _) = memory();
        let write = |songs: &[YoutubeEntry]| {
            let stored = listed(&library, &["PL9"]);
            let (_, wrote) = library
                .store_youtube_entries("PL9", songs, true, &stored)
                .unwrap();
            wrote.expect("written")
        };
        let first = write(&[read(1), read(2)]);

        let again = write(&[read(2), read(1)]);

        assert_eq!(first, again);
        // The songs it holds stay as they are; only new ones would be added.
        assert_eq!(titles(&library, &again), ["Song 1", "Song 2"]);
        assert_eq!(library.playlists().unwrap().len(), 1);
    }

    #[test]
    fn rewinding_a_playlist_forgets_only_what_was_staged_for_it() {
        let (library, _) = memory();
        let stored = listed(&library, &["PL9", "PL10"]);
        let reading = YoutubeImport {
            next_page: Some("b:next".to_owned()),
            pages: 1,
            failures: 2,
            failed_page: Some(1),
            ..stored
        };
        library
            .store_youtube_entries("PL9", &[read(1)], false, &reading)
            .unwrap();

        let rewound = library.rewind_youtube_list(&reading).unwrap();

        assert_eq!((rewound.next_page.clone(), rewound.pages), (None, 0));
        assert_eq!((rewound.failures, rewound.found), (2, 2));
        let kept = library.youtube_import().unwrap().unwrap();
        assert_eq!(kept.failed_page, Some(1));
        let (_, wrote) = library
            .store_youtube_entries("PL9", &[read(2)], true, &rewound)
            .unwrap();
        assert_eq!(titles(&library, &wrote.unwrap()), ["Song 2"]);
    }

    #[test]
    fn a_dropped_or_cancelled_playlist_leaves_the_local_copy() {
        let (library, _) = memory();
        let mut stored = listed(&library, &["PL9", "PL10"]);
        for (id, n) in [("PL9", 1), ("PL10", 2)] {
            (stored, _) = library
                .store_youtube_entries(id, &[read(n)], true, &stored)
                .unwrap();
        }
        assert!(stored.finished);

        // The next import drops one, and is given up halfway through the other.
        let stored = listed(&library, &["PL9", "PL10"]);
        let stored = library.drop_youtube_playlist("PL9", &stored).unwrap();
        assert_eq!(library.youtube_queued().unwrap(), 1);
        assert!(!stored.finished);
        library
            .store_youtube_entries("PL10", &[read(3)], false, &stored)
            .unwrap();
        library.end_youtube_import().unwrap();

        assert!(library.youtube_import().unwrap().unwrap().finished);
        assert_eq!(library.youtube_queued().unwrap(), 0);
        assert_eq!(titles(&library, "youtube-PL9"), ["Song 1"]);
        assert_eq!(titles(&library, "youtube-PL10"), ["Song 2"]);
    }

    #[test]
    fn imported_likes_count_for_the_recommender_and_the_artists() {
        let (library, _) = memory();
        let first = library.begin_youtube_import("login").unwrap();
        page(&library, &[read(1)], &first, true);
        library.keep(&song(2)).unwrap();

        let liked: Vec<_> = library
            .listening()
            .unwrap()
            .songs
            .into_iter()
            .filter(|song| song.liked)
            .map(|song| song.track.id)
            .collect();

        assert_eq!(liked, [song(1).id]);
        assert_eq!(library.artists().unwrap()[0].track_count, 1);
    }
}
