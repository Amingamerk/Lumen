//! The match cache: which YouTube (or SoundCloud) item plays a Spotify song, and
//! how sure the match was. With it, what matching has learned of each imported
//! song and which songs still wait.

use rusqlite::{OptionalExtension, params};
use uuid::Uuid;

use super::{Library, LibraryError, tracks};
use crate::catalog::{SourceRef, Track};

/// How well a candidate fit, each part from 0 to 100.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MatchScores {
    pub artist: f64,
    pub title: f64,
    pub duration: f64,
    /// What the weights made of the three.
    pub overall: f64,
}

/// What Spotify's track metadata says of a song, looked up once.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpotifyMeta {
    pub isrc: Option<String>,
    pub explicit: bool,
}

/// An imported song that has no match yet and has not been given up on.
#[derive(Debug, Clone, PartialEq)]
pub struct Waiting {
    pub spotify_id: String,
    pub track: Track,
}

/// A song of one service, and the playable item that stands in for it.
#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub from: SourceRef,
    pub to: SourceRef,
    pub scores: MatchScores,
}

/// Joins a row of `track_sources s` to its match.
const MATCH_OF_SOURCE: &str = "JOIN matches m ON m.from_kind = s.kind AND m.from_id = s.source_id";

/// The imported songs (`l`, with their Spotify ref `s`) still waiting: neither
/// matched nor given up on.
const WAITING: &str = "FROM spotify_likes l
    JOIN track_sources s ON s.track_id = l.track_id AND s.kind = 'spotify'
    WHERE NOT EXISTS (
        SELECT 1 FROM matches m WHERE m.from_kind = s.kind AND m.from_id = s.source_id
    )
    AND s.source_id NOT IN (SELECT source_id FROM spotify_unmatched)";

impl Library {
    /// Keeps `found`, replacing what was kept for the same song.
    pub fn keep_match(&self, found: &Match) -> Result<(), LibraryError> {
        self.conn().execute(
            "INSERT OR REPLACE INTO matches
                (from_kind, from_id, to_kind, to_id,
                 artist_score, title_score, duration_score, overall_score)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                tracks::kind_name(found.from.kind),
                found.from.id,
                tracks::kind_name(found.to.kind),
                found.to.id,
                found.scores.artist,
                found.scores.title,
                found.scores.duration,
                found.scores.overall,
            ],
        )?;
        Ok(())
    }

    /// What is kept for `from`.
    // Only tests ask for one match: playing reads it with the Track.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn match_for(&self, from: &SourceRef) -> Result<Option<Match>, LibraryError> {
        let row = self
            .conn()
            .query_row(
                "SELECT to_kind, to_id, artist_score, title_score, duration_score, overall_score
                 FROM matches WHERE from_kind = ?1 AND from_id = ?2",
                params![tracks::kind_name(from.kind), from.id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        MatchScores {
                            artist: row.get(2)?,
                            title: row.get(3)?,
                            duration: row.get(4)?,
                            overall: row.get(5)?,
                        },
                    ))
                },
            )
            .optional()?;
        // A kind this Lumen does not know came from a newer one: no match.
        Ok(row.and_then(|(kind, id, scores)| {
            Some(Match {
                from: from.clone(),
                to: SourceRef {
                    kind: tracks::kind_of(&kind)?,
                    id,
                },
                scores,
            })
        }))
    }

    /// The next song to match, in the order the imported list shows them.
    pub fn next_to_match(&self) -> Result<Option<Waiting>, LibraryError> {
        let conn = self.conn();
        let next: Option<(String, String)> = conn
            .query_row(
                &format!(
                    "SELECT s.source_id, l.track_id {WAITING}
                     ORDER BY l.run DESC, l.position, l.rowid LIMIT 1"
                ),
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((spotify_id, id)) = next else {
            return Ok(None);
        };
        // An id Lumen did not write would be the same one again and again.
        let id = Uuid::parse_str(&id).map_err(|e| LibraryError::Corrupt(e.to_string()))?;
        Ok(tracks::find(&conn, id)?.map(|track| Waiting { spotify_id, track }))
    }

    /// Remembers that no match was found, so the song is not searched again.
    pub fn give_up_matching(&self, spotify_id: &str) -> Result<(), LibraryError> {
        self.conn().execute(
            "INSERT OR IGNORE INTO spotify_unmatched (source_id) VALUES (?1)",
            [spotify_id],
        )?;
        Ok(())
    }

    /// How many imported songs have a match, and how many there are.
    pub fn match_progress(&self) -> Result<(usize, usize), LibraryError> {
        let (matched, total): (i64, i64) = self.conn().query_row(
            &format!(
                "SELECT COUNT(*) FILTER (WHERE EXISTS (
                    SELECT 1 FROM track_sources s {MATCH_OF_SOURCE}
                    WHERE s.track_id = l.track_id AND s.kind = 'spotify'
                 )), COUNT(*)
                 FROM spotify_likes l"
            ),
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let count = |n: i64| usize::try_from(n).unwrap_or(0);
        Ok((count(matched), count(total)))
    }

    /// The imported songs that have had their turn, in the list's order: the
    /// matched ones, and those given up on, which the player passes over.
    pub fn spotify_queue(&self) -> Result<Vec<Uuid>, LibraryError> {
        let conn = self.conn();
        let mut ask = conn.prepare(&format!(
            "SELECT track_id FROM spotify_likes
             WHERE track_id NOT IN (SELECT l.track_id {WAITING})
             ORDER BY run DESC, position, rowid"
        ))?;
        let ids: Vec<String> = ask
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(ids
            .iter()
            .filter_map(|id| Uuid::parse_str(id).ok())
            .collect())
    }

    pub fn spotify_meta(&self, spotify_id: &str) -> Result<Option<SpotifyMeta>, LibraryError> {
        let meta = self
            .conn()
            .query_row(
                "SELECT isrc, explicit FROM spotify_isrc WHERE source_id = ?1",
                [spotify_id],
                |row| {
                    Ok(SpotifyMeta {
                        isrc: row.get(0)?,
                        explicit: row.get(1)?,
                    })
                },
            )
            .optional()?;
        Ok(meta)
    }

    /// Keeps what Spotify said of a song, for good, and gives its Track the
    /// ISRC.
    pub fn keep_spotify_meta(
        &self,
        spotify_id: &str,
        meta: &SpotifyMeta,
    ) -> Result<(), LibraryError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO spotify_isrc (source_id, isrc, explicit)
             VALUES (?1, ?2, ?3)",
            params![spotify_id, meta.isrc, meta.explicit],
        )?;
        tx.execute(
            "UPDATE tracks SET isrc = COALESCE(?2, isrc) WHERE id IN (
                SELECT track_id FROM track_sources
                WHERE kind = 'spotify' AND source_id = ?1
             )",
            params![spotify_id, meta.isrc],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Whether a song still waiting to be matched has not been looked up.
    pub fn spotify_lookups_pending(&self) -> Result<bool, LibraryError> {
        let pending = self.conn().query_row(
            &format!(
                "SELECT EXISTS (SELECT 1 {WAITING}
                    AND s.source_id NOT IN (SELECT source_id FROM spotify_isrc))"
            ),
            [],
            |row| row.get(0),
        )?;
        Ok(pending)
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::super::testing::{memory, reopen, song};
    use super::*;
    use crate::catalog::{SourceKind, Track};

    fn found() -> Match {
        Match {
            from: SourceRef {
                kind: SourceKind::Spotify,
                id: "4uLU6hMCjMI75M1A2tKUQC".to_owned(),
            },
            to: SourceRef {
                kind: SourceKind::YouTube,
                id: "dQw4w9WgXcQ".to_owned(),
            },
            scores: MatchScores {
                artist: 100.0,
                title: 91.5,
                duration: 74.081_822_068_171_79,
                overall: 87.25,
            },
        }
    }

    #[test]
    fn a_match_comes_back_with_its_scores_after_a_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let first = reopen(&path);
        first.keep_match(&found()).unwrap();
        drop(first);

        let again = reopen(&path).match_for(&found().from).unwrap();

        assert_eq!(again, Some(found()));
    }

    #[test]
    fn a_later_match_replaces_the_one_kept_before() {
        let (library, _) = memory();
        library.keep_match(&found()).unwrap();
        let better = Match {
            to: SourceRef {
                kind: SourceKind::SoundCloud,
                id: "42".to_owned(),
            },
            ..found()
        };

        library.keep_match(&better).unwrap();

        assert_eq!(library.match_for(&found().from).unwrap(), Some(better));
    }

    /// Song `n` as the import stores it: a Track only Spotify knows.
    fn imported(n: u128) -> Track {
        Track {
            sources: vec![SourceRef {
                kind: SourceKind::Spotify,
                id: format!("spotify{n:015}"),
            }],
            ..song(n)
        }
    }

    /// A library that imported songs 1 to `count`.
    fn with_imported(count: u128) -> Library {
        let (library, _) = memory();
        let import = library.begin_spotify_import().unwrap();
        let songs: Vec<_> = (1..=count).map(|n| (n as usize, imported(n))).collect();
        library.store_spotify_page(&songs, import).unwrap();
        library
    }

    fn matched(library: &Library, n: u128, video: &str) {
        let found = Match {
            from: imported(n).sources.remove(0),
            to: SourceRef {
                kind: SourceKind::YouTube,
                id: video.to_owned(),
            },
            ..found()
        };
        library.keep_match(&found).unwrap();
    }

    fn refs(library: &Library, n: u128) -> Vec<String> {
        let track = library.track(Uuid::from_u128(n)).unwrap().unwrap();
        track.sources.into_iter().map(|source| source.id).collect()
    }

    #[test]
    fn a_matched_song_carries_its_youtube_ref_and_is_no_longer_greyed_out() {
        let library = with_imported(2);

        matched(&library, 1, "video000001");

        assert_eq!(refs(&library, 1), ["spotify000000000000001", "video000001"]);
        let rows = library.spotify_slice(0, 10).unwrap().tracks;
        assert_eq!((rows[0].unmatched, rows[1].unmatched), (false, true));
    }

    #[test]
    fn keeping_a_matched_song_again_leaves_the_match_to_say_what_plays_it() {
        let library = with_imported(1);
        matched(&library, 1, "video000001");
        let played = library.track(Uuid::from_u128(1)).unwrap().unwrap();

        assert_eq!(library.keep(&played).unwrap(), played.id);
        matched(&library, 1, "video000002");

        assert_eq!(refs(&library, 1), ["spotify000000000000001", "video000002"]);
    }

    #[test]
    fn songs_wait_in_spotifys_order_until_matched_or_given_up() {
        let library = with_imported(3);
        let next = |library: &Library| {
            let waiting = library.next_to_match().unwrap();
            waiting.map(|waiting| waiting.track.title)
        };
        assert_eq!(next(&library).as_deref(), Some("Song 1"));
        assert_eq!(library.match_progress().unwrap(), (0, 3));

        matched(&library, 1, "video000001");
        assert_eq!(next(&library).as_deref(), Some("Song 2"));
        library
            .give_up_matching(&imported(2).sources[0].id)
            .unwrap();

        assert_eq!(next(&library).as_deref(), Some("Song 3"));
        assert_eq!(library.match_progress().unwrap(), (1, 3));
        // The queue holds what can play, and what will be skipped with a word
        // about it, but nothing still waiting.
        let queued = library.spotify_queue().unwrap();
        assert_eq!(queued, [Uuid::from_u128(1), Uuid::from_u128(2)]);
        matched(&library, 3, "video000003");
        assert_eq!(next(&library), None);
    }

    #[test]
    fn what_spotify_said_of_a_song_is_kept_for_good_also_when_it_had_no_isrc() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lumen.db");
        let library = reopen(&path);
        let import = library.begin_spotify_import().unwrap();
        library
            .store_spotify_page(&[(0, imported(1)), (1, imported(2))], import)
            .unwrap();
        let (one, two) = (
            imported(1).sources[0].id.clone(),
            imported(2).sources[0].id.clone(),
        );
        assert!(library.spotify_lookups_pending().unwrap());
        let with = SpotifyMeta {
            isrc: Some("USUM71703861".to_owned()),
            explicit: true,
        };

        library.keep_spotify_meta(&one, &with).unwrap();
        library
            .keep_spotify_meta(&two, &SpotifyMeta::default())
            .unwrap();
        drop(library);
        let library = reopen(&path);

        assert_eq!(library.spotify_meta(&one).unwrap(), Some(with));
        assert_eq!(
            library.spotify_meta(&two).unwrap(),
            Some(SpotifyMeta::default())
        );
        assert!(!library.spotify_lookups_pending().unwrap());
        let waiting = library.next_to_match().unwrap().unwrap();
        assert_eq!(waiting.track.isrc.as_deref(), Some("USUM71703861"));
    }

    #[test]
    fn a_matched_song_needs_no_lookup() {
        let library = with_imported(1);

        matched(&library, 1, "video000001");

        assert!(!library.spotify_lookups_pending().unwrap());
    }

    #[test]
    fn an_unknown_song_has_no_match() {
        let (library, _) = memory();

        assert_eq!(library.match_for(&found().from).unwrap(), None);
    }
}
