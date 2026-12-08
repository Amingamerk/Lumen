//! Tracks as the library keeps them: one row per song, however many services
//! know it, found again by any of its `SourceRef`s.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use super::{Library, LibraryError, matches, soundcloud};
use crate::catalog::{SourceKind, SourceRef, Track, TrackRow};

/// The Track that holds a ref.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Owner {
    pub track: Uuid,
    /// Whether that Track is liked.
    pub liked: bool,
}

pub(super) fn kind_name(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::YouTube => "youtube",
        SourceKind::SoundCloud => "soundcloud",
        SourceKind::Spotify => "spotify",
    }
}

pub(super) fn kind_of(name: &str) -> Option<SourceKind> {
    match name {
        "youtube" => Some(SourceKind::YouTube),
        "soundcloud" => Some(SourceKind::SoundCloud),
        "spotify" => Some(SourceKind::Spotify),
        _ => None,
    }
}

impl Library {
    /// Which of `refs` the library holds, and in which Track.
    pub fn owners(&self, refs: &[SourceRef]) -> Result<HashMap<SourceRef, Owner>, LibraryError> {
        let conn = self.conn();
        let mut owners = HashMap::new();
        for reference in refs {
            if let Some(track) = holder(&conn, reference)? {
                let liked = conn
                    .prepare_cached("SELECT EXISTS (SELECT 1 FROM likes WHERE track_id = ?1)")?
                    .query_row([track.to_string()], |row| row.get(0))?;
                owners.insert(reference.clone(), Owner { track, liked });
            }
        }
        Ok(owners)
    }

    /// Whether the Track `track` would be kept as already has a Match or a
    /// Source choice, which then says what it plays.
    pub fn has_choice(&self, track: &Track) -> Result<bool, LibraryError> {
        let conn = self.conn();
        let id = kept_as(&conn, track)?;
        let chosen = conn.query_row(
            "SELECT EXISTS (
                SELECT 1 FROM track_sources s
                JOIN matches m ON m.from_kind = s.kind AND m.from_id = s.source_id
                WHERE s.track_id = ?1
             )",
            [id.to_string()],
            |row| row.get(0),
        )?;
        Ok(chosen)
    }
}

/// The id `track` is kept under: its own if that Track holds one of its refs,
/// else that of the first ref known, else its own.
fn kept_as(conn: &Connection, track: &Track) -> Result<Uuid, LibraryError> {
    let mut known = None;
    for reference in &track.sources {
        let held = holder(conn, reference)?;
        if held == Some(track.id) {
            return Ok(track.id);
        }
        known = known.or(held);
    }
    Ok(known.unwrap_or(track.id))
}

/// The id of the Track that holds `reference`.
fn holder(conn: &Connection, reference: &SourceRef) -> Result<Option<Uuid>, LibraryError> {
    let known: Option<String> = conn
        .prepare_cached("SELECT track_id FROM track_sources WHERE kind = ?1 AND source_id = ?2")?
        .query_row(params![kind_name(reference.kind), reference.id], |row| {
            row.get(0)
        })
        .optional()?;
    Ok(known.and_then(|text| Uuid::parse_str(&text).ok()))
}

/// Stores `track` and its refs, and gives the id it is kept under. A song
/// already known by one of its refs keeps the id it had, so there is one Track
/// per ref; its own id comes first, if that Track holds one of them.
pub(super) fn ensure(conn: &Connection, track: &Track) -> Result<Uuid, LibraryError> {
    let id = kept_as(conn, track)?;
    let artists = serde_json::to_string(&track.artists).unwrap_or_else(|_| "[]".to_owned());
    // What a later sighting leaves out does not wipe what was learned before.
    conn.execute(
        "INSERT INTO tracks (id, title, artists, album, duration_ms, artwork_url, isrc)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(id) DO UPDATE SET
            title = excluded.title,
            artists = CASE WHEN excluded.artists = '[]' THEN artists ELSE excluded.artists END,
            album = COALESCE(excluded.album, album),
            duration_ms = CASE WHEN excluded.duration_ms = 0 THEN duration_ms ELSE excluded.duration_ms END,
            artwork_url = COALESCE(excluded.artwork_url, artwork_url),
            isrc = COALESCE(excluded.isrc, isrc)",
        params![
            id.to_string(),
            track.title,
            artists,
            track.album,
            track.duration_ms,
            track.artwork_url,
            track.isrc
        ],
    )?;
    // A song only Spotify holds gains no stream of its own: its Match says what
    // plays it.
    let spotify_only: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM track_sources WHERE track_id = ?1 AND kind = 'spotify')
            AND NOT EXISTS (
                SELECT 1 FROM track_sources WHERE track_id = ?1 AND kind <> 'spotify'
            )",
        [id.to_string()],
        |row| row.get(0),
    )?;
    let mut gained_spotify = false;
    for reference in &track.sources {
        if spotify_only && reference.kind != SourceKind::Spotify {
            continue;
        }
        // A matched Spotify song gets no ref of the matched kind: the match
        // cache alone says what plays it. A ref a caller still holds may be of
        // a match that has been replaced since. A song kept on Spotify, matched
        // to itself, gets no ref at all: the one held may be of the match it
        // had.
        let added = conn.execute(
            "INSERT OR IGNORE INTO track_sources (kind, source_id, track_id)
             SELECT ?1, ?2, ?3 WHERE NOT EXISTS (
                SELECT 1 FROM track_sources s
                JOIN matches m ON m.from_kind = s.kind AND m.from_id = s.source_id
                WHERE s.track_id = ?3 AND s.kind = 'spotify' AND m.to_kind IN (?1, 'spotify')
             )",
            params![kind_name(reference.kind), reference.id, id.to_string()],
        )?;
        gained_spotify |= added > 0 && reference.kind == SourceKind::Spotify;
    }
    if spotify_only || gained_spotify {
        match_its_stream(conn, id, track)?;
    }
    Ok(id)
}

/// A Spotify ref that comes with a stream, as a Search row of several services
/// does, has that stream for its Match if the Search offered one, so matching
/// never searches for it. A Match or a Source choice it already has stays.
fn match_its_stream(conn: &Connection, id: Uuid, track: &Track) -> Result<(), LibraryError> {
    let Some(stream) = track.playable_source() else {
        return Ok(());
    };
    for reference in &track.sources {
        if reference.kind != SourceKind::Spotify || holder(conn, reference)? != Some(id) {
            continue;
        }
        if matches::keep_offered(conn, &reference.id, stream)? {
            conn.execute(
                "DELETE FROM spotify_unmatched WHERE source_id = ?1",
                [&reference.id],
            )?;
        }
    }
    Ok(())
}

/// Where the picture of the Track under `id` is fetched from, if it has one.
pub(super) fn artwork_url(conn: &Connection, id: Uuid) -> Result<Option<String>, LibraryError> {
    let url = conn
        .query_row(
            "SELECT artwork_url FROM tracks WHERE id = ?1",
            [id.to_string()],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()?;
    Ok(url.flatten())
}

/// The Track kept under `id`, as a list shows it.
pub(super) fn find_row(conn: &Connection, id: Uuid) -> Result<Option<TrackRow>, LibraryError> {
    let Some(track) = find(conn, id)? else {
        return Ok(None);
    };
    Ok(Some(TrackRow {
        unplayable: soundcloud::unplayable(conn, &track)?,
        ..TrackRow::from(&track)
    }))
}

/// The Track kept under `id`.
pub(super) fn find(conn: &Connection, id: Uuid) -> Result<Option<Track>, LibraryError> {
    let row = conn
        .query_row(
            "SELECT title, artists, album, duration_ms, artwork_url, isrc FROM tracks WHERE id = ?1",
            [id.to_string()],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, u32>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                ))
            },
        )
        .optional()?;
    let Some((title, artists, album, duration_ms, artwork_url, isrc)) = row else {
        return Ok(None);
    };
    // Its own refs, then what matches give it to play from. A stream of its
    // own, as a Search row brings, gives way to a Match or Source choice that
    // it would otherwise be played ahead of.
    let mut refs = conn.prepare_cached(
        "SELECT kind, source_id FROM (
            SELECT kind, source_id, 0 AS matched, rowid AS place
            FROM track_sources own WHERE track_id = ?1 AND (kind = 'spotify' OR NOT EXISTS (
                SELECT 1 FROM track_sources s
                JOIN matches m ON m.from_kind = s.kind AND m.from_id = s.source_id
                WHERE s.track_id = ?1 AND s.kind = 'spotify'
                AND (m.to_kind IN ('spotify', own.kind)
                    OR (m.to_kind = 'soundcloud' AND own.kind = 'youtube'))
                AND NOT (m.to_kind = own.kind AND m.to_id = own.source_id)
            ))
            UNION ALL
            SELECT m.to_kind, m.to_id, 1, s.rowid
            FROM track_sources s
            JOIN matches m ON m.from_kind = s.kind AND m.from_id = s.source_id
            WHERE s.track_id = ?1 AND NOT EXISTS (
                SELECT 1 FROM track_sources own
                WHERE own.track_id = ?1 AND own.kind = m.to_kind AND own.source_id = m.to_id
            )
         ) ORDER BY matched, place",
    )?;
    let sources = refs
        .query_map([id.to_string()], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .filter_map(Result::ok)
        .filter_map(|(kind, id)| {
            Some(SourceRef {
                kind: kind_of(&kind)?,
                id,
            })
        })
        .collect();
    Ok(Some(Track {
        id,
        title,
        artists: serde_json::from_str(&artists).unwrap_or_default(),
        album,
        duration_ms,
        artwork_url,
        isrc,
        sources,
    }))
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::super::testing::{memory, song};
    use super::super::{Library, Match, MatchScores, Owner};
    use crate::catalog::{SourceKind, SourceRef, Track};

    fn tube(n: u128) -> SourceRef {
        song(n).sources.remove(0)
    }

    fn cloud(n: u128) -> SourceRef {
        SourceRef::soundcloud(&n.to_string())
    }

    fn spot(n: u128) -> SourceRef {
        SourceRef {
            kind: SourceKind::Spotify,
            id: format!("{n:022}"),
        }
    }

    /// The song `n` with these refs, as a Search row holds one.
    fn with(n: u128, sources: &[SourceRef]) -> Track {
        Track {
            sources: sources.to_vec(),
            ..song(n)
        }
    }

    fn refs(library: &Library, id: u128) -> Vec<SourceRef> {
        let track = library.track(Uuid::from_u128(id)).unwrap();
        track.map_or_else(Vec::new, |track| track.sources)
    }

    fn scores(duration: f64) -> MatchScores {
        MatchScores {
            artist: 100.0,
            title: 90.0,
            duration,
            overall: 95.0,
        }
    }

    /// What a Search says of the Matches its rows would make.
    fn offer(library: &Library, pairs: &[(SourceRef, SourceRef)]) {
        let offers: Vec<(Match, Track)> = pairs
            .iter()
            .map(|(from, to)| {
                let found = Match {
                    from: from.clone(),
                    to: to.clone(),
                    scores: scores(0.0),
                };
                (found, with(9, std::slice::from_ref(to)))
            })
            .collect();
        library.offer_matches(&offers).unwrap();
    }

    fn matched_to(library: &Library, from: &SourceRef) -> Option<SourceRef> {
        library.match_for(from).unwrap().map(|found| found.to)
    }

    #[test]
    fn a_ref_is_owned_by_the_track_that_holds_it() {
        let (library, _) = memory();
        library.like(&with(1, &[cloud(1)])).unwrap();
        library.keep(&with(2, &[tube(2)])).unwrap();

        let owners = library.owners(&[cloud(1), tube(2), tube(3)]).unwrap();

        let owner = |n, liked| Owner {
            track: Uuid::from_u128(n),
            liked,
        };
        assert_eq!(owners.len(), 2);
        assert_eq!(owners[&cloud(1)], owner(1, true));
        assert_eq!(owners[&tube(2)], owner(2, false));
    }

    #[test]
    fn a_song_of_three_services_is_one_track_that_matching_leaves_alone() {
        let (library, _) = memory();
        let merged = with(1, &[tube(1), cloud(1), spot(1)]);
        let list = library.create_playlist("Mix").unwrap();
        offer(&library, &[(spot(1), tube(1))]);

        library.add_to_playlist(&list.id, &merged).unwrap();
        library.like(&merged).unwrap();

        assert_eq!(refs(&library, 1), merged.sources);
        assert_eq!(matched_to(&library, &spot(1)), Some(tube(1)));
        assert_eq!(library.next_to_match().unwrap(), None);
        assert_eq!(library.match_progress().unwrap(), (1, 1));
        assert!(!library.spotify_waiting(Uuid::from_u128(1)).unwrap());
    }

    #[test]
    fn a_track_known_by_one_ref_gains_the_others_and_none_is_taken_from_another() {
        let (library, _) = memory();
        library.keep(&with(1, &[tube(1)])).unwrap();
        library.like(&with(2, &[cloud(2)])).unwrap();

        // The row shows the liked one's id.
        offer(&library, &[(spot(3), tube(1))]);
        let merged = with(2, &[tube(1), cloud(2), spot(3)]);
        assert_eq!(library.keep(&merged).unwrap(), Uuid::from_u128(2));

        assert_eq!(refs(&library, 1), [tube(1)]);
        // The Match names the other Track's video without taking it.
        assert_eq!(refs(&library, 2), [cloud(2), spot(3), tube(1)]);
        assert_eq!(library.liked_count().unwrap(), 1);
        // Shown under another id, it is kept where its first known ref is.
        let elsewhere = with(9, &[tube(1), cloud(2)]);
        assert_eq!(library.keep(&elsewhere).unwrap(), Uuid::from_u128(1));
    }

    #[test]
    fn a_spotify_song_gains_no_stream_of_its_own_but_a_match() {
        let (library, _) = memory();
        library.keep(&with(1, &[spot(1)])).unwrap();
        library.give_up_matching(&spot(1).id).unwrap();
        offer(&library, &[(spot(1), tube(1))]);

        library
            .keep(&with(1, &[tube(1), cloud(1), spot(1)]))
            .unwrap();

        // Its own ref, then what the Match gives it.
        assert_eq!(refs(&library, 1), [spot(1), tube(1)]);
        assert!(library.owners(&[tube(1), cloud(1)]).unwrap().is_empty());
        assert!(!library.spotify_given_up(&spot(1).id));
    }

    #[test]
    fn a_match_or_a_source_choice_stays_when_a_search_row_is_kept() {
        let (library, _) = memory();
        let kept_match = Match {
            from: spot(1),
            to: tube(7),
            scores: MatchScores {
                artist: 90.0,
                title: 90.0,
                duration: 100.0,
                overall: 90.0,
            },
        };
        library.keep(&with(1, &[spot(1)])).unwrap();
        library.keep_match(&kept_match).unwrap();
        library.keep(&with(2, &[spot(2)])).unwrap();
        library.keep_spotify(Uuid::from_u128(2)).unwrap();

        offer(&library, &[(spot(1), tube(1)), (spot(2), tube(2))]);
        library.keep(&with(1, &[tube(1), spot(1)])).unwrap();
        library
            .keep(&with(2, &[tube(2), cloud(2), spot(2)]))
            .unwrap();

        assert_eq!(library.match_for(&spot(1)).unwrap(), Some(kept_match));
        assert_eq!(matched_to(&library, &spot(2)), Some(spot(2)));
        assert_eq!(refs(&library, 2), [spot(2)]);
    }

    #[test]
    fn a_spotify_ref_held_by_another_track_is_given_no_match() {
        let (library, _) = memory();
        library.keep(&with(1, &[spot(1)])).unwrap();
        library.like(&with(2, &[tube(2)])).unwrap();
        offer(&library, &[(spot(1), tube(2))]);

        library.keep(&with(2, &[tube(2), spot(1)])).unwrap();

        assert_eq!(refs(&library, 1), [spot(1)]);
        assert_eq!(refs(&library, 2), [tube(2)]);
        assert_eq!(matched_to(&library, &spot(1)), None);
    }

    #[test]
    fn a_match_is_made_of_what_the_search_measured_or_not_at_all() {
        let (library, _) = memory();
        // Offered for another stream, or not at all: matching has its turn.
        offer(&library, &[(spot(1), tube(7))]);
        library.keep(&with(1, &[tube(1), spot(1)])).unwrap();
        library.keep(&with(2, &[tube(2), spot(2)])).unwrap();
        assert_eq!(matched_to(&library, &spot(1)), None);
        assert_eq!(matched_to(&library, &spot(2)), None);

        offer(&library, &[(spot(3), tube(3))]);
        library.keep(&with(3, &[tube(3), spot(3)])).unwrap();

        let kept = library.match_for(&spot(3)).unwrap().unwrap();
        assert_eq!((kept.to, kept.scores), (tube(3), scores(0.0)));
    }

    #[test]
    fn a_choice_made_later_wins_over_the_streams_a_search_row_brought() {
        let (library, _) = memory();
        let merged = with(1, &[tube(1), cloud(1), spot(1)]);
        offer(&library, &[(spot(1), tube(1))]);
        library.keep(&merged).unwrap();
        let id = Uuid::from_u128(1);

        library.correct_match(id, &with(7, &[tube(7)])).unwrap();
        // The video picked, not the one the row came with.
        assert_eq!(refs(&library, 1), [cloud(1), spot(1), tube(7)]);

        library.keep_spotify(id).unwrap();
        assert_eq!(refs(&library, 1), [spot(1)]);
        // Nothing left the Track: the Search still finds it by them.
        let owners = library.owners(&[tube(1), cloud(1)]).unwrap();
        assert!(owners.values().all(|owner| owner.track == id));
        assert_eq!(owners.len(), 2);
    }

    #[test]
    fn a_search_row_has_a_choice_if_the_track_it_would_be_kept_as_has_one() {
        let (library, _) = memory();
        let row = with(1, &[tube(1), spot(2)]);
        assert!(!library.has_choice(&row).unwrap());
        library.keep(&with(2, &[spot(2)])).unwrap();
        // Waiting for matching is no choice.
        assert!(!library.has_choice(&row).unwrap());

        library.keep_spotify(Uuid::from_u128(2)).unwrap();

        assert!(library.has_choice(&row).unwrap());
        // Kept elsewhere, by the id it shows, it has none.
        library.keep(&with(1, &[tube(1)])).unwrap();
        assert!(!library.has_choice(&row).unwrap());
    }
}
