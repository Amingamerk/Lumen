//! Undo for the latest unlike, for as long as this run.

use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use super::likes::{LikeChange, count_likes};
use super::{Library, LibraryError};
use crate::sync::lock;

/// What an unlike took away, enough to put it back.
struct Unliked {
    /// What it is asked for under.
    number: u64,
    track_id: Uuid,
    liked_at: i64,
    /// Where it stood among likes of the same moment.
    row: i64,
}

/// The one unlike that can be undone: a newer one takes its place.
#[derive(Default)]
pub(super) struct Unlikes {
    last_number: u64,
    latest: Option<Unliked>,
}

impl Unlikes {
    /// Takes the like of `track_id` away, keeping what it was. The number to
    /// undo it by, or `None` when the song was not liked.
    pub(super) fn take_away(
        &mut self,
        conn: &Connection,
        track_id: Uuid,
    ) -> Result<Option<u64>, LibraryError> {
        let removed: Option<(i64, i64)> = conn
            .query_row(
                "DELETE FROM likes WHERE track_id = ?1 RETURNING liked_at, rowid",
                [track_id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((liked_at, row)) = removed else {
            return Ok(None);
        };
        self.last_number += 1;
        self.latest = Some(Unliked {
            number: self.last_number,
            track_id,
            liked_at,
            row,
        });
        Ok(Some(self.last_number))
    }
}

impl Library {
    /// Puts back the like the unlike `number` took away, with its date. Only
    /// the latest unlike can be undone, and only once; a song liked again since
    /// keeps its newer like. `None` when there was nothing left to undo.
    pub fn undo_unlike(&self, number: u64) -> Result<Option<LikeChange>, LibraryError> {
        let mut unlikes = lock(&self.unlikes);
        let Some(unliked) = unlikes.latest.as_ref().filter(|u| u.number == number) else {
            return Ok(None);
        };
        let track_id = unliked.track_id.to_string();
        let conn = self.conn();
        let known = conn
            .query_row(
                "SELECT 1 FROM tracks WHERE id = ?1",
                [&track_id],
                |_| Ok(()),
            )
            .optional()?;
        if known.is_none() {
            return Err(LibraryError::UndoNoSong);
        }
        // A like given since may have taken the old row.
        let added = conn.execute(
            "INSERT OR IGNORE INTO likes (rowid, track_id, liked_at)
             SELECT CASE WHEN EXISTS (SELECT 1 FROM likes WHERE rowid = ?1) THEN NULL ELSE ?1 END,
                    ?2, ?3",
            params![unliked.row, track_id, unliked.liked_at],
        )?;
        let change = LikeChange {
            track_id: unliked.track_id,
            liked: true,
            liked_count: count_likes(&conn)?,
            changed: added > 0,
            removal: None,
        };
        unlikes.latest = None;
        Ok(Some(change))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use uuid::Uuid;

    use crate::library::Library;
    use crate::library::testing::{START_MS, memory, song};

    /// A library with the songs 1, 2 and 3 liked a minute apart.
    fn three() -> Library {
        let (library, clock) = memory();
        for n in 1..=3 {
            library.like(&song(n)).unwrap();
            clock.advance(Duration::from_secs(60));
        }
        library
    }

    fn unliked(library: &Library, n: u128) -> u64 {
        library
            .unlike(song(n).id)
            .unwrap()
            .removal
            .expect("removed")
    }

    fn ids(songs: &[u128]) -> Vec<Uuid> {
        songs.iter().map(|&n| song(n).id).collect()
    }

    #[test]
    fn undo_puts_the_like_back_with_its_date() {
        let library = three();
        let removal = unliked(&library, 2);

        let change = library.undo_unlike(removal).unwrap().expect("undone");

        assert!(change.liked && change.changed);
        assert_eq!((change.track_id, change.liked_count), (song(2).id, 3));
        assert_eq!(library.liked_list().unwrap(), ids(&[3, 2, 1]));
        let slice = library.liked_slice(1, 1).unwrap();
        assert_eq!(slice.tracks[0].added_at, Some(START_MS + 60_000));
    }

    #[test]
    fn undo_keeps_the_place_among_likes_of_one_moment() {
        let (library, _) = memory();
        for n in 1..=3 {
            library.like(&song(n)).unwrap();
        }
        let removal = unliked(&library, 2);

        library.undo_unlike(removal).unwrap();

        assert_eq!(library.liked_list().unwrap(), ids(&[3, 2, 1]));
    }

    #[test]
    fn only_the_latest_of_many_unlikes_is_undone_and_only_once() {
        let library = three();
        let older = unliked(&library, 1);
        let newer = unliked(&library, 3);
        assert!(newer > older);
        // Nothing was liked, so there is nothing new to undo.
        assert_eq!(library.unlike(song(3).id).unwrap().removal, None);

        assert_eq!(library.undo_unlike(older).unwrap(), None);
        assert!(library.undo_unlike(newer).unwrap().is_some());
        assert_eq!(library.undo_unlike(newer).unwrap(), None);
        assert_eq!(library.liked_list().unwrap(), ids(&[3, 2]));
    }

    #[test]
    fn undo_leaves_a_like_given_again_as_it_is() {
        let library = three();
        let removal = unliked(&library, 1);
        library.like(&song(1)).unwrap();

        let change = library.undo_unlike(removal).unwrap();

        assert!(!change.is_some_and(|change| change.changed));
        assert_eq!(library.liked_list().unwrap(), ids(&[1, 3, 2]));
    }
}
