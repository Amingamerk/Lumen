//! Cached lyrics in SQLite: stores both positive matches (synced / plain /
//! instrumental) and negative not-found results with a TTL so LRCLIB is not
//! queried repeatedly for the same track.

use rusqlite::{OptionalExtension, params};
use uuid::Uuid;

use super::{Library, LibraryError, sql_int};

/// What a cached lyrics row records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CachedLyricsStatus {
    Found,
    Instrumental,
    NotFound,
}

impl CachedLyricsStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Found => "found",
            Self::Instrumental => "instrumental",
            Self::NotFound => "not_found",
        }
    }

    fn from_str(text: &str) -> Option<Self> {
        match text {
            "found" => Some(Self::Found),
            "instrumental" => Some(Self::Instrumental),
            "not_found" => Some(Self::NotFound),
            _ => None,
        }
    }
}

/// One cached LRCLIB result for a track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedLyrics {
    pub status: CachedLyricsStatus,
    pub synced_lrc: Option<String>,
    pub plain_lyrics: Option<String>,
    pub fetched_at_ms: u64,
    pub expires_at_ms: u64,
}

impl Library {
    /// Returns the fresh cached lyrics for `track_id`, or `None` if absent or expired.
    pub fn cached_lyrics(&self, track_id: Uuid) -> Result<Option<CachedLyrics>, LibraryError> {
        let now_ms = self.clock.wall_ms();
        let conn = self.conn();
        let entry = conn
            .prepare_cached(
                "SELECT status, synced_lrc, plain_lyrics, fetched_at, expires_at
                 FROM lyrics_cache
                 WHERE track_id = ?1",
            )?
            .query_row([track_id.to_string()], |row| {
                let status: String = row.get(0)?;
                let synced_lrc: Option<String> = row.get(1)?;
                let plain_lyrics: Option<String> = row.get(2)?;
                let fetched_at: i64 = row.get(3)?;
                let expires_at: i64 = row.get(4)?;
                Ok(
                    CachedLyricsStatus::from_str(&status).map(|status| CachedLyrics {
                        status,
                        synced_lrc,
                        plain_lyrics,
                        fetched_at_ms: u64::try_from(fetched_at).unwrap_or(0),
                        expires_at_ms: u64::try_from(expires_at).unwrap_or(0),
                    }),
                )
            })
            .optional()?
            .flatten();
        Ok(entry.filter(|cached| cached.expires_at_ms > now_ms))
    }

    /// Saves or refreshes the cached lyrics entry for `track_id`.
    pub fn store_lyrics(&self, track_id: Uuid, entry: &CachedLyrics) -> Result<(), LibraryError> {
        self.conn().execute(
            "INSERT INTO lyrics_cache
                (track_id, status, synced_lrc, plain_lyrics, fetched_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(track_id) DO UPDATE SET
                status = excluded.status,
                synced_lrc = excluded.synced_lrc,
                plain_lyrics = excluded.plain_lyrics,
                fetched_at = excluded.fetched_at,
                expires_at = excluded.expires_at",
            params![
                track_id.to_string(),
                entry.status.as_str(),
                entry.synced_lrc,
                entry.plain_lyrics,
                sql_int(entry.fetched_at_ms),
                sql_int(entry.expires_at_ms),
            ],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::library::testing::{START_MS, memory};

    #[test]
    fn stores_and_reads_cached_lyrics_until_ttl_expires() {
        let (library, clock) = memory();
        let id = Uuid::from_u128(1);
        let ttl_ms = 7 * 24 * 60 * 60 * 1_000;
        let entry = CachedLyrics {
            status: CachedLyricsStatus::Found,
            synced_lrc: Some("[00:01.00]Hello".to_owned()),
            plain_lyrics: Some("Hello".to_owned()),
            fetched_at_ms: START_MS,
            expires_at_ms: START_MS + ttl_ms,
        };

        library.store_lyrics(id, &entry).unwrap();
        assert_eq!(library.cached_lyrics(id).unwrap(), Some(entry));

        clock.advance(Duration::from_millis(ttl_ms));
        assert_eq!(library.cached_lyrics(id).unwrap(), None);
    }

    #[test]
    fn negative_cache_overwrites_earlier_entry_and_respects_ttl() {
        let (library, clock) = memory();
        let id = Uuid::from_u128(2);
        let negative = CachedLyrics {
            status: CachedLyricsStatus::NotFound,
            synced_lrc: None,
            plain_lyrics: None,
            fetched_at_ms: START_MS,
            expires_at_ms: START_MS + 60_000,
        };

        library.store_lyrics(id, &negative).unwrap();
        assert_eq!(library.cached_lyrics(id).unwrap(), Some(negative));

        let found = CachedLyrics {
            status: CachedLyricsStatus::Instrumental,
            synced_lrc: None,
            plain_lyrics: None,
            fetched_at_ms: START_MS + 10_000,
            expires_at_ms: START_MS + 120_000,
        };
        library.store_lyrics(id, &found).unwrap();
        assert_eq!(library.cached_lyrics(id).unwrap(), Some(found));

        clock.advance(Duration::from_millis(120_001));
        assert_eq!(library.cached_lyrics(id).unwrap(), None);
    }
}
