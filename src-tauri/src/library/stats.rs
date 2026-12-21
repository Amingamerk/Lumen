//! Cross-service listening statistics aggregated directly in SQLite.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{Library, LibraryError, sql_int, tracks};
use crate::catalog::{SourceKind, TrackRow};

const DAY_MS: u64 = 24 * 60 * 60 * 1_000;
const TOP_LIMIT: usize = 10;

/// Time window for listening statistics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StatsRange {
    Week,
    Month,
    All,
}

impl StatsRange {
    fn since_ms(self, now_ms: u64) -> u64 {
        match self {
            Self::Week => now_ms.saturating_sub(7 * DAY_MS),
            Self::Month => now_ms.saturating_sub(30 * DAY_MS),
            Self::All => 0,
        }
    }
}

/// Aggregated plays and listening duration for one service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceStat {
    pub source: SourceKind,
    pub plays: u64,
    pub listened_ms: u64,
}

/// One top track in the selected range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TopTrackStat {
    pub track: TrackRow,
    pub plays: u64,
    pub listened_ms: u64,
}

/// One top artist in the selected range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TopArtistStat {
    pub name: String,
    pub plays: u64,
    pub listened_ms: u64,
    pub cover_track: Option<Uuid>,
}

/// Cross-service listening stats snapshot returned to the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListeningStats {
    pub range: StatsRange,
    pub total_plays: u64,
    pub total_listened_ms: u64,
    pub unique_tracks: u64,
    pub services: Vec<ServiceStat>,
    pub top_tracks: Vec<TopTrackStat>,
    pub top_artists: Vec<TopArtistStat>,
}

impl Library {
    /// Computes listening stats across all services for `range` in SQLite.
    pub fn listening_stats(&self, range: StatsRange) -> Result<ListeningStats, LibraryError> {
        let since_ms = sql_int(range.since_ms(self.clock.wall_ms()));
        let conn = self.conn();

        let (total_plays, total_listened_ms, unique_tracks): (i64, i64, i64) = conn
            .prepare_cached(
                "SELECT COUNT(*), COALESCE(SUM(listened_ms), 0), COUNT(DISTINCT track_id)
                 FROM history
                 WHERE (?1 = 0 OR started_at >= ?1)",
            )?
            .query_row([since_ms], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?;

        // Attribute each play to the track's primary (first stored) service so
        // multi-source tracks are never double-counted across services.
        let mut by_service: HashMap<SourceKind, (u64, u64)> = HashMap::new();
        {
            let mut stmt = conn.prepare_cached(
                "SELECT
                    (SELECT ts.kind FROM track_sources ts
                     WHERE ts.track_id = h.track_id
                     ORDER BY ts.rowid LIMIT 1) AS primary_kind,
                    COUNT(*) AS plays,
                    COALESCE(SUM(h.listened_ms), 0) AS listened_ms
                 FROM history h
                 WHERE (?1 = 0 OR h.started_at >= ?1)
                 GROUP BY primary_kind",
            )?;
            let rows = stmt.query_map([since_ms], |row| {
                Ok((
                    row.get::<_, Option<String>>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })?;
            for row in rows {
                let (kind, plays, listened) = row?;
                if let Some(source) = kind.as_deref().and_then(tracks::kind_of) {
                    by_service.insert(
                        source,
                        (
                            u64::try_from(plays).unwrap_or(0),
                            u64::try_from(listened).unwrap_or(0),
                        ),
                    );
                }
            }
        }
        let services = [
            SourceKind::YouTube,
            SourceKind::SoundCloud,
            SourceKind::Spotify,
        ]
        .into_iter()
        .map(|source| {
            let (plays, listened_ms) = by_service.get(&source).copied().unwrap_or((0, 0));
            ServiceStat {
                source,
                plays,
                listened_ms,
            }
        })
        .collect();

        let top_track_rows: Vec<(String, i64, i64)> = {
            let mut stmt = conn.prepare_cached(
                "SELECT track_id, COUNT(*) AS plays, COALESCE(SUM(listened_ms), 0) AS listened_ms
                 FROM history
                 WHERE (?1 = 0 OR started_at >= ?1)
                 GROUP BY track_id
                 ORDER BY plays DESC, listened_ms DESC, MAX(started_at) DESC
                 LIMIT ?2",
            )?;
            stmt.query_map([since_ms, sql_int(TOP_LIMIT)], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?
            .collect::<Result<_, _>>()?
        };
        let counted: Vec<(Uuid, i64, i64)> = top_track_rows
            .into_iter()
            .filter_map(|(id_text, plays, listened)| {
                Uuid::parse_str(&id_text)
                    .ok()
                    .map(|id| (id, plays, listened))
            })
            .collect();
        let ids: Vec<Uuid> = counted.iter().map(|(id, ..)| *id).collect();
        let rows = tracks::find_rows(&conn, &ids)?;
        let top_tracks: Vec<TopTrackStat> = counted
            .into_iter()
            .zip(rows)
            .filter_map(|((_, plays, listened), track)| {
                track.map(|track| TopTrackStat {
                    track,
                    plays: u64::try_from(plays).unwrap_or(0),
                    listened_ms: u64::try_from(listened).unwrap_or(0),
                })
            })
            .collect();

        let top_artists: Vec<TopArtistStat> = {
            let mut stmt = conn.prepare_cached(
                "WITH heard AS (
                    SELECT a.value AS artist, h.track_id, h.listened_ms, h.started_at,
                           t.artwork_url IS NOT NULL AS has_art
                    FROM history h
                    JOIN tracks t ON t.id = h.track_id
                    JOIN json_each(t.artists) a
                    WHERE (?1 = 0 OR h.started_at >= ?1)
                      AND a.value <> ''
                 ),
                 ranked AS (
                    SELECT artist, track_id,
                           ROW_NUMBER() OVER (
                               PARTITION BY artist
                               ORDER BY COUNT(*) DESC, MAX(started_at) DESC, track_id ASC
                           ) AS place
                    FROM heard
                    WHERE has_art
                    GROUP BY artist, track_id
                 )
                 SELECT
                    heard.artist,
                    COUNT(*) AS plays,
                    COALESCE(SUM(heard.listened_ms), 0) AS listened_ms,
                    MAX(ranked.track_id) AS cover_track
                 FROM heard
                 LEFT JOIN ranked ON ranked.artist = heard.artist AND ranked.place = 1
                 GROUP BY heard.artist
                 ORDER BY plays DESC, listened_ms DESC, heard.artist ASC
                 LIMIT ?2",
            )?;
            stmt.query_map([since_ms, sql_int(TOP_LIMIT)], |row| {
                Ok(TopArtistStat {
                    name: row.get(0)?,
                    plays: u64::try_from(row.get::<_, i64>(1)?).unwrap_or(0),
                    listened_ms: u64::try_from(row.get::<_, i64>(2)?).unwrap_or(0),
                    cover_track: row
                        .get::<_, Option<String>>(3)?
                        .and_then(|id| Uuid::parse_str(&id).ok()),
                })
            })?
            .collect::<Result<_, _>>()?
        };

        Ok(ListeningStats {
            range,
            total_plays: u64::try_from(total_plays).unwrap_or(0),
            total_listened_ms: u64::try_from(total_listened_ms).unwrap_or(0),
            unique_tracks: u64::try_from(unique_tracks).unwrap_or(0),
            services,
            top_tracks,
            top_artists,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::catalog::{SourceRef, Track};
    use crate::library::EndReason;
    use crate::library::testing::{START_MS, memory, song};

    fn track_from(n: u128, artist: &str, kind: SourceKind) -> Track {
        Track {
            artists: vec![artist.to_owned()],
            artwork_url: Some(format!("https://example.invalid/{n}.jpg")),
            sources: vec![SourceRef {
                kind,
                id: format!("{kind:?}-{n}"),
            }],
            ..song(n)
        }
    }

    #[test]
    fn empty_library_returns_zeroed_stats() {
        let (library, _) = memory();

        let stats = library.listening_stats(StatsRange::All).unwrap();

        assert_eq!(stats.total_plays, 0);
        assert_eq!(stats.total_listened_ms, 0);
        assert_eq!(stats.unique_tracks, 0);
        assert_eq!(stats.services.len(), 3);
        assert!(
            stats
                .services
                .iter()
                .all(|s| s.plays == 0 && s.listened_ms == 0)
        );
        assert!(stats.top_tracks.is_empty());
        assert!(stats.top_artists.is_empty());
    }

    #[test]
    fn aggregates_totals_services_top_tracks_and_artists_by_time_range() {
        let (library, clock) = memory();
        // Move clock forward 40 days from START_MS so we have plays in week, month, and older.
        clock.advance(Duration::from_millis(40 * DAY_MS));
        let now = library.now_ms();

        let yt = track_from(1, "Ada Brook", SourceKind::YouTube);
        let sc = track_from(2, "Nils Lind", SourceKind::SoundCloud);
        let sp = Track {
            // Multiple sources on one track should only attribute once (to primary source).
            sources: vec![
                SourceRef {
                    kind: SourceKind::Spotify,
                    id: "sp-3".to_owned(),
                },
                SourceRef::youtube("yt-match-3"),
            ],
            ..track_from(3, "Ada Brook", SourceKind::Spotify)
        };

        // 2 plays inside the last 7 days
        library.begin_play(1, &yt, now - 2 * DAY_MS).unwrap();
        library
            .end_play(1, Duration::from_secs(120), EndReason::Finished)
            .unwrap();
        library.begin_play(2, &yt, now - DAY_MS).unwrap();
        library
            .end_play(2, Duration::from_secs(60), EndReason::Skipped)
            .unwrap();

        // 1 play 15 days ago (inside 30 days, outside 7 days)
        library.begin_play(3, &sc, now - 15 * DAY_MS).unwrap();
        library
            .end_play(3, Duration::from_secs(180), EndReason::Finished)
            .unwrap();

        // 1 play 35 days ago (outside 30 days, included in All)
        library.begin_play(4, &sp, now - 35 * DAY_MS).unwrap();
        library
            .end_play(4, Duration::from_secs(200), EndReason::Finished)
            .unwrap();

        let week = library.listening_stats(StatsRange::Week).unwrap();
        assert_eq!(week.total_plays, 2);
        assert_eq!(week.total_listened_ms, 180_000);
        assert_eq!(week.unique_tracks, 1);
        assert_eq!(week.services[0].plays, 2); // YouTube
        assert_eq!(week.services[1].plays, 0); // SoundCloud
        assert_eq!(week.services[2].plays, 0); // Spotify

        let month = library.listening_stats(StatsRange::Month).unwrap();
        assert_eq!(month.total_plays, 3);
        assert_eq!(month.total_listened_ms, 360_000);
        assert_eq!(month.unique_tracks, 2);
        assert_eq!(month.services[0].plays, 2);
        assert_eq!(month.services[1].plays, 1);
        assert_eq!(month.services[2].plays, 0);

        let all = library.listening_stats(StatsRange::All).unwrap();
        assert_eq!(all.total_plays, 4);
        assert_eq!(all.total_listened_ms, 560_000);
        assert_eq!(all.unique_tracks, 3);
        // Multi-source Spotify track counts only once (as Spotify).
        assert_eq!(all.services[0].plays, 2);
        assert_eq!(all.services[1].plays, 1);
        assert_eq!(all.services[2].plays, 1);
        assert_eq!(all.top_tracks[0].track.id, yt.id);
        assert_eq!(all.top_tracks[0].plays, 2);
        assert_eq!(all.top_artists[0].name, "Ada Brook");
        assert_eq!(all.top_artists[0].plays, 3);
        assert_eq!(all.top_artists[0].listened_ms, 380_000);
        assert!(all.top_artists[0].cover_track.is_some());
    }

    #[test]
    fn caps_top_tracks_and_top_artists_at_ten() {
        let (library, _) = memory();
        for n in 1..=15_u128 {
            let track = track_from(n, &format!("Artist {n:02}"), SourceKind::YouTube);
            library
                .begin_play(n as u64, &track, START_MS + (n as u64) * 1_000)
                .unwrap();
            library
                .end_play(n as u64, Duration::from_secs(30), EndReason::Finished)
                .unwrap();
        }

        let stats = library.listening_stats(StatsRange::All).unwrap();

        assert_eq!(stats.total_plays, 15);
        assert_eq!(stats.top_tracks.len(), 10);
        assert_eq!(stats.top_artists.len(), 10);
    }

    #[test]
    fn an_artists_cover_is_their_most_played_song_with_a_picture() {
        let (library, _) = memory();
        let liked = track_from(1, "Ada Brook", SourceKind::YouTube);
        let rarer = track_from(9, "Ada Brook", SourceKind::YouTube);
        let bare = Track {
            artwork_url: None,
            ..track_from(5, "Ada Brook", SourceKind::YouTube)
        };
        let mut at = START_MS;
        let mut n = 0_u64;
        for (track, times) in [(&rarer, 1), (&liked, 3), (&bare, 6)] {
            for _ in 0..times {
                n += 1;
                at += 1_000;
                library.begin_play(n, track, at).unwrap();
                library
                    .end_play(n, Duration::from_secs(30), EndReason::Finished)
                    .unwrap();
            }
        }

        let stats = library.listening_stats(StatsRange::All).unwrap();

        assert_eq!(stats.top_artists[0].plays, 10);
        assert_eq!(stats.top_artists[0].cover_track, Some(liked.id));
    }
}
