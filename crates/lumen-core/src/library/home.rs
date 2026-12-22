//! What Home shows: quick picks (recently played playlists and songs), a row of
//! the latest plays, a song grid of the latest likes, and the playlists. Each
//! is bounded, so Home stays cheap however large the library is.

use rusqlite::params;
use serde::Serialize;
use uuid::Uuid;

use super::{Library, LibraryError, PlaylistSummary, tracks};
use crate::catalog::{SourceKind, TrackRow};

/// The most cards one Home card shelf holds.
pub const HOME_CARDS: usize = 8;
/// The most songs a Home song-grid shelf holds (two pages of 12).
pub const HOME_SONGS: usize = 24;
/// The most compact quick-pick tiles at the top of Home.
pub const HOME_QUICK: usize = 8;
/// How many quick-pick slots are reserved for recently played playlists when
/// recent songs can fill the rest.
const QUICK_PLAYLISTS_MIN: usize = 4;

/// One compact tile at the top of Home.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum QuickPick {
    Playlist { playlist: PlaylistSummary },
    Song { track: TrackRow },
}

/// Home's shelves, optionally narrowed to one source. A shelf with nothing in
/// it is empty, not missing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HomeView {
    /// The source these shelves are filtered by, or `None` for all of them.
    pub source: Option<SourceKind>,
    /// Playlists played lately, then songs played lately: eight at most.
    pub quick: Vec<QuickPick>,
    /// Songs played, the latest first, each once.
    pub recent: Vec<TrackRow>,
    /// Liked songs, the newest like first.
    pub liked: Vec<TrackRow>,
    pub playlists: Vec<PlaylistSummary>,
}

const TRACK_HAS_SOURCE: &str = "(
    EXISTS (
        SELECT 1 FROM track_sources ts
        WHERE ts.track_id = t_ref.track_id AND ts.kind = ?1
    )
    OR EXISTS (
        SELECT 1 FROM track_sources ts
        JOIN matches m ON m.from_kind = ts.kind AND m.from_id = ts.source_id
        WHERE ts.track_id = t_ref.track_id AND m.to_kind = ?1
    )
)";

/// The songs played from the source `?1`, the latest first, `?2` at most. The
/// plays are grouped first, so the source is looked up once per song.
fn recent_for_sql() -> String {
    format!(
        "SELECT t_ref.track_id FROM (
             SELECT track_id, MAX(started_at) AS last_at, MAX(id) AS last_id
             FROM history GROUP BY track_id
         ) t_ref
         WHERE {TRACK_HAS_SOURCE}
         ORDER BY t_ref.last_at DESC, t_ref.last_id DESC
         LIMIT ?2"
    )
}

impl Library {
    /// The rows of the songs `ids`, in their order. A song the library has not
    /// is left out.
    pub fn track_rows(&self, ids: &[Uuid]) -> Result<Vec<TrackRow>, LibraryError> {
        let conn = self.conn();
        tracks::list_rows(&conn, ids)
    }

    /// The rows of the songs `ids`, read in a fixed few queries: one for each
    /// id, in their order, `None` for a song the library has not or cannot
    /// read. Each row is what [`Library::track`] and [`Library::unplayable`]
    /// give.
    pub fn find_rows(&self, ids: &[Uuid]) -> Vec<Option<TrackRow>> {
        let read = |ids: &[Uuid]| tracks::find_rows(&self.conn(), ids);
        read(ids).unwrap_or_else(|_| {
            // One such song must not take the rest of the list with it.
            let alone = |&id| read(&[id]).ok()?.pop()?;
            ids.iter().map(alone).collect()
        })
    }

    pub fn home(&self, source: Option<SourceKind>) -> Result<HomeView, LibraryError> {
        let recent = self.recent_for(source, HOME_CARDS)?;
        let liked = self.liked_for(source, HOME_SONGS)?;
        let playlists = self.playlists_for(source, HOME_CARDS)?;
        let played = self.played_playlists_for(source, HOME_QUICK)?;

        let playlist_cap = QUICK_PLAYLISTS_MIN.max(HOME_QUICK.saturating_sub(recent.len()));
        let first = played.into_iter().take(playlist_cap);
        let mut quick: Vec<QuickPick> = first
            .map(|playlist| QuickPick::Playlist { playlist })
            .collect();
        let remaining = HOME_QUICK.saturating_sub(quick.len());
        quick.extend(
            recent
                .iter()
                .take(remaining)
                .cloned()
                .map(|track| QuickPick::Song { track }),
        );

        Ok(HomeView {
            source,
            quick,
            recent,
            liked,
            playlists,
        })
    }

    fn recent_for(
        &self,
        source: Option<SourceKind>,
        limit: usize,
    ) -> Result<Vec<TrackRow>, LibraryError> {
        let Some(kind) = source else {
            return Ok(self.recent_slice(0, limit)?.tracks);
        };
        let conn = self.conn();
        let mut ask = conn.prepare_cached(&recent_for_sql())?;
        let ids: Vec<String> = ask
            .query_map(
                params![tracks::kind_name(kind), super::sql_int(limit)],
                |row| row.get(0),
            )?
            .collect::<Result<_, _>>()?;
        let ids: Vec<Uuid> = ids
            .iter()
            .filter_map(|id| Uuid::parse_str(id).ok())
            .collect();
        tracks::list_rows(&conn, &ids)
    }

    fn liked_for(
        &self,
        source: Option<SourceKind>,
        limit: usize,
    ) -> Result<Vec<TrackRow>, LibraryError> {
        let Some(kind) = source else {
            return Ok(self.liked_slice(0, limit)?.tracks);
        };
        let conn = self.conn();
        let mut ask = conn.prepare_cached(&format!(
            "SELECT t_ref.track_id FROM likes t_ref
             WHERE {TRACK_HAS_SOURCE}
             ORDER BY t_ref.liked_at DESC, t_ref.rowid DESC
             LIMIT ?2"
        ))?;
        let ids: Vec<String> = ask
            .query_map(
                params![tracks::kind_name(kind), super::sql_int(limit)],
                |row| row.get(0),
            )?
            .collect::<Result<_, _>>()?;
        let ids: Vec<Uuid> = ids
            .iter()
            .filter_map(|id| Uuid::parse_str(id).ok())
            .collect();
        tracks::list_rows(&conn, &ids)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::catalog::{SourceRef, Track};
    use crate::library::testing::{START_MS, memory, song};
    use crate::library::{Match, MatchScores};

    fn ids(rows: &[TrackRow]) -> Vec<uuid::Uuid> {
        rows.iter().map(|row| row.id).collect()
    }

    fn sourced(n: u128, kind: SourceKind) -> Track {
        let mut track = song(n);
        track.sources = vec![SourceRef {
            kind,
            id: format!("{kind:?}-{n}"),
        }];
        track
    }

    /// Songs 1 to 8, each played 300 times, with ties in the time of the latest
    /// play. Every third is from YouTube, the rest from SoundCloud, and song 7
    /// has a Match on YouTube.
    fn much_history() -> rusqlite::Connection {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::library::schema::migrate(&mut conn).unwrap();
        for n in 1..=8_i64 {
            let kind = if n % 3 == 0 { "youtube" } else { "soundcloud" };
            conn.execute(
                "INSERT INTO tracks (id, title, artists, duration_ms) VALUES (?1, ?1, '[]', 1)",
                [format!("t{n}")],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO track_sources (kind, source_id, track_id) VALUES (?1, ?2, ?3)",
                params![kind, format!("s{n}"), format!("t{n}")],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO matches (from_kind, from_id, to_kind, to_id,
                 artist_score, title_score, duration_score, overall_score)
             VALUES ('soundcloud', 's7', 'youtube', 'found', 1, 1, 1, 1)",
            [],
        )
        .unwrap();
        let tx = conn.transaction().unwrap();
        for play in 0..300_i64 {
            // Inserted in an order that differs from the ids, so only the
            // latest play's row id can break a tie.
            for n in [5_i64, 2, 8, 1, 7, 3, 6, 4] {
                // Songs share their latest time in pairs.
                let started = play * 10 + (n + 1) / 2;
                tx.execute(
                    "INSERT INTO history (track_id, started_at) VALUES (?1, ?2)",
                    params![format!("t{n}"), started],
                )
                .unwrap();
            }
        }
        tx.commit().unwrap();
        conn
    }

    /// The ids `sql` gives, and how many steps of SQLite's machine it took.
    fn recent_ids(conn: &rusqlite::Connection, sql: &str, kind: &str) -> (Vec<String>, i32) {
        let mut ask = conn.prepare(sql).unwrap();
        let ids = ask
            .query_map(params![kind, 24], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        (ids, ask.get_status(rusqlite::StatementStatus::VmStep))
    }

    #[test]
    fn the_recent_songs_of_a_source_keep_their_order_also_where_times_tie() {
        let conn = much_history();

        let (soundcloud, _) = recent_ids(&conn, &recent_for_sql(), "soundcloud");
        let (youtube, _) = recent_ids(&conn, &recent_for_sql(), "youtube");

        // Newest time first; of two with the same time, the one whose play was
        // written later.
        assert_eq!(soundcloud, ["t7", "t8", "t5", "t4", "t1", "t2"]);
        assert_eq!(youtube, ["t7", "t6", "t3"]);
    }

    #[test]
    fn the_source_of_a_recent_song_is_looked_up_once_per_song_not_per_play() {
        let conn = much_history();
        // What it was before: the filter runs on every row of the history.
        let per_play = format!(
            "SELECT t_ref.track_id FROM history t_ref
             WHERE {TRACK_HAS_SOURCE}
             GROUP BY t_ref.track_id
             ORDER BY MAX(t_ref.started_at) DESC, MAX(t_ref.id) DESC
             LIMIT ?2"
        );
        let (golden, before) = recent_ids(&conn, &per_play, "youtube");

        let (ids, steps) = recent_ids(&conn, &recent_for_sql(), "youtube");

        assert_eq!(ids, golden);
        assert!(steps * 2 < before, "{steps} steps against {before}");
    }

    #[test]
    fn recently_played_comes_newest_first_with_each_song_once() {
        let (library, _) = memory();
        for (play, n) in [(1, 1), (2, 2), (3, 1)] {
            library
                .begin_play(play, &song(n), START_MS + play * 1_000)
                .unwrap();
        }

        let home = library.home(None).unwrap();

        assert_eq!(home.source, None);
        assert_eq!(ids(&home.recent), [song(1).id, song(2).id]);
    }

    #[test]
    fn an_empty_library_has_no_cards() {
        let (library, _) = memory();

        let home = library.home(None).unwrap();

        assert!(home.quick.is_empty());
        assert!(home.recent.is_empty());
        assert!(home.liked.is_empty());
        assert!(home.playlists.is_empty());
    }

    #[test]
    fn each_shelf_is_bounded() {
        let (library, _) = memory();
        for n in 1..=(HOME_SONGS as u128 + 5) {
            library.like(&song(n)).unwrap();
        }
        for n in 1..=(HOME_CARDS as u128 + 5) {
            library.create_playlist(&format!("List {n}")).unwrap();
        }

        let home = library.home(None).unwrap();

        assert_eq!(home.liked.len(), HOME_SONGS);
        assert_eq!(home.playlists.len(), HOME_CARDS);
        assert_eq!(home.liked[0].id, song(HOME_SONGS as u128 + 5).id);
    }

    #[test]
    fn a_playlist_card_carries_the_art_of_its_first_song_with_a_picture() {
        let (library, _) = memory();
        let list = library.create_playlist("Mix").unwrap();
        let mut bare = song(1);
        bare.artwork_url = None;
        let mut covered = song(2);
        covered.artwork_url = Some("https://example.test/2.jpg".to_owned());
        library.add_to_playlist(&list.id, &bare).unwrap();
        library.add_to_playlist(&list.id, &covered).unwrap();

        let home = library.home(None).unwrap();

        assert_eq!(home.playlists[0].track_count, 2);
        assert_eq!(home.playlists[0].cover_track, Some(covered.id));
    }

    #[test]
    fn quick_picks_put_recently_played_playlists_before_recent_songs_up_to_eight() {
        let (library, clock) = memory();
        let mut lists = Vec::new();
        for n in 1..=6 {
            let list = library.create_playlist(&format!("Mix {n}")).unwrap();
            clock.advance(std::time::Duration::from_secs(1));
            library.mark_playlist_played(&list.id).unwrap();
            lists.push(list);
        }
        // With only 1 recent song, up to 7 played playlists fit (6 here) + 1 song.
        library.begin_play(1, &song(1), START_MS + 1_000).unwrap();
        let sparse = library.home(None).unwrap();
        assert_eq!(sparse.quick.len(), 7);
        assert!(matches!(
            &sparse.quick[0],
            QuickPick::Playlist { playlist } if playlist.id == lists[5].id
        ));
        assert!(matches!(
            &sparse.quick[6],
            QuickPick::Song { track } if track.id == song(1).id
        ));

        // With 8 recent songs, quick picks balance 4 playlists + 4 songs.
        for n in 2..=8_u64 {
            library
                .begin_play(n, &song(n.into()), START_MS + n * 1_000)
                .unwrap();
        }
        let full = library.home(None).unwrap();
        assert_eq!(full.quick.len(), HOME_QUICK);
        let playlist_count = full
            .quick
            .iter()
            .filter(|pick| matches!(pick, QuickPick::Playlist { .. }))
            .count();
        assert_eq!(playlist_count, QUICK_PLAYLISTS_MIN);
        assert_eq!(
            serde_json::to_value(&full.quick[0]).unwrap()["kind"],
            json!("playlist")
        );
        assert_eq!(
            serde_json::to_value(&full.quick[4]).unwrap()["kind"],
            json!("song")
        );
    }

    #[test]
    fn filtering_by_source_narrows_every_shelf_including_matched_tracks_and_playlists() {
        let (library, clock) = memory();
        let yt = sourced(1, SourceKind::YouTube);
        let sc = sourced(2, SourceKind::SoundCloud);
        let sp = sourced(3, SourceKind::Spotify);

        library.like(&yt).unwrap();
        library.like(&sc).unwrap();
        library.like(&sp).unwrap();
        // Match the Spotify track to YouTube so it also appears under YouTube.
        library
            .keep_match(&Match {
                from: sp.sources[0].clone(),
                to: SourceRef {
                    kind: SourceKind::YouTube,
                    id: "yt-match-3".to_owned(),
                },
                scores: MatchScores {
                    title: 100.0,
                    artist: 100.0,
                    duration: 100.0,
                    overall: 100.0,
                },
            })
            .unwrap();

        library.begin_play(1, &yt, START_MS + 1_000).unwrap();
        library.begin_play(2, &sc, START_MS + 2_000).unwrap();
        library.begin_play(3, &sp, START_MS + 3_000).unwrap();

        let sc_list = library.create_playlist("Cloud Mix").unwrap();
        library.add_to_playlist(&sc_list.id, &sc).unwrap();
        clock.advance(std::time::Duration::from_secs(1));
        library.mark_playlist_played(&sc_list.id).unwrap();

        let yt_list = library.create_playlist("Tube Mix").unwrap();
        library.add_to_playlist(&yt_list.id, &yt).unwrap();
        clock.advance(std::time::Duration::from_secs(1));
        library.mark_playlist_played(&yt_list.id).unwrap();

        let cloud = library.home(Some(SourceKind::SoundCloud)).unwrap();
        assert_eq!(cloud.source, Some(SourceKind::SoundCloud));
        assert_eq!(ids(&cloud.recent), [sc.id]);
        assert_eq!(ids(&cloud.liked), [sc.id]);
        assert_eq!(cloud.playlists.len(), 1);
        assert_eq!(cloud.playlists[0].id, sc_list.id);
        assert_eq!(cloud.quick.len(), 2);

        let tube = library.home(Some(SourceKind::YouTube)).unwrap();
        assert_eq!(tube.source, Some(SourceKind::YouTube));
        assert_eq!(ids(&tube.recent), [sp.id, yt.id]);
        assert_eq!(ids(&tube.liked), [sp.id, yt.id]);
        assert_eq!(tube.playlists.len(), 1);
        assert_eq!(tube.playlists[0].id, yt_list.id);
    }
}
