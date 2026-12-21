//! One page of liked songs from the web player's Pathfinder query.

use serde_json::Value;
use uuid::Uuid;

use crate::catalog::{SourceKind, SourceRef, Track};

/// The cover size asked of the art cache's largest picture.
const COVER_WIDTH: u64 = 300;

#[derive(Debug, PartialEq)]
pub struct LikedPage {
    /// Size of the whole liked songs list, as Spotify reports it.
    pub total: Option<usize>,
    /// Items on this page, readable or not.
    pub returned: usize,
    /// The readable songs, each with its place on this page.
    pub songs: Vec<(usize, Track)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PageError {
    Unreadable,
    /// Spotify no longer knows the persisted query.
    QueryRotated,
}

fn names_rotation(reply: &Value) -> bool {
    reply["errors"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|error| error["message"] == "PersistedQueryNotFound")
}

/// Whether a reply's body says Spotify no longer knows the persisted query,
/// whatever status it came with.
pub(super) fn query_rotated(body: &str) -> bool {
    serde_json::from_str::<Value>(body).is_ok_and(|reply| names_rotation(&reply))
}

/// A Pathfinder reply, unless it reports errors.
pub(super) fn reply(body: &str) -> Result<Value, PageError> {
    let reply: Value = serde_json::from_str(body).map_err(|_| PageError::Unreadable)?;
    if reply["errors"].as_array().is_some_and(|e| !e.is_empty()) {
        // Server messages can echo the request, so only their kind is kept.
        return Err(if names_rotation(&reply) {
            PageError::QueryRotated
        } else {
            PageError::Unreadable
        });
    }
    Ok(reply)
}

pub fn parse(body: &str) -> Result<LikedPage, PageError> {
    let reply = reply(body)?;
    let tracks = &reply["data"]["me"]["library"]["tracks"];
    let items = tracks["items"].as_array().ok_or(PageError::Unreadable)?;
    Ok(LikedPage {
        total: tracks["totalCount"]
            .as_u64()
            .and_then(|total| usize::try_from(total).ok()),
        returned: items.len(),
        songs: items
            .iter()
            .enumerate()
            .filter_map(|(place, item)| Some((place, song(&item["track"])?)))
            .collect(),
    })
}

/// One item's track, if it is a song with a Spotify id, a name and a length. A
/// removed or local item is not.
fn song(track: &Value) -> Option<Track> {
    let data = &track["data"];
    if data["__typename"] != "Track" {
        return None;
    }
    let uri = [&track["_uri"], &track["uri"], &data["uri"]]
        .into_iter()
        .find_map(Value::as_str)?;
    read_track(uri, data, &data["duration"])
}

/// The Track of a song's data, whose length each query puts under its own name.
pub(super) fn read_track(uri: &str, data: &Value, duration: &Value) -> Option<Track> {
    let id = uri
        .strip_prefix("spotify:track:")
        // It goes into an address when its ISRC is looked up.
        .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()))?;
    let album = &data["albumOfTrack"];
    Some(Track {
        id: Uuid::new_v5(&Uuid::NAMESPACE_URL, uri.as_bytes()),
        title: data["name"].as_str()?.to_owned(),
        artists: data["artists"]["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|artist| artist["profile"]["name"].as_str().map(str::to_owned))
            .collect(),
        album: album["name"].as_str().map(str::to_owned),
        duration_ms: u32::try_from(duration["totalMilliseconds"].as_u64()?).ok()?,
        artwork_url: cover(&album["coverArt"]["sources"]),
        // Looked up later, when the song is matched.
        isrc: None,
        sources: vec![SourceRef {
            kind: SourceKind::Spotify,
            id: id.to_owned(),
        }],
    })
}

/// The smallest picture at least [`COVER_WIDTH`] wide, else the largest.
pub(super) fn cover(sources: &Value) -> Option<String> {
    sources
        .as_array()?
        .iter()
        .filter_map(|source| {
            Some((
                source["width"].as_u64().unwrap_or(0),
                source["url"].as_str()?,
            ))
        })
        .min_by_key(|&(width, _)| {
            let small = width < COVER_WIDTH;
            (small, if small { u64::MAX - width } else { width })
        })
        .map(|(_, url)| url.to_owned())
}

#[cfg(any(test, feature = "test-support"))]
pub mod fake {
    use serde_json::{Value, json};

    /// A base62 track id for song `n`.
    pub fn id(n: u32) -> String {
        format!("{n:022}")
    }

    pub fn item(n: u32) -> Value {
        json!({"track": {
            "_uri": format!("spotify:track:{}", id(n)),
            "data": {
                "__typename": "Track",
                "name": format!("Song {n}"),
                "artists": {"items": [{"profile": {"name": "Mira Sol"}}]},
                "duration": {"totalMilliseconds": 200_000},
                "albumOfTrack": {
                    "name": "Low Tide",
                    "coverArt": {"sources": [
                        {"url": "https://i.scdn.co/image/small", "width": 64},
                        {"url": "https://i.scdn.co/image/large", "width": 640},
                        {"url": "https://i.scdn.co/image/medium", "width": 300}
                    ]}
                }
            }
        }})
    }

    pub fn page(total: usize, items: Vec<Value>) -> String {
        json!({"data": {"me": {"library": {"tracks": {"totalCount": total, "items": items}}}}})
            .to_string()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::fake::*;
    use super::*;
    use crate::catalog::{SourceKind, SourceRef};
    use crate::sources::spotify::testing::QUERY_NOT_FOUND;

    #[test]
    fn reads_a_song_with_its_spotify_ref_album_and_cover() {
        let found = parse(&page(7, vec![item(1)])).unwrap();

        assert_eq!((found.total, found.returned), (Some(7), 1));
        let (place, track) = &found.songs[0];
        assert_eq!(*place, 0);
        assert_eq!(track.title, "Song 1");
        assert_eq!(track.artists, ["Mira Sol"]);
        assert_eq!(track.album.as_deref(), Some("Low Tide"));
        assert_eq!(track.duration_ms, 200_000);
        assert_eq!(
            track.artwork_url.as_deref(),
            Some("https://i.scdn.co/image/medium")
        );
        assert_eq!(track.isrc, None);
        assert_eq!(
            track.sources,
            [SourceRef {
                kind: SourceKind::Spotify,
                id: id(1),
            }]
        );
        // The same song has the same id every time it is read.
        let again = parse(&page(7, vec![item(1)])).unwrap();
        assert_eq!(again.songs[0].1.id, track.id);
    }

    #[test]
    fn items_that_are_no_readable_track_keep_their_place_and_are_left_out() {
        let removed = json!({"track": {"data": {"__typename": "NotFound"}}});
        let mut odd_id = item(2);
        odd_id["track"]["_uri"] = json!("spotify:track:../../x");

        let found = parse(&page(4, vec![removed, odd_id, item(3)])).unwrap();

        assert_eq!(found.returned, 3);
        let places: Vec<usize> = found.songs.iter().map(|(place, _)| *place).collect();
        assert_eq!(places, [2]);
    }

    #[test]
    fn a_rotated_query_and_an_unreadable_reply_are_told_apart() {
        assert_eq!(parse(QUERY_NOT_FOUND), Err(PageError::QueryRotated));
        assert!(query_rotated(QUERY_NOT_FOUND));
        assert!(!query_rotated(r#"{"errors":[{"message":"other"}]}"#));
        assert!(!query_rotated("PersistedQueryNotFound"));
        for body in ["<html>", "{}", r#"{"errors":[{"message":"other"}]}"#] {
            assert_eq!(parse(body), Err(PageError::Unreadable), "{body}");
        }
    }
}
