//! The artists of the songs the user keeps: liked, in a playlist or imported.

use serde::Serialize;
use uuid::Uuid;

use super::{Library, LibraryError, tracks};
use crate::catalog::SourceKind;

/// An artist as the library panel lists them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryArtist {
    pub name: String,
    /// How many of the songs kept are theirs.
    pub track_count: usize,
    /// The song whose picture stands for the artist, if one has a picture.
    pub cover_track: Option<Uuid>,
    /// The services those songs are known on.
    pub sources: Vec<SourceKind>,
}

/// A song kept more than one way is one row of `kept`, as `UNION` drops repeats.
const ARTISTS: &str = "WITH kept(id) AS (
        SELECT track_id FROM likes
        UNION SELECT track_id FROM playlist_entries
        UNION SELECT track_id FROM spotify_likes
        UNION SELECT track_id FROM soundcloud_likes
        UNION SELECT track_id FROM youtube_likes
     )
     SELECT a.value, COUNT(DISTINCT t.id),
            MAX(CASE WHEN t.artwork_url IS NOT NULL THEN t.id END),
            GROUP_CONCAT(DISTINCT s.kind)
     FROM kept
     JOIN tracks t ON t.id = kept.id
     JOIN json_each(t.artists) a
     LEFT JOIN track_sources s ON s.track_id = t.id
     WHERE a.value <> ''
     GROUP BY a.value";

fn artist_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<LibraryArtist> {
    let kinds = row.get::<_, Option<String>>(3)?.unwrap_or_default();
    let mut kinds: Vec<&str> = kinds.split(',').collect();
    kinds.sort_unstable();
    Ok(LibraryArtist {
        name: row.get(0)?,
        track_count: usize::try_from(row.get::<_, i64>(1)?).unwrap_or(0),
        cover_track: row
            .get::<_, Option<String>>(2)?
            .and_then(|id| Uuid::parse_str(&id).ok()),
        sources: kinds.into_iter().filter_map(tracks::kind_of).collect(),
    })
}

impl Library {
    /// Every artist of a kept song, by name without regard to case.
    pub fn artists(&self) -> Result<Vec<LibraryArtist>, LibraryError> {
        let conn = self.conn();
        let mut ask = conn.prepare(ARTISTS)?;
        let mut all: Vec<LibraryArtist> =
            ask.query_map([], artist_of)?.collect::<Result<_, _>>()?;
        all.sort_by_cached_key(|artist| (artist.name.to_lowercase(), artist.name.clone()));
        Ok(all)
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use crate::catalog::{SourceKind, SourceRef, Track};
    use crate::library::testing::{memory, song};

    fn by(n: u128, artists: &[&str]) -> Track {
        Track {
            artists: artists.iter().map(|name| (*name).to_owned()).collect(),
            ..song(n)
        }
    }

    #[test]
    fn an_empty_library_has_no_artists() {
        let (library, _) = memory();

        assert!(library.artists().unwrap().is_empty());
    }

    #[test]
    fn artists_of_kept_songs_are_listed_by_name_with_each_song_counted_once() {
        let (library, _) = memory();
        let liked = by(1, &["zed", "Ada"]);
        library.like(&liked).unwrap();
        let playlist = library.create_playlist("Mine").unwrap();
        library.add_to_playlist(&playlist.id, &liked).unwrap();
        library
            .add_to_playlist(&playlist.id, &by(2, &["Ada"]))
            .unwrap();

        let found: Vec<_> = library
            .artists()
            .unwrap()
            .into_iter()
            .map(|artist| (artist.name, artist.track_count))
            .collect();

        assert_eq!(found, [("Ada".to_owned(), 2), ("zed".to_owned(), 1)]);
    }

    #[test]
    fn a_song_only_played_does_not_make_its_artist_part_of_the_library() {
        let (library, _) = memory();
        let track = by(1, &["Passing"]);
        library.like(&track).unwrap();
        library.unlike(track.id).unwrap();

        assert!(library.artists().unwrap().is_empty());
    }

    #[test]
    fn an_artist_carries_a_cover_and_the_services_of_their_songs() {
        let (library, _) = memory();
        library.like(&by(1, &["Ada"])).unwrap();
        let pictured = Track {
            artwork_url: Some("https://example.invalid/a.jpg".to_owned()),
            sources: vec![SourceRef {
                kind: SourceKind::SoundCloud,
                id: "2".to_owned(),
            }],
            ..by(2, &["Ada"])
        };
        library.like(&pictured).unwrap();

        let artists = library.artists().unwrap();

        assert_eq!(artists.len(), 1);
        assert_eq!(artists[0].cover_track, Some(Uuid::from_u128(2)));
        assert_eq!(
            artists[0].sources,
            [SourceKind::SoundCloud, SourceKind::YouTube]
        );
    }
}
