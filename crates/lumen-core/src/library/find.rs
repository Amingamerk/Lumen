//! Finding the songs of a list by what is typed into its filter box. SQLite's
//! `LIKE` and `lower()` ignore case for a to z only, so the comparing is done
//! here.

use rusqlite::{Connection, Params, Statement};
use uuid::Uuid;

use super::{Library, LibraryError, tracks};
use crate::catalog::{FoundRow, FoundSlice, MAX_SLICE};

/// `text` as it is compared, added to `into`. One letter at a time, so a letter
/// reads the same wherever it stands.
fn fold(text: &str, into: &mut String) {
    into.extend(text.chars().flat_map(char::to_lowercase));
}

/// The songs of one list whose title, artists or album hold every word of
/// `text`, a slice of them. `songs` gives the whole list in its order, as
/// track id, title, artists, album and the date added.
pub(super) fn find(
    conn: &Connection,
    songs: &mut Statement<'_>,
    of: impl Params,
    text: &str,
    offset: usize,
    limit: usize,
) -> Result<FoundSlice, LibraryError> {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|word| {
            let mut folded = String::new();
            fold(word, &mut folded);
            folded
        })
        .collect();
    let limit = limit.min(MAX_SLICE);
    let mut total = 0;
    // Place in the list, id and date added of the hits asked for.
    let mut shown: Vec<(usize, Uuid, Option<i64>)> = Vec::new();
    // Filled anew for each song. A word has no space in it, so none reaches
    // across the line breaks between the fields.
    let mut held = String::new();
    let mut rows = songs.query(of)?;
    let mut position = 0;
    while let Some(row) = rows.next()? {
        held.clear();
        fold(row.get_ref(1)?.as_str().unwrap_or_default(), &mut held);
        let artists = row.get_ref(2)?.as_str().unwrap_or_default();
        for artist in serde_json::from_str::<Vec<String>>(artists).unwrap_or_default() {
            held.push('\n');
            fold(&artist, &mut held);
        }
        if let Some(album) = row.get_ref(3)?.as_str_or_null().unwrap_or_default() {
            held.push('\n');
            fold(album, &mut held);
        }
        if words.iter().all(|word| held.contains(word.as_str())) {
            if total >= offset && shown.len() < limit {
                let id: String = row.get(0)?;
                if let Ok(id) = Uuid::parse_str(&id) {
                    shown.push((position, id, row.get(4)?));
                }
            }
            total += 1;
        }
        position += 1;
    }
    let ids: Vec<Uuid> = shown.iter().map(|(_, id, _)| *id).collect();
    let tracks = tracks::find_rows(conn, &ids)?
        .into_iter()
        .zip(shown)
        .filter_map(|(found, (position, _, added_at))| {
            found.map(|mut row| {
                row.added_at = added_at.and_then(|at| u64::try_from(at).ok());
                FoundRow { position, row }
            })
        })
        .collect();
    Ok(FoundSlice {
        total,
        offset,
        tracks,
    })
}

impl Library {
    /// Up to `limit` from `offset` of the liked songs whose title, artist or
    /// album holds every word of `text`, whatever their case, the newest like
    /// first, each with its place among all liked songs.
    pub fn find_in_liked(
        &self,
        text: &str,
        offset: usize,
        limit: usize,
    ) -> Result<FoundSlice, LibraryError> {
        let conn = self.conn();
        let mut songs = conn.prepare_cached(
            "SELECT l.track_id, t.title, t.artists, t.album, l.liked_at
             FROM likes l JOIN tracks t ON t.id = l.track_id
             ORDER BY l.liked_at DESC, l.rowid DESC",
        )?;
        find(&conn, &mut songs, [], text, offset, limit)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crate::catalog::Track;
    use crate::library::Library;
    use crate::library::testing::{START_MS, library_at, memory, song};

    /// The places and titles of what `text` finds among the liked songs.
    fn found(library: &Library, text: &str) -> Vec<(usize, String)> {
        let slice = library.find_in_liked(text, 0, 50).unwrap();
        assert_eq!(slice.total, slice.tracks.len());
        slice
            .tracks
            .into_iter()
            .map(|found| (found.position, found.row.title))
            .collect()
    }

    #[test]
    fn a_liked_song_is_found_by_title_artist_or_album_at_its_place_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let (library, clock) = library_at(&dir.path().join("lumen.db"));
        let older = Track {
            title: "Blåbær".to_owned(),
            artists: vec!["Søren Åe".to_owned()],
            album: Some("Café Noir".to_owned()),
            ..song(1)
        };
        library.like(&older).unwrap();
        clock.advance(Duration::from_secs(1));
        library.like(&song(2)).unwrap();

        for text in ["BLÅ", "søren", "café noir"] {
            assert_eq!(found(&library, text), [(1, "Blåbær".to_owned())], "{text}");
        }
        assert_eq!(found(&library, "song"), [(0, "Song 2".to_owned())]);
        let slice = library.find_in_liked("blå", 0, 50).unwrap();
        assert_eq!(slice.tracks[0].row.added_at, Some(START_MS));
    }

    #[test]
    fn a_song_that_is_not_liked_is_not_found() {
        let (library, _) = memory();
        library.like(&song(1)).unwrap();
        library.like(&song(2)).unwrap();
        let list = library.create_playlist("Other").unwrap().id;
        library.add_to_playlist(&list, &song(3)).unwrap();

        library.unlike(song(1).id).unwrap();

        assert_eq!(found(&library, "song"), [(0, "Song 2".to_owned())]);
    }

    #[test]
    fn liked_songs_found_come_a_slice_at_a_time() {
        let (library, clock) = memory();
        for n in 1..=12 {
            library.like(&song(n)).unwrap();
            clock.advance(Duration::from_secs(1));
        }

        // Newest first: "Song 12", "Song 11", "Song 10" and "Song 1".
        let slice = library.find_in_liked("g 1", 1, 2).unwrap();

        assert_eq!((slice.total, slice.offset), (4, 1));
        let places: Vec<_> = slice.tracks.iter().map(|found| found.position).collect();
        assert_eq!(places, [1, 2]);
    }
}
