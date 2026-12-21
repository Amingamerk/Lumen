//! What the Recommender reads: every song with its likes and the whole play
//! history.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::hooks::Action;
use rusqlite::{Connection, OpenFlags};
use uuid::Uuid;

use super::{EndReason, Library, LibraryError, damaged, tracks};
use crate::catalog::{SourceKind, SourceRef, Track};

/// The tables [`Library::listening`] reads.
const TABLES: [&str; 9] = [
    "tracks",
    "track_sources",
    "matches",
    "likes",
    "spotify_likes",
    "soundcloud_likes",
    "youtube_likes",
    "soundcloud_playability",
    "history",
];

type Listener = Box<dyn Fn() + Send>;

/// What the writes of [`TABLES`] tell.
#[derive(Default)]
pub(super) struct Changes {
    version: Arc<AtomicU64>,
    heard: Arc<Mutex<Option<Listener>>>,
}

impl Changes {
    /// Counts each row written through `conn`, and tells the listener of it.
    pub(super) fn watch(&self, conn: &mut Connection) -> Result<(), LibraryError> {
        let (version, heard) = (Arc::clone(&self.version), Arc::clone(&self.heard));
        conn.update_hook(Some(move |_: Action, _: &str, table: &str, _: i64| {
            if TABLES.contains(&table) {
                version.fetch_add(1, Ordering::SeqCst);
                if let Some(changed) = &*heard.lock().unwrap_or_else(PoisonError::into_inner) {
                    changed();
                }
            }
        }))?;
        Ok(())
    }
}

/// One song of the library.
#[derive(Debug, Clone, PartialEq)]
pub struct LibrarySong {
    /// With the refs its matches give it.
    pub track: Track,
    /// Liked in Lumen, or imported from the likes of a service.
    pub liked: bool,
    /// The service it plays from will not stream it.
    pub barred: bool,
}

/// One row of the history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Play {
    pub track_id: Uuid,
    pub started_at_ms: u64,
    pub listened_ms: u64,
    /// `None` for a play that a crash cut short, or that still runs.
    pub end: Option<EndReason>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Listening {
    pub songs: Vec<LibrarySong>,
    /// Oldest first.
    pub plays: Vec<Play>,
}

impl Library {
    /// Everything the Recommender needs, as it stands at one moment. It is
    /// read through a connection of its own, so nothing else waits while it
    /// runs. It takes the time of the whole library: not for the player.
    pub fn listening(&self) -> Result<Listening, LibraryError> {
        // A write that is under way, and was already told of, is let finish.
        drop(self.conn());
        let mut reader = Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(damaged)?;
        // One transaction: the tables agree with each other.
        let tx = reader.transaction()?;
        Ok(Listening {
            songs: songs(&tx)?,
            plays: plays(&tx)?,
        })
    }

    /// The time on the clock that rows are stamped with.
    pub fn now_ms(&self) -> u64 {
        self.clock.wall_ms()
    }

    /// Rises with every row written that [`Self::listening`] reads, so a copy
    /// read at this number still holds while it stands.
    pub fn listening_version(&self) -> u64 {
        self.changes.version.load(Ordering::SeqCst)
    }

    /// Calls `changed` for each of those writes, from inside the write: it must
    /// neither wait nor use the library.
    pub fn on_listening_change(&self, changed: impl Fn() + Send + 'static) {
        let mut heard = self
            .changes
            .heard
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *heard = Some(Box::new(changed));
    }
}

/// Every song, with the refs [`tracks::find`] would give it.
fn songs(conn: &Connection) -> Result<Vec<LibrarySong>, LibraryError> {
    let mut refs = sources(conn)?;
    let liked = ids(
        conn,
        "SELECT track_id FROM likes
         UNION SELECT track_id FROM spotify_likes
         UNION SELECT track_id FROM soundcloud_likes
         UNION SELECT track_id FROM youtube_likes",
    )?;
    let barred: HashSet<String> = conn
        .prepare("SELECT source_id FROM soundcloud_playability WHERE unplayable IS NOT NULL")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let mut ask =
        conn.prepare("SELECT id, title, artists, album, duration_ms, isrc FROM tracks")?;
    let rows = ask.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, u32>(4)?,
            row.get::<_, Option<String>>(5)?,
        ))
    })?;
    let mut songs = Vec::new();
    for row in rows {
        let (id, title, artists, album, duration_ms, isrc) = row?;
        let Ok(id) = Uuid::parse_str(&id) else {
            continue;
        };
        let track = Track {
            id,
            title,
            artists: serde_json::from_str(&artists).unwrap_or_default(),
            album,
            duration_ms,
            // A pick needs no picture.
            artwork_url: None,
            isrc,
            sources: refs.remove(&id).unwrap_or_default(),
        };
        let barred = track.playable_source().is_some_and(|source| {
            source.kind == SourceKind::SoundCloud && barred.contains(&source.id)
        });
        songs.push(LibrarySong {
            liked: liked.contains(&id),
            barred,
            track,
        });
    }
    Ok(songs)
}

/// Each song's own refs, then what matches give it to play from, as
/// [`tracks::find`] does.
fn sources(conn: &Connection) -> Result<HashMap<Uuid, Vec<SourceRef>>, LibraryError> {
    let mut ask = conn.prepare(&format!(
        "SELECT track_id, kind, source_id, 0 AS matched, rowid AS place
         FROM track_sources own WHERE NOT {}
         UNION ALL
         SELECT s.track_id, m.to_kind, m.to_id, 1, s.rowid
         FROM track_sources s
         JOIN matches m ON m.from_kind = s.kind AND m.from_id = s.source_id
         ORDER BY matched, place",
        tracks::OUTRANKS_THE_CHOICE
    ))?;
    let rows = ask.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    let mut found: HashMap<Uuid, Vec<SourceRef>> = HashMap::new();
    for row in rows {
        let (track, kind, id) = row?;
        let (Ok(track), Some(kind)) = (Uuid::parse_str(&track), tracks::kind_of(&kind)) else {
            continue;
        };
        let refs = found.entry(track).or_default();
        let reference = SourceRef { kind, id };
        // A match can name a ref the song holds itself.
        if !refs.contains(&reference) {
            refs.push(reference);
        }
    }
    Ok(found)
}

fn ids(conn: &Connection, query: &str) -> Result<HashSet<Uuid>, LibraryError> {
    let mut ask = conn.prepare(query)?;
    let ids = ask
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ids
        .iter()
        .filter_map(|id| Uuid::parse_str(id).ok())
        .collect())
}

fn plays(conn: &Connection) -> Result<Vec<Play>, LibraryError> {
    let mut ask = conn.prepare(
        "SELECT track_id, started_at, listened_ms, end_reason FROM history
         ORDER BY started_at, id",
    )?;
    let rows = ask.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, Option<String>>(3)?,
        ))
    })?;
    let mut plays = Vec::new();
    for row in rows {
        let (track, started, listened, end) = row?;
        let Ok(track_id) = Uuid::parse_str(&track) else {
            continue;
        };
        plays.push(Play {
            track_id,
            started_at_ms: u64::try_from(started).unwrap_or(0),
            listened_ms: u64::try_from(listened).unwrap_or(0),
            end: end.as_deref().and_then(EndReason::named),
        });
    }
    Ok(plays)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use super::*;
    use crate::catalog::{SourceKind, SourceRef};
    use crate::library::testing::{START_MS, mark_soundcloud, memory, song};
    use crate::library::{Match, MatchScores};

    fn spotify(n: u128) -> Track {
        Track {
            sources: vec![SourceRef {
                kind: SourceKind::Spotify,
                id: format!("spotify{n}"),
            }],
            ..song(n)
        }
    }

    fn found(listening: &Listening, n: u128) -> &LibrarySong {
        let id = Uuid::from_u128(n);
        listening.songs.iter().find(|s| s.track.id == id).unwrap()
    }

    #[test]
    fn a_song_is_read_as_the_queue_would_find_it() {
        let (library, _) = memory();
        library.keep(&spotify(1)).unwrap();
        library
            .keep_match(&Match {
                from: spotify(1).sources[0].clone(),
                to: SourceRef::youtube("matched0001"),
                scores: MatchScores {
                    artist: 100.0,
                    title: 100.0,
                    duration: 100.0,
                    overall: 100.0,
                },
            })
            .unwrap();
        let marked = mark_soundcloud(&library, 2);
        library.keep(&song(3)).unwrap();

        let listening = library.listening().unwrap();

        assert_eq!(listening.songs.len(), 3);
        for id in [spotify(1).id, marked.id, song(3).id] {
            let song = found(&listening, id.as_u128());
            assert_eq!(Some(&song.track), library.track(id).unwrap().as_ref());
        }
        assert!(found(&listening, 2).barred);
        assert!(!found(&listening, 1).barred && !found(&listening, 3).barred);
    }

    #[test]
    fn likes_come_from_lumen_and_from_both_imports() {
        let (library, _) = memory();
        library.like(&song(1)).unwrap();
        let import = library.begin_spotify_import().unwrap();
        library
            .store_spotify_page(&[(0, spotify(2))], import)
            .unwrap();
        mark_soundcloud(&library, 3);
        library.keep(&song(4)).unwrap();

        let listening = library.listening().unwrap();

        let liked = |n| found(&listening, n).liked;
        assert_eq!(
            [liked(1), liked(2), liked(3), liked(4)],
            [true, true, true, false]
        );
    }

    #[test]
    fn plays_come_oldest_first_with_how_they_ended() {
        let (library, _) = memory();
        library.begin_play(1, &song(1), START_MS + 5_000).unwrap();
        library
            .end_play(1, Duration::from_secs(4), EndReason::Skipped)
            .unwrap();
        library.begin_play(2, &song(2), START_MS).unwrap();

        let plays = library.listening().unwrap().plays;

        assert_eq!(
            plays,
            [
                Play {
                    track_id: song(2).id,
                    started_at_ms: START_MS,
                    listened_ms: 0,
                    end: None,
                },
                Play {
                    track_id: song(1).id,
                    started_at_ms: START_MS + 5_000,
                    listened_ms: 4_000,
                    end: Some(EndReason::Skipped),
                },
            ]
        );
    }

    #[test]
    fn reading_does_not_hold_the_librarys_connection() {
        let (library, _) = memory();
        library.keep(&song(1)).unwrap();
        let library = Arc::new(library);
        let reading = Arc::clone(&library);
        let (done, heard) = std::sync::mpsc::channel();
        // Waits for a writer to be done, then lets go before it reads.
        let held = library.hold();
        let thread = std::thread::spawn(move || {
            done.send(reading.listening().unwrap().songs.len()).unwrap();
        });
        assert!(heard.recv_timeout(Duration::from_millis(100)).is_err());

        drop(held);

        assert_eq!(heard.recv_timeout(Duration::from_secs(10)), Ok(1));
        thread.join().unwrap();
    }

    #[test]
    fn a_change_to_what_is_read_is_told() {
        let (library, _) = memory();
        let told = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&told);
        library.on_listening_change(move || {
            count.fetch_add(1, Ordering::SeqCst);
        });

        library.set_setting("shuffle", "on").unwrap();
        assert_eq!(told.load(Ordering::SeqCst), 0);

        library.like(&song(1)).unwrap();
        assert!(told.load(Ordering::SeqCst) > 0);
        let before = told.load(Ordering::SeqCst);

        library.unlike(song(1).id).unwrap();
        assert!(told.load(Ordering::SeqCst) > before);
    }
}
