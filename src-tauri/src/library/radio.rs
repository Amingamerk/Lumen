//! The radios YouTube Music has answered, kept for a day. A row belongs to one
//! login and is useless to another.

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{Library, LibraryError, sql_int};
use crate::catalog::{SourceKind, SourceRef, Track};

/// How long an answer is used again.
const LASTS_MS: u64 = 24 * 3_600 * 1_000;

/// One song of a radio as it is stored. A radio is YouTube Music's, so each
/// has one video.
#[derive(Serialize, Deserialize)]
struct Kept {
    id: Uuid,
    video: String,
    title: String,
    artists: Vec<String>,
    album: Option<String>,
    duration_ms: u32,
    artwork_url: Option<String>,
}

impl Kept {
    fn of(track: &Track) -> Option<Self> {
        let video = track
            .sources
            .iter()
            .find(|source| source.kind == SourceKind::YouTube)?;
        Some(Self {
            id: track.id,
            video: video.id.clone(),
            title: track.title.clone(),
            artists: track.artists.clone(),
            album: track.album.clone(),
            duration_ms: track.duration_ms,
            artwork_url: track.artwork_url.clone(),
        })
    }

    fn track(self) -> Track {
        Track {
            id: self.id,
            title: self.title,
            artists: self.artists,
            album: self.album,
            duration_ms: self.duration_ms,
            artwork_url: self.artwork_url,
            isrc: None,
            sources: vec![SourceRef {
                kind: SourceKind::YouTube,
                id: self.video,
            }],
        }
    }
}

impl Library {
    /// Keeps `songs` as the radio of `video` for `login`, and drops the ones
    /// that have expired.
    pub fn keep_radio(
        &self,
        login: &str,
        video: &str,
        songs: &[Track],
    ) -> Result<(), LibraryError> {
        let kept: Vec<Kept> = songs.iter().filter_map(Kept::of).collect();
        let kept = serde_json::to_string(&kept).unwrap_or_else(|_| "[]".to_owned());
        let now_ms = self.clock.wall_ms();
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM radios WHERE expires_at <= ?1",
            [sql_int(now_ms)],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO radios (video, login, songs, expires_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![video, login, kept, sql_int(now_ms + LASTS_MS)],
        )?;
        Ok(tx.commit()?)
    }

    /// The radio kept for `video` by `login`, if it is less than a day old.
    pub fn radio(&self, login: &str, video: &str) -> Result<Option<Vec<Track>>, LibraryError> {
        let songs: Option<String> = self
            .conn()
            .query_row(
                "SELECT songs FROM radios
                 WHERE video = ?1 AND login = ?2 AND expires_at > ?3",
                params![video, login, sql_int(self.clock.wall_ms())],
                |row| row.get(0),
            )
            .optional()?;
        // A row that cannot be read is asked for again.
        let kept: Option<Vec<Kept>> = songs.and_then(|songs| serde_json::from_str(&songs).ok());
        Ok(kept.map(|kept| kept.into_iter().map(Kept::track).collect()))
    }

    /// Drops every kept radio.
    pub fn forget_radios(&self) -> Result<(), LibraryError> {
        self.conn().execute("DELETE FROM radios", [])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::testing::{library_at, memory, reopen, song};
    use super::*;

    const DAY: Duration = Duration::from_secs(24 * 3_600);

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
        library.keep_radio("login-a", "seed", &songs()).unwrap();
        drop(library);

        let kept = reopen(&path).radio("login-a", "seed").unwrap();

        assert_eq!(kept, Some(songs()));
    }

    #[test]
    fn an_empty_answer_is_kept_as_an_answer() {
        let (library, _) = memory();

        library.keep_radio("login-a", "seed", &[]).unwrap();

        assert_eq!(library.radio("login-a", "seed").unwrap(), Some(Vec::new()));
    }

    #[test]
    fn another_login_or_another_seed_finds_nothing() {
        let (library, _) = memory();
        library.keep_radio("login-a", "seed", &songs()).unwrap();

        assert_eq!(library.radio("login-b", "seed").unwrap(), None);
        assert_eq!(library.radio("login-a", "other").unwrap(), None);
    }

    #[test]
    fn a_radio_lasts_a_day() {
        let (library, clock) = memory();
        library.keep_radio("login-a", "seed", &songs()).unwrap();

        clock.advance(DAY - Duration::from_secs(1));
        assert!(library.radio("login-a", "seed").unwrap().is_some());
        clock.advance(Duration::from_secs(1));
        assert_eq!(library.radio("login-a", "seed").unwrap(), None);
    }

    #[test]
    fn a_new_answer_replaces_the_old_one_and_clears_out_expired_ones() {
        let (library, clock) = memory();
        library.keep_radio("login-a", "old", &songs()).unwrap();
        library.keep_radio("login-a", "seed", &songs()).unwrap();
        clock.advance(DAY);

        library.keep_radio("login-a", "seed", &[song(3)]).unwrap();

        assert_eq!(
            library.radio("login-a", "seed").unwrap(),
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

        library.keep_radio("login-a", "seed", &songs()).unwrap();

        assert_eq!(library.track(song(2).id).unwrap(), None);
    }

    #[test]
    fn forgetting_drops_every_radio() {
        let (library, _) = memory();
        library.keep_radio("login-a", "one", &songs()).unwrap();
        library.keep_radio("login-b", "two", &songs()).unwrap();

        library.forget_radios().unwrap();

        assert_eq!(library.radio("login-a", "one").unwrap(), None);
        assert_eq!(library.radio("login-b", "two").unwrap(), None);
    }
}
