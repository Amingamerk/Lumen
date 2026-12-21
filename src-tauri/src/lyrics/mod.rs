//! Lyrics lookup via LRCLIB with SQLite caching and Rust-side LRC parsing.

mod lrc;
mod lrclib;

use std::future::Future;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use lrc::{LyricLine, parse_lrc};
pub use lrclib::LrclibClient;

use crate::catalog::Track;
#[cfg(test)]
use crate::library::Library;
use crate::library::{CachedLyrics, CachedLyricsStatus};

const DAY_MS: u64 = 24 * 60 * 60 * 1_000;
/// Positive matches stay cached for 30 days.
pub const POSITIVE_TTL_MS: u64 = 30 * DAY_MS;
/// Negative "not found" results stay cached for 7 days.
pub const NEGATIVE_TTL_MS: u64 = 7 * DAY_MS;
const SOURCE_LABEL: &str = "LRCLIB";

/// Why lyrics could not be fetched from LRCLIB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum LyricsError {
    #[error("LRCLIB asked Lumen to slow down; try again later")]
    RateLimited,
    #[error("LRCLIB could not be reached")]
    Network,
    #[error("LRCLIB returned an unexpected response")]
    Unexpected,
}

/// Query parameters extracted from a [`Track`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricsQuery {
    pub track_name: String,
    pub artist_name: String,
    pub album_name: Option<String>,
    pub duration_secs: Option<u64>,
}

impl LyricsQuery {
    /// Returns `None` when the track does not have both a title and an artist.
    pub fn from_track(track: &Track) -> Option<Self> {
        let track_name = track.title.trim();
        let artist_name = track
            .artists
            .iter()
            .map(String::as_str)
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        if track_name.is_empty() || artist_name.is_empty() {
            return None;
        }
        let album_name = track
            .album
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .map(ToOwned::to_owned);
        let duration_secs =
            (track.duration_ms > 0).then(|| (u64::from(track.duration_ms) + 500) / 1_000);
        Some(Self {
            track_name: track_name.to_owned(),
            artist_name,
            album_name,
            duration_secs,
        })
    }
}

/// Raw answer from LRCLIB before LRC parsing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LyricsLookup {
    Found {
        synced_lrc: Option<String>,
        plain_lyrics: Option<String>,
    },
    Instrumental,
    NotFound,
}

/// What the UI renders for a track's Lyrics tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LyricsStatus {
    Synced,
    Plain,
    Instrumental,
    NotFound,
}

/// Parsed lyrics payload sent to the frontend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackLyrics {
    pub track_id: Uuid,
    pub status: LyricsStatus,
    pub synced: Vec<LyricLine>,
    pub plain: Option<String>,
    pub source: Option<String>,
}

/// Abstraction over LRCLIB so tests can run without network access.
pub trait LyricsProvider: Send + Sync {
    fn lookup(
        &self,
        query: &LyricsQuery,
    ) -> impl Future<Output = Result<LyricsLookup, LyricsError>> + Send;
}

/// Converts a raw or cached lyrics record into the UI-facing [`TrackLyrics`].
pub fn build_track_lyrics(
    track_id: Uuid,
    status: CachedLyricsStatus,
    synced_lrc: Option<&str>,
    plain_lyrics: Option<&str>,
) -> TrackLyrics {
    match status {
        CachedLyricsStatus::NotFound => TrackLyrics {
            track_id,
            status: LyricsStatus::NotFound,
            synced: Vec::new(),
            plain: None,
            source: None,
        },
        CachedLyricsStatus::Instrumental => TrackLyrics {
            track_id,
            status: LyricsStatus::Instrumental,
            synced: Vec::new(),
            plain: None,
            source: Some(SOURCE_LABEL.to_owned()),
        },
        CachedLyricsStatus::Found => {
            let synced = synced_lrc.map(parse_lrc).unwrap_or_default();
            let plain = plain_lyrics
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned);
            if !synced.is_empty() {
                TrackLyrics {
                    track_id,
                    status: LyricsStatus::Synced,
                    synced,
                    plain,
                    source: Some(SOURCE_LABEL.to_owned()),
                }
            } else if plain.is_some() {
                TrackLyrics {
                    track_id,
                    status: LyricsStatus::Plain,
                    synced: Vec::new(),
                    plain,
                    source: Some(SOURCE_LABEL.to_owned()),
                }
            } else {
                TrackLyrics {
                    track_id,
                    status: LyricsStatus::NotFound,
                    synced: Vec::new(),
                    plain: None,
                    source: None,
                }
            }
        }
    }
}

/// Builds a SQLite cache entry with the appropriate TTL from a provider lookup.
pub fn to_cached(lookup: LyricsLookup, now_ms: u64) -> CachedLyrics {
    match lookup {
        LyricsLookup::Found {
            synced_lrc,
            plain_lyrics,
        } => CachedLyrics {
            status: CachedLyricsStatus::Found,
            synced_lrc,
            plain_lyrics,
            fetched_at_ms: now_ms,
            expires_at_ms: now_ms.saturating_add(POSITIVE_TTL_MS),
        },
        LyricsLookup::Instrumental => CachedLyrics {
            status: CachedLyricsStatus::Instrumental,
            synced_lrc: None,
            plain_lyrics: None,
            fetched_at_ms: now_ms,
            expires_at_ms: now_ms.saturating_add(POSITIVE_TTL_MS),
        },
        LyricsLookup::NotFound => CachedLyrics {
            status: CachedLyricsStatus::NotFound,
            synced_lrc: None,
            plain_lyrics: None,
            fetched_at_ms: now_ms,
            expires_at_ms: now_ms.saturating_add(NEGATIVE_TTL_MS),
        },
    }
}

/// Resolves lyrics for `track`, checking SQLite cache first and storing fresh
/// results (including negative not-found responses) back into SQLite.
#[cfg(test)]
pub async fn resolve_lyrics<P: LyricsProvider>(
    provider: &P,
    library: Option<&Library>,
    track: &Track,
) -> Result<TrackLyrics, LyricsError> {
    if let Some(lib) = library
        && let Ok(Some(cached)) = lib.cached_lyrics(track.id)
    {
        return Ok(build_track_lyrics(
            track.id,
            cached.status,
            cached.synced_lrc.as_deref(),
            cached.plain_lyrics.as_deref(),
        ));
    }

    let Some(query) = LyricsQuery::from_track(track) else {
        return Ok(build_track_lyrics(
            track.id,
            CachedLyricsStatus::NotFound,
            None,
            None,
        ));
    };

    let lookup = provider.lookup(&query).await?;
    let now_ms = library.map_or(0, Library::now_ms);
    let cached = to_cached(lookup, now_ms);
    if let Some(lib) = library
        && let Err(error) = lib.store_lyrics(track.id, &cached)
    {
        tracing::warn!("could not cache lyrics for {}: {error}", track.id);
    }

    Ok(build_track_lyrics(
        track.id,
        cached.status,
        cached.synced_lrc.as_deref(),
        cached.plain_lyrics.as_deref(),
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use super::*;
    use crate::library::testing::{memory, song};

    struct FakeProvider {
        calls: AtomicUsize,
        answer: Result<LyricsLookup, LyricsError>,
    }

    impl FakeProvider {
        fn new(answer: Result<LyricsLookup, LyricsError>) -> Self {
            Self {
                calls: AtomicUsize::new(0),
                answer,
            }
        }
    }

    impl LyricsProvider for FakeProvider {
        async fn lookup(&self, _query: &LyricsQuery) -> Result<LyricsLookup, LyricsError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.answer.clone()
        }
    }

    #[tokio::test]
    async fn caches_synced_lyrics_and_serves_from_sqlite_without_refetching() {
        let (library, _) = memory();
        let track = song(1);
        let provider = FakeProvider::new(Ok(LyricsLookup::Found {
            synced_lrc: Some("[00:05.00]Line one\n[00:10.50]Line two".to_owned()),
            plain_lyrics: Some("Line one\nLine two".to_owned()),
        }));

        let first = resolve_lyrics(&provider, Some(&library), &track)
            .await
            .unwrap();
        let second = resolve_lyrics(&provider, Some(&library), &track)
            .await
            .unwrap();

        assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
        assert_eq!(first, second);
        assert_eq!(first.status, LyricsStatus::Synced);
        assert_eq!(first.synced.len(), 2);
        assert_eq!(first.synced[0].time_ms, 5_000);
        assert_eq!(first.synced[1].time_ms, 10_500);
    }

    #[tokio::test]
    async fn negative_not_found_cache_is_reused_until_seven_day_ttl_expires() {
        let (library, clock) = memory();
        let track = song(2);
        let provider = FakeProvider::new(Ok(LyricsLookup::NotFound));

        let first = resolve_lyrics(&provider, Some(&library), &track)
            .await
            .unwrap();
        assert_eq!(first.status, LyricsStatus::NotFound);
        assert_eq!(provider.calls.load(Ordering::SeqCst), 1);

        clock.advance(Duration::from_millis(NEGATIVE_TTL_MS - 1_000));
        let cached = resolve_lyrics(&provider, Some(&library), &track)
            .await
            .unwrap();
        assert_eq!(cached.status, LyricsStatus::NotFound);
        assert_eq!(provider.calls.load(Ordering::SeqCst), 1);

        clock.advance(Duration::from_millis(2_000));
        let refreshed = resolve_lyrics(&provider, Some(&library), &track)
            .await
            .unwrap();
        assert_eq!(refreshed.status, LyricsStatus::NotFound);
        assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn transient_rate_limit_errors_are_not_cached() {
        let (library, _) = memory();
        let track = song(3);
        let provider = FakeProvider::new(Err(LyricsError::RateLimited));

        let err = resolve_lyrics(&provider, Some(&library), &track)
            .await
            .unwrap_err();
        assert_eq!(err, LyricsError::RateLimited);
        assert_eq!(library.cached_lyrics(track.id).unwrap(), None);
    }

    #[tokio::test]
    async fn falls_back_to_plain_lyrics_when_synced_lrc_has_no_valid_lines() {
        let (library, _) = memory();
        let track = song(4);
        let provider = FakeProvider::new(Ok(LyricsLookup::Found {
            synced_lrc: Some("[ar:Artist]\nNot timestamped".to_owned()),
            plain_lyrics: Some("Plain verse".to_owned()),
        }));

        let result = resolve_lyrics(&provider, Some(&library), &track)
            .await
            .unwrap();

        assert_eq!(result.status, LyricsStatus::Plain);
        assert!(result.synced.is_empty());
        assert_eq!(result.plain.as_deref(), Some("Plain verse"));
    }
}
