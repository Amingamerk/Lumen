//! What an update of an import reads and writes: which liked songs the last
//! import listed, new ones put on top of them, and which listed playlists are
//! new. A playlist already imported is not read by an update: pulling its new
//! songs is its own request.

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use uuid::Uuid;

use super::{Library, LibraryError, sql_int, tracks};
use crate::catalog::SourceKind;

/// How long a left out playlist that its service says nothing of waits for its
/// next try.
const RETRY_AFTER_MS: u64 = 7 * 24 * 60 * 60 * 1000;

/// A playlist as a service lists it now.
#[derive(Debug, Clone, Copy)]
pub struct ListedPlaylist<'a> {
    pub service_id: &'a str,
    pub name: &'a str,
    pub cover_url: Option<&'a str>,
    /// What changes when the playlist's songs do, if the service says.
    pub marker: Option<&'a str>,
}

/// A playlist of a service that knows how it is listed.
pub trait Listable {
    fn listed(&self) -> ListedPlaylist<'_>;
}

/// The name and the songs of a local playlist, to tell whether reading it again
/// changed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistContent {
    name: String,
    songs: Vec<String>,
}

/// What an update has to do about a listed playlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listed {
    /// New here: it has to be read.
    Read {
        playlist: String,
    },
    /// Its songs are as they were; its name or cover was written anew.
    Refreshed {
        playlist: String,
        renamed: bool,
    },
    Unchanged,
}

/// An imported playlist as the local copy has it, to read it at its service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedPlaylist {
    pub kind: SourceKind,
    /// The id the service knows it by.
    pub remote_id: String,
    pub name: String,
    pub cover_url: Option<String>,
    pub marker: Option<String>,
}

/// An imported playlist as its service knows it. The one place that says what
/// id its local copy goes by.
#[derive(Debug, Clone, Copy)]
pub(super) struct PlaylistKey<'a> {
    pub kind: SourceKind,
    pub remote_id: &'a str,
}

impl PlaylistKey<'_> {
    pub fn local_id(self) -> String {
        format!("{}-{}", tracks::kind_name(self.kind), self.remote_id)
    }
}

/// The table of the liked songs imported from `kind`.
fn likes_table(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::YouTube => "youtube_likes",
        SourceKind::SoundCloud => "soundcloud_likes",
        SourceKind::Spotify => "spotify_likes",
    }
}

/// A new picture is asked for under a new id, so an old one is not shown.
pub(super) fn cover_id(url: Option<&str>) -> Option<String> {
    url.map(|url| Uuid::new_v5(&Uuid::NAMESPACE_URL, url.as_bytes()).to_string())
}

fn content(conn: &Connection, playlist: &str) -> Result<Option<PlaylistContent>, LibraryError> {
    let name: Option<String> = conn
        .query_row(
            "SELECT name FROM playlists WHERE id = ?1",
            [playlist],
            |row| row.get(0),
        )
        .optional()?;
    let Some(name) = name else { return Ok(None) };
    let mut ask = conn.prepare_cached(
        "SELECT track_id FROM playlist_entries WHERE playlist_id = ?1 ORDER BY position",
    )?;
    let songs = ask
        .query_map([playlist], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(Some(PlaylistContent { name, songs }))
}

/// Puts the songs `ids`, newest first, ahead of the liked songs the import of
/// `run` listed. One already among them moves there.
pub(super) fn put_on_top(
    tx: &Transaction<'_>,
    kind: SourceKind,
    run: u32,
    ids: &[Uuid],
) -> Result<(), LibraryError> {
    let table = likes_table(kind);
    let mut seen = std::collections::HashSet::new();
    let ids: Vec<&Uuid> = ids.iter().filter(|id| seen.insert(**id)).collect();
    let first: i64 = tx.query_row(
        &format!("SELECT COALESCE(MIN(position), 0) FROM {table} WHERE run = ?1"),
        [run],
        |row| row.get(0),
    )?;
    let mut insert = tx.prepare(&format!(
        "INSERT INTO {table} (track_id, run, position) VALUES (?1, ?2, ?3)
         ON CONFLICT(track_id) DO UPDATE SET run = excluded.run, position = excluded.position"
    ))?;
    let start = first - sql_int(ids.len());
    for (position, id) in (start..).zip(ids) {
        insert.execute(params![id.to_string(), run, position])?;
    }
    Ok(())
}

impl Library {
    /// Whether the song `source_id` of `kind` is among the liked songs the
    /// import of `run`, or an update since, listed.
    pub fn liked_by_import(
        &self,
        kind: SourceKind,
        source_id: &str,
        run: u32,
    ) -> Result<bool, LibraryError> {
        let table = likes_table(kind);
        Ok(self
            .conn()
            .query_row(
                &format!(
                    "SELECT 1 FROM {table} l JOIN track_sources s ON s.track_id = l.track_id
                     WHERE s.kind = ?1 AND s.source_id = ?2 AND l.run = ?3"
                ),
                params![tracks::kind_name(kind), source_id, run],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Whether the library has the song `source_id` of `kind`.
    pub fn has_source(&self, kind: SourceKind, source_id: &str) -> Result<bool, LibraryError> {
        Ok(self
            .conn()
            .query_row(
                "SELECT 1 FROM track_sources WHERE kind = ?1 AND source_id = ?2",
                params![tracks::kind_name(kind), source_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// How many liked songs from `kind` the import of `run`, or an update
    /// since, listed.
    pub fn import_like_count(&self, kind: SourceKind, run: u32) -> Result<usize, LibraryError> {
        let table = likes_table(kind);
        let count: i64 = self.conn().query_row(
            &format!("SELECT COUNT(*) FROM {table} WHERE run = ?1"),
            [run],
            |row| row.get(0),
        )?;
        Ok(usize::try_from(count).unwrap_or(0))
    }

    /// The latest import of `kind` that any of its liked songs here is listed
    /// under, if there are any.
    pub fn latest_likes_run(&self, kind: SourceKind) -> Result<Option<u32>, LibraryError> {
        let table = likes_table(kind);
        Ok(self
            .conn()
            .query_row(&format!("SELECT MAX(run) FROM {table}"), [], |row| {
                row.get(0)
            })?)
    }

    /// Whether any playlist imported from `kind` is here.
    pub fn has_imported_playlists(&self, kind: SourceKind) -> Result<bool, LibraryError> {
        let col = match kind {
            SourceKind::YouTube => "youtube_id",
            SourceKind::SoundCloud => "soundcloud_id",
            SourceKind::Spotify => "spotify_id",
        };
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT 1 FROM playlists WHERE {col} IS NOT NULL LIMIT 1"),
                [],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// The import whose liked songs an update goes on from: `run`, unless it
    /// listed none, as one given up before it read any.
    pub fn likes_run(&self, kind: SourceKind, run: u32) -> Result<u32, LibraryError> {
        if self.import_like_count(kind, run)? > 0 {
            return Ok(run);
        }
        Ok(self.latest_likes_run(kind)?.unwrap_or(run))
    }

    /// Whether a playlist imported from `kind` is here.
    pub fn has_imported_playlist(
        &self,
        kind: SourceKind,
        service_id: &str,
    ) -> Result<bool, LibraryError> {
        let key = PlaylistKey {
            kind,
            remote_id: service_id,
        };
        self.has_playlist(&key.local_id())
    }

    /// Compares a listed playlist with the local copy. One that is not here yet
    /// has to be read; one that is here is never read again by an update, and
    /// only takes a new name and cover from the list (a name the user chose
    /// stays). A playlist the user deleted is never read again. One that could
    /// not be read and is not here is left alone until it is listed otherwise
    /// than it was then, or, where the service says nothing, for a week.
    pub fn see_listed_playlist(
        &self,
        kind: SourceKind,
        listed: ListedPlaylist<'_>,
    ) -> Result<Listed, LibraryError> {
        let id = PlaylistKey {
            kind,
            remote_id: listed.service_id,
        }
        .local_id();
        let conn = self.conn();
        let ignored = conn
            .query_row(
                "SELECT 1 FROM ignored_playlists WHERE kind = ?1 AND remote_id = ?2",
                params![tracks::kind_name(kind), listed.service_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if ignored {
            return Ok(Listed::Unchanged);
        }
        let local: Option<(String, Option<String>, bool)> = conn
            .query_row(
                "SELECT name, cover_url, locally_renamed FROM playlists WHERE id = ?1",
                [&id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((name, cover_url, renamed_here)) = local else {
            let left_out: Option<(Option<String>, i64)> = conn
                .query_row(
                    "SELECT marker, left_at FROM left_out_playlists WHERE playlist_id = ?1",
                    [&id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let waits = left_out.is_some_and(|(marker, left_at)| {
                // Either way from now, so a clock that was set back does not
                // hold it for longer.
                let waited = sql_int(self.now_ms()).abs_diff(left_at);
                marker.as_deref() == listed.marker && (marker.is_some() || waited < RETRY_AFTER_MS)
            });
            return Ok(if waits {
                Listed::Unchanged
            } else {
                Listed::Read { playlist: id }
            });
        };
        let new_name = if renamed_here { &name } else { listed.name };
        if *new_name == name && cover_url.as_deref() == listed.cover_url {
            return Ok(Listed::Unchanged);
        }
        conn.execute(
            "UPDATE playlists SET name = ?2, cover_url = ?3, cover_id = ?4 WHERE id = ?1",
            params![id, new_name, listed.cover_url, cover_id(listed.cover_url)],
        )?;
        Ok(Listed::Refreshed {
            renamed: *new_name != name,
            playlist: id,
        })
    }

    /// The imported playlist `id` as the local copy has it. `None` for one of
    /// the user's own, and an error for one that is not here.
    pub fn imported_playlist(&self, id: &str) -> Result<Option<ImportedPlaylist>, LibraryError> {
        let conn = self.conn();
        let Some((kind, remote_id, name)) = super::playlists::origin(&conn, id)? else {
            return Ok(None);
        };
        let (cover_url, marker) = conn.query_row(
            "SELECT cover_url, marker FROM playlists WHERE id = ?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok(Some(ImportedPlaylist {
            kind,
            remote_id,
            name,
            cover_url,
            marker,
        }))
    }

    /// What the local playlist holds, if it is there.
    pub fn playlist_content(&self, id: &str) -> Result<Option<PlaylistContent>, LibraryError> {
        content(&self.conn(), id)
    }
}

#[cfg(test)]
impl Library {
    /// Runs `sql`, for a test that needs a library no import leaves behind.
    pub(crate) fn execute_for_test(&self, sql: &str) {
        self.conn().execute_batch(sql).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::library::testing::memory;
    use crate::library::{SpotifyImport, SpotifyPlaylist};

    const WEEK: Duration = Duration::from_secs(7 * 24 * 60 * 60);

    fn leave_out(library: &Library, marker: Option<&str>) {
        let playlist = SpotifyPlaylist {
            spotify_id: "p".to_owned(),
            name: "P".to_owned(),
            cover_url: None,
            marker: marker.map(str::to_owned),
        };
        let import = SpotifyImport {
            run: 1,
            next_offset: 0,
            total: None,
            liked_done: true,
            list_offset: 0,
            list_done: true,
            found: 0,
            finished: true,
        };
        let queued = library.queue_spotify_update(&[playlist], import).unwrap();
        library.drop_spotify_playlist("p", queued).unwrap();
    }

    fn read_again(library: &Library, marker: Option<&str>) -> bool {
        let listed = ListedPlaylist {
            service_id: "p",
            name: "P",
            cover_url: None,
            marker,
        };
        let seen = library.see_listed_playlist(SourceKind::Spotify, listed);
        matches!(seen.unwrap(), Listed::Read { .. })
    }

    fn import_playlist(library: &Library, marker: Option<&str>) {
        let playlist = SpotifyPlaylist {
            spotify_id: "p".to_owned(),
            name: "P".to_owned(),
            cover_url: None,
            marker: marker.map(str::to_owned),
        };
        let import = SpotifyImport {
            run: 1,
            next_offset: 0,
            total: None,
            liked_done: true,
            list_offset: 0,
            list_done: true,
            found: 0,
            finished: true,
        };
        library.queue_spotify_update(&[playlist], import).unwrap();
        let queued = library.next_spotify_playlist().unwrap().unwrap();
        library
            .store_spotify_entries(&queued, &[], true, import)
            .unwrap();
    }

    fn see(library: &Library, name: &str, cover: Option<&str>, marker: Option<&str>) -> Listed {
        let listed = ListedPlaylist {
            service_id: "p",
            name,
            cover_url: cover,
            marker,
        };
        library
            .see_listed_playlist(SourceKind::Spotify, listed)
            .unwrap()
    }

    #[test]
    fn an_update_reads_only_a_playlist_that_is_not_imported_yet() {
        let (library, _) = memory();
        assert!(matches!(
            see(&library, "P", None, Some("a")),
            Listed::Read { .. }
        ));

        import_playlist(&library, Some("a"));

        // Whatever the service says changed, the playlist is not read again.
        for marker in [Some("a"), Some("b"), None] {
            assert!(
                !matches!(see(&library, "P", None, marker), Listed::Read { .. }),
                "{marker:?}"
            );
        }
    }

    #[test]
    fn an_imported_playlist_takes_a_new_name_and_cover_without_being_read() {
        let (library, _) = memory();
        import_playlist(&library, Some("a"));

        let seen = see(&library, "P renamed", Some("https://i.example/c.jpg"), None);

        assert!(
            matches!(seen, Listed::Refreshed { renamed: true, .. }),
            "{seen:?}"
        );
        assert_eq!(library.playlist("spotify-p").unwrap().name, "P renamed");
        assert!(matches!(
            see(&library, "P renamed", Some("https://i.example/c.jpg"), None),
            Listed::Unchanged
        ));
    }

    #[test]
    fn a_left_out_playlist_with_no_marker_is_asked_for_once_a_week() {
        let (library, clock) = memory();
        leave_out(&library, None);
        clock.advance(WEEK - Duration::from_millis(1));
        assert!(!read_again(&library, None));

        clock.advance(Duration::from_millis(1));
        assert!(read_again(&library, None));

        // It failed again: another week.
        leave_out(&library, None);
        assert!(!read_again(&library, None));
    }

    #[test]
    fn a_clock_set_back_does_not_hold_a_left_out_playlist_for_longer() {
        let (library, _clock) = memory();
        leave_out(&library, None);
        // Left out, as it reads now, three weeks ahead: the clock was set back.
        let ahead = sql_int(library.now_ms()) + 3 * sql_int(RETRY_AFTER_MS);
        library
            .conn()
            .execute("UPDATE left_out_playlists SET left_at = ?1", [ahead])
            .unwrap();

        assert!(read_again(&library, None));
    }

    #[test]
    fn a_left_out_playlist_with_a_marker_waits_for_it_to_change() {
        let (library, clock) = memory();
        leave_out(&library, Some("a"));
        clock.advance(WEEK * 2);

        assert!(!read_again(&library, Some("a")));
        assert!(read_again(&library, Some("b")));
        assert!(read_again(&library, None));
    }
}
