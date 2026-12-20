//! Versioned schema steps. A step runs once, in a transaction that also moves
//! `user_version`, so a crash leaves the old version or the new one.

use rusqlite::Connection;

use super::LibraryError;

/// Step `n` takes a database from version `n - 1` to `n`. Add steps at the end;
/// never edit one that has shipped.
const STEPS: &[&str] = &[
    // 1: Tracks, the services' ids for them, likes and play history.
    "
    CREATE TABLE tracks (
        id TEXT PRIMARY KEY NOT NULL,
        title TEXT NOT NULL,
        artists TEXT NOT NULL,
        album TEXT,
        duration_ms INTEGER NOT NULL,
        artwork_url TEXT,
        isrc TEXT
    ) STRICT;
    CREATE TABLE track_sources (
        kind TEXT NOT NULL,
        source_id TEXT NOT NULL,
        track_id TEXT NOT NULL REFERENCES tracks(id),
        PRIMARY KEY (kind, source_id)
    ) STRICT;
    CREATE INDEX track_sources_by_track ON track_sources(track_id);
    CREATE TABLE likes (
        track_id TEXT PRIMARY KEY NOT NULL REFERENCES tracks(id),
        liked_at INTEGER NOT NULL
    ) STRICT;
    CREATE INDEX likes_by_time ON likes(liked_at DESC);
    CREATE TABLE history (
        id INTEGER PRIMARY KEY NOT NULL,
        track_id TEXT NOT NULL REFERENCES tracks(id),
        started_at INTEGER NOT NULL,
        listened_ms INTEGER NOT NULL DEFAULT 0,
        end_reason TEXT
    ) STRICT;
    CREATE INDEX history_by_track ON history(track_id, started_at DESC);
    ",
    // 2: Local playlists. An entry is a place in a playlist, so one Track can
    // hold several. Removing a playlist takes its entries and nothing else.
    "
    CREATE TABLE playlists (
        id TEXT PRIMARY KEY NOT NULL,
        name TEXT NOT NULL
    ) STRICT;
    CREATE TABLE playlist_entries (
        id INTEGER PRIMARY KEY NOT NULL,
        playlist_id TEXT NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
        position INTEGER NOT NULL,
        track_id TEXT NOT NULL REFERENCES tracks(id)
    ) STRICT;
    CREATE INDEX playlist_entries_by_position ON playlist_entries(playlist_id, position);
    ",
    // 3: Stream URLs resolved for one login, so a replay after a restart needs no
    // new yt-dlp run, and the matches that Spotify import will find. A stream
    // URL is unencrypted here: it holds no cookie, and it ends within hours.
    "
    CREATE TABLE streams (
        kind TEXT NOT NULL,
        source_id TEXT NOT NULL,
        login TEXT NOT NULL,
        url TEXT NOT NULL,
        headers TEXT NOT NULL,
        available_at INTEGER,
        expires_at INTEGER NOT NULL,
        PRIMARY KEY (kind, source_id)
    ) STRICT;
    CREATE TABLE matches (
        from_kind TEXT NOT NULL,
        from_id TEXT NOT NULL,
        to_kind TEXT NOT NULL,
        to_id TEXT NOT NULL,
        artist_score REAL NOT NULL,
        title_score REAL NOT NULL,
        duration_score REAL NOT NULL,
        overall_score REAL NOT NULL,
        PRIMARY KEY (from_kind, from_id)
    ) STRICT;
    ",
    // 4: Choices kept between launches, such as shuffle and repeat.
    "
    CREATE TABLE settings (
        key TEXT PRIMARY KEY NOT NULL,
        value TEXT NOT NULL
    ) STRICT;
    ",
    // 5: The songs imported from the Spotify liked songs, apart from the user's
    // own likes, and the one import's progress. A later import's run is higher.
    "
    CREATE TABLE spotify_likes (
        track_id TEXT PRIMARY KEY NOT NULL REFERENCES tracks(id),
        run INTEGER NOT NULL,
        position INTEGER NOT NULL
    ) STRICT;
    CREATE INDEX spotify_likes_by_order ON spotify_likes(run DESC, position);
    CREATE TABLE spotify_import (
        id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
        run INTEGER NOT NULL,
        next_offset INTEGER NOT NULL,
        total INTEGER,
        finished INTEGER NOT NULL
    ) STRICT;
    ",
    // 6: Playlists imported from Spotify, which an import finds again by their
    // Spotify id, with covers of their own. The rest is the import's progress:
    // the playlists still to read and the songs read of them so far.
    "
    ALTER TABLE playlists ADD COLUMN spotify_id TEXT;
    ALTER TABLE playlists ADD COLUMN cover_id TEXT;
    ALTER TABLE playlists ADD COLUMN cover_url TEXT;
    CREATE UNIQUE INDEX playlists_by_spotify ON playlists(spotify_id);
    ALTER TABLE spotify_import ADD COLUMN liked_done INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE spotify_import ADD COLUMN list_offset INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE spotify_import ADD COLUMN list_done INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE spotify_import ADD COLUMN found INTEGER NOT NULL DEFAULT 0;
    CREATE TABLE spotify_queue (
        spotify_id TEXT PRIMARY KEY NOT NULL,
        ordinal INTEGER NOT NULL,
        name TEXT NOT NULL,
        cover_url TEXT,
        next_offset INTEGER NOT NULL DEFAULT 0,
        failures INTEGER NOT NULL DEFAULT 0
    ) STRICT;
    CREATE TABLE spotify_staging (
        spotify_id TEXT NOT NULL REFERENCES spotify_queue(spotify_id) ON DELETE CASCADE,
        position INTEGER NOT NULL,
        track_id TEXT NOT NULL REFERENCES tracks(id),
        PRIMARY KEY (spotify_id, position)
    ) STRICT;
    ",
    // 7: What matching has learned of the imported songs, so that nothing is
    // asked twice: what Spotify's track metadata said of each one (a missing
    // ISRC included), the ISRC searches that gave no single hit, the requests
    // that failed, and the songs no match was found for. One passed over for
    // its failures waits again after a new import.
    "
    CREATE TABLE spotify_isrc (
        source_id TEXT PRIMARY KEY NOT NULL,
        isrc TEXT,
        explicit INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE spotify_tries (
        source_id TEXT PRIMARY KEY NOT NULL,
        isrc_missed INTEGER NOT NULL DEFAULT 0,
        failures INTEGER NOT NULL DEFAULT 0
    ) STRICT;
    CREATE TABLE spotify_unmatched (
        source_id TEXT PRIMARY KEY NOT NULL,
        passed_over INTEGER NOT NULL DEFAULT 0
    ) STRICT;
    ",
    // 8: What a match's row said, so it can be shown for review, and which
    // matches the user has settled: matching never changes those.
    "
    ALTER TABLE matches ADD COLUMN to_title TEXT;
    ALTER TABLE matches ADD COLUMN to_artists TEXT;
    ALTER TABLE matches ADD COLUMN to_duration_ms INTEGER;
    ALTER TABLE matches ADD COLUMN manual INTEGER NOT NULL DEFAULT 0;
    ",
    // 9: The songs imported from the SoundCloud likes, the playlists imported
    // from SoundCloud, and the import's progress. A staged song without a Track
    // has still to be read.
    "
    ALTER TABLE playlists ADD COLUMN soundcloud_id TEXT;
    CREATE UNIQUE INDEX playlists_by_soundcloud ON playlists(soundcloud_id);
    CREATE TABLE soundcloud_likes (
        track_id TEXT PRIMARY KEY NOT NULL REFERENCES tracks(id),
        run INTEGER NOT NULL,
        position INTEGER NOT NULL
    ) STRICT;
    CREATE INDEX soundcloud_likes_by_order ON soundcloud_likes(run DESC, position);
    CREATE TABLE soundcloud_import (
        id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
        run INTEGER NOT NULL,
        user_id INTEGER NOT NULL,
        next_page TEXT,
        pages INTEGER NOT NULL,
        read INTEGER NOT NULL,
        liked_done INTEGER NOT NULL,
        list_done INTEGER NOT NULL,
        found INTEGER NOT NULL,
        finished INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE soundcloud_queue (
        soundcloud_id TEXT PRIMARY KEY NOT NULL,
        ordinal INTEGER NOT NULL,
        name TEXT NOT NULL,
        cover_url TEXT,
        opened INTEGER NOT NULL DEFAULT 0,
        failures INTEGER NOT NULL DEFAULT 0
    ) STRICT;
    CREATE TABLE soundcloud_staging (
        soundcloud_id TEXT NOT NULL
            REFERENCES soundcloud_queue(soundcloud_id) ON DELETE CASCADE,
        position INTEGER NOT NULL,
        song_id TEXT NOT NULL,
        track_id TEXT REFERENCES tracks(id),
        PRIMARY KEY (soundcloud_id, position)
    ) STRICT;
    ",
    // 10: The one SoundCloud search a song gets after YouTube Music had nothing
    // for it, and the searches that failed. Songs given up on before this still
    // have theirs.
    "
    ALTER TABLE spotify_unmatched ADD COLUMN soundcloud_tried INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE spotify_unmatched ADD COLUMN soundcloud_failures INTEGER NOT NULL DEFAULT 0;
    ",
    // 11: What SoundCloud last said about streaming each song an import read.
    // No reason means it can be played.
    "
    CREATE TABLE soundcloud_playability (
        source_id TEXT PRIMARY KEY NOT NULL,
        unplayable TEXT
    ) STRICT;
    ",
    // 12: The songs the running SoundCloud import has asked for by id, so no
    // later playlist asks for them again.
    "
    CREATE TABLE soundcloud_asked (
        song_id TEXT PRIMARY KEY NOT NULL
    ) STRICT;
    ",
    // 13: What the Spotify safety gate must not forget at a restart: when songs
    // were started and why playback was stopped. One row.
    "
    CREATE TABLE spotify_gate (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        history TEXT NOT NULL
    ) STRICT;
    ",
    // 14: The radios YouTube Music answered, kept for a day for the login that
    // asked.
    "
    CREATE TABLE radios (
        video TEXT PRIMARY KEY NOT NULL,
        login TEXT NOT NULL,
        songs TEXT NOT NULL,
        expires_at INTEGER NOT NULL
    ) STRICT;
    ",
    // 15: SoundCloud's radios are kept too, apart from YouTube Music's. The
    // rows of a day's cache are dropped.
    "
    DROP TABLE radios;
    CREATE TABLE radios (
        kind TEXT NOT NULL,
        seed TEXT NOT NULL,
        login TEXT NOT NULL,
        songs TEXT NOT NULL,
        expires_at INTEGER NOT NULL,
        PRIMARY KEY (kind, seed)
    ) STRICT;
    ",
    // 16: The queue and the song it was on, written down so the next start can
    // put them back paused. A song's place is its role, so the index is kept
    // once, as the count of the history rows. The queue is a snapshot: a song
    // the library no longer keeps is dropped when it is read.
    "
    CREATE TABLE saved_queue (
        position INTEGER PRIMARY KEY NOT NULL,
        track_id TEXT NOT NULL,
        role TEXT NOT NULL CHECK (role IN ('history', 'current', 'upcoming'))
    ) STRICT;
    CREATE TABLE saved_queue_state (
        id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
        position_ms INTEGER NOT NULL CHECK (position_ms >= 0)
    ) STRICT;
    ",
    // 17: When a playlist was last played, so Home can show recently played
    // playlists as quick picks. NULL means it has not been played yet.
    "
    ALTER TABLE playlists ADD COLUMN played_at INTEGER;
    ",
    // 18: When a song was put into a playlist, so the playlist table can show
    // Date added. NULL for older or imported entries without a date.
    "
    ALTER TABLE playlist_entries ADD COLUMN added_at INTEGER;
    ",
    // 19: The songs imported from the YouTube Music liked songs, the playlists
    // imported from YouTube Music, and the import's progress. The staged songs
    // are those read so far of the playlist being read.
    "
    ALTER TABLE playlists ADD COLUMN youtube_id TEXT;
    CREATE UNIQUE INDEX playlists_by_youtube ON playlists(youtube_id);
    CREATE TABLE youtube_likes (
        track_id TEXT PRIMARY KEY NOT NULL REFERENCES tracks(id),
        run INTEGER NOT NULL,
        position INTEGER NOT NULL
    ) STRICT;
    CREATE INDEX youtube_likes_by_order ON youtube_likes(run DESC, position);
    CREATE TABLE youtube_import (
        id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
        run INTEGER NOT NULL,
        login TEXT NOT NULL,
        owner TEXT,
        next_page TEXT,
        pages INTEGER NOT NULL,
        failures INTEGER NOT NULL,
        failed_page INTEGER,
        read INTEGER NOT NULL,
        liked_done INTEGER NOT NULL,
        list_done INTEGER NOT NULL,
        found INTEGER NOT NULL,
        finished INTEGER NOT NULL
    ) STRICT;
    CREATE TABLE youtube_queue (
        youtube_id TEXT PRIMARY KEY NOT NULL,
        ordinal INTEGER NOT NULL,
        name TEXT NOT NULL,
        cover_url TEXT
    ) STRICT;
    CREATE TABLE youtube_staging (
        youtube_id TEXT NOT NULL
            REFERENCES youtube_queue(youtube_id) ON DELETE CASCADE,
        position INTEGER NOT NULL,
        track_id TEXT NOT NULL REFERENCES tracks(id),
        PRIMARY KEY (youtube_id, position)
    ) STRICT;
    ",
    // 20: What a service said changes with an imported playlist's songs when
    // they were last read, so an update reads only the ones that changed.
    "
    ALTER TABLE playlists ADD COLUMN marker TEXT;
    ALTER TABLE spotify_queue ADD COLUMN marker TEXT;
    ALTER TABLE soundcloud_queue ADD COLUMN marker TEXT;
    ALTER TABLE youtube_queue ADD COLUMN marker TEXT;
    ",
    // 21: The imported playlists that could not be read, each with what the
    // service then said changes with its songs, so an update asks for one
    // again only once that differs, and when it was left out, for those the
    // service says nothing of.
    "
    CREATE TABLE left_out_playlists (
        playlist_id TEXT PRIMARY KEY,
        marker TEXT,
        left_at INTEGER NOT NULL
    ) STRICT;
    ",
    // 22: Whether a saved song was one of autoplay's picks, so a restored pick
    // is still one. The songs saved before this are taken for the user's own.
    "
    ALTER TABLE saved_queue ADD COLUMN autoplay INTEGER NOT NULL DEFAULT 0;
    ",
    // 23: Indexes for the look-ups by song and by Track. Without the first,
    // filling a SoundCloud playlist scans what is staged of it once per song.
    "
    CREATE INDEX IF NOT EXISTS soundcloud_staging_by_song
        ON soundcloud_staging (soundcloud_id, song_id);
    CREATE INDEX IF NOT EXISTS playlist_entries_by_track ON playlist_entries (track_id);
    CREATE INDEX IF NOT EXISTS spotify_staging_by_track ON spotify_staging (track_id);
    ",
    // 24: Cached LRCLIB lyrics (both found and negative not-found entries with
    // TTL) and an index on history.started_at for ranged listening stats.
    "
    CREATE TABLE IF NOT EXISTS lyrics_cache (
        track_id TEXT PRIMARY KEY NOT NULL,
        status TEXT NOT NULL CHECK (status IN ('found', 'instrumental', 'not_found')),
        synced_lrc TEXT,
        plain_lyrics TEXT,
        fetched_at INTEGER NOT NULL,
        expires_at INTEGER NOT NULL
    ) STRICT;
    CREATE INDEX IF NOT EXISTS history_by_started ON history (started_at DESC);
    ",
    // 25: Local care of playlists, imported ones too. `hidden` keeps a playlist
    // out of the sidebar and the lists; `locally_renamed` stops an update from
    // writing a service's name over the user's. A deleted imported playlist is
    // remembered in `ignored_playlists` so no update brings it back, and a song
    // the user took out of an imported playlist in `removed_playlist_entries`
    // so no update puts it back.
    "
    ALTER TABLE playlists ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE playlists ADD COLUMN locally_renamed INTEGER NOT NULL DEFAULT 0;
    CREATE TABLE ignored_playlists (
        kind TEXT NOT NULL,
        remote_id TEXT NOT NULL,
        name TEXT NOT NULL,
        ignored_at INTEGER NOT NULL,
        PRIMARY KEY (kind, remote_id)
    ) STRICT;
    CREATE TABLE removed_playlist_entries (
        playlist_id TEXT NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
        track_id TEXT NOT NULL,
        PRIMARY KEY (playlist_id, track_id)
    ) STRICT;
    ",
];

/// The version a fresh database ends at.
pub const CURRENT: i64 = STEPS.len() as i64;

/// Brings the database to [`CURRENT`]. A newer one is refused before anything
/// is written.
pub fn migrate(conn: &mut Connection) -> Result<(), LibraryError> {
    let found: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if found > CURRENT {
        return Err(LibraryError::Newer {
            found,
            supported: CURRENT,
        });
    }
    for (index, step) in STEPS
        .iter()
        .enumerate()
        .skip(usize::try_from(found).unwrap_or(0))
    {
        let version = index + 1;
        let tx = conn.transaction()?;
        tx.execute_batch(step)?;
        tx.execute_batch(&format!("PRAGMA user_version = {version}"))?;
        tx.commit()?;
    }
    Ok(())
}

/// A database as an older Lumen left it, at `version`.
#[cfg(test)]
pub fn make_at(conn: &Connection, version: usize) {
    for step in &STEPS[..version] {
        conn.execute_batch(step).unwrap();
    }
    conn.execute_batch(&format!("PRAGMA user_version = {version}"))
        .unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_7_match_survives_version_8_and_is_listed_for_review() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let track = "00000000-0000-0000-0000-000000000001";
        let old = Connection::open(&path).unwrap();
        for step in &STEPS[..7] {
            old.execute_batch(step).unwrap();
        }
        old.execute_batch(&format!(
            "PRAGMA user_version = 7;
             INSERT INTO tracks (id, title, artists, duration_ms) VALUES ('{track}', 'T', '[]', 1);
             INSERT INTO track_sources VALUES ('spotify', 's', '{track}');
             INSERT INTO spotify_likes VALUES ('{track}', 1, 0);
             INSERT INTO matches VALUES ('spotify', 's', 'youtube', 'v', 100, 100, 50, 100);"
        ))
        .unwrap();
        drop(old);

        let library = crate::library::testing::reopen(&path);

        let limits = crate::matching::review_limits(&crate::matching::WEIGHTS);
        let review = library.review_slice(limits, 0, 10).unwrap();
        let candidate = review.tracks[0].candidate.clone().unwrap();
        assert_eq!((review.total, candidate.video.as_str()), (1, "v"));
        drop(library);
        let new: (bool, Option<String>, Option<String>, Option<u32>) = Connection::open(&path)
            .unwrap()
            .query_row(
                "SELECT manual, to_title, to_artists, to_duration_ms FROM matches",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(new, (false, None, None, None));
    }

    #[test]
    fn version_5_playlists_and_an_unfinished_import_survive_version_6() {
        let mut conn = Connection::open_in_memory().unwrap();
        for step in &STEPS[..5] {
            conn.execute_batch(step).unwrap();
        }
        conn.execute_batch(
            "PRAGMA user_version = 5;
             INSERT INTO tracks (id, title, artists, duration_ms) VALUES ('t', 'T', '[]', 1);
             INSERT INTO playlists (id, name) VALUES ('p', 'Mine');
             INSERT INTO playlist_entries (playlist_id, position, track_id) VALUES ('p', 0, 't');
             INSERT INTO spotify_import (id, run, next_offset, total, finished)
             VALUES (1, 2, 50, 80, 0);",
        )
        .unwrap();

        migrate(&mut conn).unwrap();

        let playlist: (String, Option<String>, i64) = conn
            .query_row(
                "SELECT p.name, p.spotify_id, COUNT(e.id) FROM playlists p
                 JOIN playlist_entries e ON e.playlist_id = p.id",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(playlist, ("Mine".to_owned(), None, 1));
        let import: (i64, i64, bool, bool, i64) = conn
            .query_row(
                "SELECT run, next_offset, finished, liked_done, found FROM spotify_import",
                [],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(import, (2, 50, false, false, 0));
    }

    #[test]
    fn a_version_15_library_keeps_its_likes_and_gains_the_saved_queue() {
        let mut conn = Connection::open_in_memory().unwrap();
        make_at(&conn, 15);
        conn.execute_batch(
            "INSERT INTO tracks (id, title, artists, duration_ms) VALUES ('t', 'T', '[]', 1);
             INSERT INTO likes (track_id, liked_at) VALUES ('t', 7);",
        )
        .unwrap();

        migrate(&mut conn).unwrap();

        let liked: i64 = conn
            .query_row("SELECT COUNT(*) FROM likes", [], |row| row.get(0))
            .unwrap();
        assert_eq!(liked, 1);
        conn.execute_batch(
            "INSERT INTO saved_queue (position, track_id, role) VALUES (0, 't', 'current');
             INSERT INTO saved_queue_state (id, position_ms) VALUES (1, 1000);",
        )
        .unwrap();
        let saved: (String, i64) = conn
            .query_row(
                "SELECT e.track_id, s.position_ms FROM saved_queue e, saved_queue_state s",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(saved, ("t".to_owned(), 1000));
    }

    #[test]
    fn a_version_21_saved_queue_comes_back_as_the_users_own_songs() {
        let mut conn = Connection::open_in_memory().unwrap();
        make_at(&conn, 21);
        conn.execute_batch(
            "INSERT INTO saved_queue (position, track_id, role) VALUES (0, 't', 'current');",
        )
        .unwrap();

        migrate(&mut conn).unwrap();

        let autoplay: bool = conn
            .query_row("SELECT autoplay FROM saved_queue", [], |row| row.get(0))
            .unwrap();
        assert!(!autoplay);
    }

    #[test]
    fn a_version_16_library_keeps_its_playlists_and_gains_played_at() {
        let mut conn = Connection::open_in_memory().unwrap();
        make_at(&conn, 16);
        conn.execute_batch("INSERT INTO playlists (id, name) VALUES ('p', 'Mix');")
            .unwrap();

        migrate(&mut conn).unwrap();

        let played_at: Option<i64> = conn
            .query_row(
                "SELECT played_at FROM playlists WHERE id = 'p'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(played_at, None);
    }

    #[test]
    fn a_version_17_library_keeps_its_entries_and_gains_added_at() {
        let mut conn = Connection::open_in_memory().unwrap();
        make_at(&conn, 17);
        conn.execute_batch(
            "INSERT INTO tracks (id, title, artists, duration_ms) VALUES ('t', 'T', '[]', 1);
             INSERT INTO playlists (id, name) VALUES ('p', 'Mix');
             INSERT INTO playlist_entries (playlist_id, position, track_id) VALUES ('p', 0, 't');",
        )
        .unwrap();

        migrate(&mut conn).unwrap();

        let added_at: Option<i64> = conn
            .query_row(
                "SELECT added_at FROM playlist_entries WHERE playlist_id = 'p' AND position = 0",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(added_at, None);
    }

    #[test]
    fn a_version_18_library_keeps_its_playlists_and_gains_the_youtube_import() {
        let mut conn = Connection::open_in_memory().unwrap();
        make_at(&conn, 18);
        conn.execute_batch(
            "INSERT INTO tracks (id, title, artists, duration_ms) VALUES ('t', 'T', '[]', 1);
             INSERT INTO likes (track_id, liked_at) VALUES ('t', 7);
             INSERT INTO playlists (id, name, soundcloud_id) VALUES ('p', 'Mix', '9');
             INSERT INTO playlist_entries (playlist_id, position, track_id, added_at)
             VALUES ('p', 0, 't', 5);",
        )
        .unwrap();

        migrate(&mut conn).unwrap();

        let kept: (String, Option<String>, Option<String>, i64, i64) = conn
            .query_row(
                "SELECT p.name, p.soundcloud_id, p.youtube_id, e.added_at,
                        (SELECT COUNT(*) FROM likes)
                 FROM playlists p JOIN playlist_entries e ON e.playlist_id = p.id",
                [],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(kept, ("Mix".to_owned(), Some("9".to_owned()), None, 5, 1));
        conn.execute_batch(
            "INSERT INTO youtube_likes (track_id, run, position) VALUES ('t', 1, 0);
             INSERT INTO youtube_queue (youtube_id, ordinal, name) VALUES ('PL1', 0, 'A');
             INSERT INTO youtube_staging (youtube_id, position, track_id) VALUES ('PL1', 0, 't');
             INSERT INTO youtube_import
                (id, run, login, pages, failures, read, liked_done, list_done, found, finished)
             VALUES (1, 1, 'l', 0, 0, 1, 1, 0, 0, 0);",
        )
        .unwrap();
    }

    #[test]
    fn a_version_23_library_keeps_its_history_and_gains_the_lyrics_cache() {
        let mut conn = Connection::open_in_memory().unwrap();
        make_at(&conn, 23);
        conn.execute_batch(
            "INSERT INTO tracks (id, title, artists, duration_ms) VALUES ('t', 'T', '[]', 1);
             INSERT INTO history (id, track_id, started_at, listened_ms, end_reason)
             VALUES (1, 't', 1000, 500, 'finished');",
        )
        .unwrap();

        migrate(&mut conn).unwrap();

        let kept: i64 = conn
            .query_row("SELECT COUNT(*) FROM history", [], |row| row.get(0))
            .unwrap();
        assert_eq!(kept, 1);
        conn.execute_batch(
            "INSERT INTO lyrics_cache (track_id, status, synced_lrc, plain_lyrics, fetched_at, expires_at)
             VALUES ('t', 'found', '[00:01.00]Hello', 'Hello', 1000, 2000);",
        )
        .unwrap();
        let status: String = conn
            .query_row(
                "SELECT status FROM lyrics_cache WHERE track_id = 't'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(status, "found");
    }

    #[test]
    fn a_version_24_library_keeps_its_playlists_shown_and_gains_hiding_and_ignoring() {
        let mut conn = Connection::open_in_memory().unwrap();
        make_at(&conn, 24);
        conn.execute_batch(
            "INSERT INTO playlists (id, name, spotify_id) VALUES ('p', 'Mix', '9');",
        )
        .unwrap();

        migrate(&mut conn).unwrap();

        let kept: (String, i64, i64, i64) = conn
            .query_row(
                "SELECT name, hidden, locally_renamed, (SELECT COUNT(*) FROM ignored_playlists)
                 FROM playlists",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(kept, ("Mix".to_owned(), 0, 0, 0));
    }
}
