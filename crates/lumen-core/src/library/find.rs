//! Finding the songs of a list by what is typed into its filter box. SQLite's
//! `LIKE` and `lower()` ignore case for a to z only, so the comparing is done
//! here.

use rusqlite::{Connection, Params, Statement};
use uuid::Uuid;

use super::{LibraryError, tracks};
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
