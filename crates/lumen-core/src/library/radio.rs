//! The radios the services have answered, kept for a day. A row belongs to one
//! service's login and is useless to another.

use std::collections::HashMap;

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{Library, LibraryError, sql_int, tracks};
use crate::catalog::{SourceKind, SourceRef, Track};

/// How long an answer is used again.
const LASTS_MS: u64 = 24 * 3_600 * 1_000;

/// One song of a radio as it is stored. A radio is one service's, so each has
/// one ref, of that service.
#[derive(Serialize, Deserialize)]
struct Kept {
    id: Uuid,
    source: String,
    title: String,
    artists: Vec<String>,
    album: Option<String>,
    duration_ms: u32,
    artwork_url: Option<String>,
    isrc: Option<String>,
}

impl Kept {
    fn of(kind: SourceKind, track: &Track) -> Option<Self> {
        let source = track.sources.iter().find(|source| source.kind == kind)?;
        Some(Self {
            id: track.id,
            source: source.id.clone(),
            title: track.title.clone(),
            artists: track.artists.clone(),
            album: track.album.clone(),
            duration_ms: track.duration_ms,
            artwork_url: track.artwork_url.clone(),
            isrc: track.isrc.clone(),
        })
    }

    fn track(self, kind: SourceKind) -> Track {
        Track {
            id: self.id,
            title: self.title,
            artists: self.artists,
            album: self.album,
            duration_ms: self.duration_ms,
            artwork_url: self.artwork_url,
            isrc: self.isrc,
            sources: vec![SourceRef {
                kind,
                id: self.source,
            }],
        }
    }
}

impl Library {
    /// Keeps `songs` as the radio the service `kind` gave `login` for its song
    /// `seed`, and drops the ones that have expired.
    pub fn keep_radio(
        &self,
        kind: SourceKind,
        login: &str,
        seed: &str,
        songs: &[Track],
    ) -> Result<(), LibraryError> {
        let kept: Vec<Kept> = songs
            .iter()
            .filter_map(|track| Kept::of(kind, track))
            .collect();
        let kept = serde_json::to_string(&kept).unwrap_or_else(|_| "[]".to_owned());
        let now_ms = self.clock.wall_ms();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM radios WHERE expires_at <= ?1",
            [sql_int(now_ms)],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO radios (kind, seed, login, songs, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                tracks::kind_name(kind),
                seed,
                login,
                kept,
                sql_int(now_ms + LASTS_MS)
            ],
        )?;
        Ok(tx.commit()?)
    }

    /// The radio of `seed` kept for the `login` of `kind`, if it is less than a
    /// day old.
    pub fn radio(
        &self,
        kind: SourceKind,
        login: &str,
        seed: &str,
    ) -> Result<Option<Vec<Track>>, LibraryError> {
        let songs: Option<String> = self
            .conn()
            .query_row(
                "SELECT songs FROM radios
                 WHERE kind = ?1 AND seed = ?2 AND login = ?3 AND expires_at > ?4",
                params![
                    tracks::kind_name(kind),
                    seed,
                    login,
                    sql_int(self.clock.wall_ms())
                ],
                |row| row.get(0),
            )
            .optional()?;
        // A row that cannot be read is asked for again.
        let kept: Option<Vec<Kept>> = songs.and_then(|songs| serde_json::from_str(&songs).ok());
        Ok(kept.map(|kept| kept.into_iter().map(|song| song.track(kind)).collect()))
    }

    /// Every radio kept for the `login` of `kind` that is less than a day old,
    /// by the id of its seed. One that cannot be read is left out.
    pub fn radios(
        &self,
        kind: SourceKind,
        login: &str,
    ) -> Result<HashMap<String, Vec<Track>>, LibraryError> {
        let conn = self.conn();
        let mut ask = conn.prepare_cached(
            "SELECT seed, songs FROM radios WHERE kind = ?1 AND login = ?2 AND expires_at > ?3",
        )?;
        let rows = ask.query_map(
            params![
                tracks::kind_name(kind),
                login,
                sql_int(self.clock.wall_ms())
            ],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )?;
        let mut found = HashMap::new();
        for row in rows {
            let (seed, songs) = row?;
            if let Ok(kept) = serde_json::from_str::<Vec<Kept>>(&songs) {
                found.insert(seed, kept.into_iter().map(|s| s.track(kind)).collect());
            }
        }
        Ok(found)
    }

    /// Drops every kept radio of the service `kind`.
    pub fn forget_radios(&self, kind: SourceKind) -> Result<(), LibraryError> {
        self.conn().execute(
            "DELETE FROM radios WHERE kind = ?1",
            [tracks::kind_name(kind)],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::testing::{library_at, memory, reopen, song};
    use super::*;

    const DAY: Duration = Duration::from_secs(24 * 3_600);
    const YT: SourceKind = SourceKind::YouTube;
    const SC: SourceKind = SourceKind::SoundCloud;

    fn songs() -> Vec<Track> {
        let full = Track {
            album: Some("Night Market".to_owned()),
            artwork_url: Some("https://art.invalid/a.jpg".to_owned()),
            artists: vec!["Ada Brook".to_owned(), "The Tin Owls".to_owned()],
            ..song(1)
        };
        vec![full, song(2)]
    }

    #[test]
    fn a_radio_comes_back_whole_and_in_order_after_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let (library, _) = library_at(&path);
        library.keep_radio(YT, "login-a", "seed", &songs()).unwrap();
        drop(library);

        let kept = reopen(&path).radio(YT, "login-a", "seed").unwrap();

        assert_eq!(kept, Some(songs()));
    }

    #[test]
    fn an_empty_answer_is_kept_as_an_answer() {
        let (library, _) = memory();

        library.keep_radio(YT, "login-a", "seed", &[]).unwrap();

        assert_eq!(
            library.radio(YT, "login-a", "seed").unwrap(),
            Some(Vec::new())
        );
    }

    #[test]
    fn another_login_or_another_seed_finds_nothing() {
        let (library, _) = memory();
        library.keep_radio(YT, "login-a", "seed", &songs()).unwrap();

        assert_eq!(library.radio(YT, "login-b", "seed").unwrap(), None);
        assert_eq!(library.radio(YT, "login-a", "other").unwrap(), None);
    }

    #[test]
    fn a_radio_lasts_a_day() {
        let (library, clock) = memory();
        library.keep_radio(YT, "login-a", "seed", &songs()).unwrap();

        clock.advance(DAY - Duration::from_secs(1));
        assert!(library.radio(YT, "login-a", "seed").unwrap().is_some());
        clock.advance(Duration::from_secs(1));
        assert_eq!(library.radio(YT, "login-a", "seed").unwrap(), None);
    }

    #[test]
    fn a_new_answer_replaces_the_old_one_and_clears_out_expired_ones() {
        let (library, clock) = memory();
        library.keep_radio(YT, "login-a", "old", &songs()).unwrap();
        library.keep_radio(YT, "login-a", "seed", &songs()).unwrap();
        clock.advance(DAY);

        library
            .keep_radio(YT, "login-a", "seed", &[song(3)])
            .unwrap();

        assert_eq!(
            library.radio(YT, "login-a", "seed").unwrap(),
            Some(vec![song(3)])
        );
        let rows: i64 = library
            .conn()
            .query_row("SELECT COUNT(*) FROM radios", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 1);
    }

    #[test]
    fn keeping_a_radio_adds_no_song_to_the_library() {
        let (library, _) = memory();

        library.keep_radio(YT, "login-a", "seed", &songs()).unwrap();

        assert_eq!(library.track(song(2).id).unwrap(), None);
    }

    /// A SoundCloud song as a related songs reply gives it.
    fn cloud(n: u128) -> Track {
        Track {
            isrc: Some("ZZFAK2400001".to_owned()),
            sources: vec![SourceRef {
                kind: SourceKind::SoundCloud,
                id: n.to_string(),
            }],
            ..song(n)
        }
    }

    #[test]
    fn each_services_radios_are_kept_apart_even_of_one_seed_id() {
        let (library, _) = memory();

        library.keep_radio(YT, "login", "seed", &songs()).unwrap();
        library
            .keep_radio(SC, "login", "seed", &[cloud(7)])
            .unwrap();

        assert_eq!(library.radio(YT, "login", "seed").unwrap(), Some(songs()));
        assert_eq!(
            library.radio(SC, "login", "seed").unwrap(),
            Some(vec![cloud(7)])
        );
    }

    #[test]
    fn forgetting_drops_every_radio_of_that_service_alone() {
        let (library, _) = memory();
        library.keep_radio(YT, "login-a", "one", &songs()).unwrap();
        library.keep_radio(YT, "login-b", "two", &songs()).unwrap();

        library
            .keep_radio(SC, "login-a", "one", &[cloud(7)])
            .unwrap();

        library.forget_radios(YT).unwrap();

        assert_eq!(library.radio(YT, "login-a", "one").unwrap(), None);
        assert_eq!(library.radio(YT, "login-b", "two").unwrap(), None);
        assert!(library.radio(SC, "login-a", "one").unwrap().is_some());
    }
}
