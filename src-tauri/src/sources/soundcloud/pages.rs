//! The replies an import reads: pages of likes and of playlists, the songs of
//! one playlist, and songs asked for by id. Nothing here was verified live
//! beyond the likes path, so a reply of another shape is refused as a whole.

use std::collections::HashSet;

use reqwest::Url;
use serde_json::Value;

use super::{search, web};
use crate::library::{SoundcloudPlaylist, SoundcloudSong};

const UNNAMED: &str = "Untitled playlist";
/// Longer than any real playlist name.
const MAX_NAME_CHARS: usize = 200;

#[derive(Debug, PartialEq)]
pub struct LikesPage {
    pub songs: Vec<SoundcloudSong>,
    /// The address of the next page, safe to send.
    pub next: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct ListPage {
    pub playlists: Vec<SoundcloudPlaylist>,
    pub next: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct Contents {
    /// Every song of the playlist by SoundCloud id, in order.
    pub ids: Vec<String>,
    /// Those the reply described in full.
    pub songs: Vec<SoundcloudSong>,
}

/// What came of asking for songs by id.
#[derive(Debug, PartialEq)]
pub struct AskedSongs {
    pub songs: Vec<SoundcloudSong>,
    /// The ids asked for that the reply does not name: SoundCloud no longer
    /// gives those songs.
    pub gone: Vec<String>,
}

/// A page of the likes of `user`.
pub fn likes(body: &str, user: u64) -> Option<LikesPage> {
    let (items, next) = page(body, &web::likes_path(user))?;
    let tracks: Vec<&Value> = items.iter().filter_map(|item| item.get("track")).collect();
    if tracks.is_empty() && !items.is_empty() {
        return None;
    }
    Some(LikesPage {
        songs: tracks
            .into_iter()
            .filter_map(|track| search::imported(track.clone()))
            .collect(),
        next,
    })
}

/// A page of the playlists of `user`.
pub fn playlists(body: &str, user: u64) -> Option<ListPage> {
    let (items, next) = page(body, &web::playlists_path(user))?;
    Some(ListPage {
        playlists: items.iter().map(playlist).collect::<Option<_>>()?,
        next,
    })
}

fn playlist(item: &Value) -> Option<SoundcloudPlaylist> {
    if item["kind"] != "playlist" {
        return None;
    }
    let name = item["title"].as_str().map(str::trim).unwrap_or_default();
    let name = if name.is_empty() { UNNAMED } else { name };
    Some(SoundcloudPlaylist {
        soundcloud_id: item["id"].as_u64()?.to_string(),
        name: name.chars().take(MAX_NAME_CHARS).collect(),
        cover_url: item["artwork_url"].as_str().and_then(search::picture),
        marker: marker(item),
    })
}

/// How many songs the listed playlist has, and when it was last changed.
fn marker(item: &Value) -> Option<String> {
    let count = item["track_count"].as_u64()?;
    let modified = item["last_modified"].as_str().unwrap_or_default();
    Some(format!("{count} {modified}"))
}

/// The songs of the playlist `id`.
pub fn contents(body: &str, id: u64) -> Option<Contents> {
    // The serde error is dropped on purpose, here and below: it can quote the
    // body.
    let reply: Value = serde_json::from_str(body).ok()?;
    if reply["kind"] != "playlist" || reply["id"].as_u64() != Some(id) {
        return None;
    }
    let items = reply["tracks"].as_array()?;
    Some(Contents {
        ids: items
            .iter()
            .map(|item| item["id"].as_u64().map(|id| id.to_string()))
            .collect::<Option<_>>()?,
        songs: items
            .iter()
            .filter_map(|item| search::imported(item.clone()))
            .collect(),
    })
}

/// Whether a reply for songs by id is an empty list.
pub fn names_nothing(body: &str) -> bool {
    serde_json::from_str::<Vec<Value>>(body).is_ok_and(|items| items.is_empty())
}

/// Songs asked for by id. One that is gone is simply not in the reply. An empty
/// reply says that only of a song asked for alone: of several it is refused, as
/// is a reply that names no song.
pub fn songs(body: &str, asked: &[String]) -> Option<AskedSongs> {
    let items: Vec<Value> = serde_json::from_str(body).ok()?;
    let alone_and_gone = items.is_empty() && asked.len() <= 1;
    let named: HashSet<String> = items
        .iter()
        .filter_map(|item| item["id"].as_u64().map(|id| id.to_string()))
        .collect();
    let songs: Vec<_> = items.into_iter().filter_map(search::imported).collect();
    let gone = asked.iter().filter(|id| !named.contains(*id));
    let gone = gone.cloned().collect();
    (alone_and_gone || !named.is_empty()).then_some(AskedSongs { songs, gone })
}

/// The items of one page and where the next one is.
fn page(body: &str, path: &str) -> Option<(Vec<Value>, Option<String>)> {
    let mut reply: Value = serde_json::from_str(body).ok()?;
    let next = match &reply["next_href"] {
        Value::Null => None,
        Value::String(address) => Some(next_address(address, path)?),
        _ => return None,
    };
    match reply.get_mut("collection")?.take() {
        Value::Array(items) => Some((items, next)),
        _ => None,
    }
}

/// The token goes with a next page's request, so its address must be the web
/// API's for the same list. The `client_id` is not kept: the request adds the
/// current one.
pub(super) fn next_address(address: &str, path: &str) -> Option<String> {
    let mut url = Url::parse(address).ok()?;
    let same = url.scheme() == "https"
        && url.host_str() == Some("api-v2.soundcloud.com")
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == path;
    if !same {
        return None;
    }
    let kept: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(name, _)| !matches!(name.as_ref(), "client_id" | "oauth_token"))
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect();
    url.set_fragment(None);
    url.set_query(None);
    if !kept.is_empty() {
        url.query_pairs_mut().extend_pairs(kept);
    }
    Some(url.into())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::sources::soundcloud::search::fake::track;

    const NEXT: &str = "https://api-v2.soundcloud.com/users/42/track_likes?offset=abc&limit=50";

    #[test]
    fn a_page_of_likes_gives_its_songs_in_order_and_the_next_address() {
        let body = json!({
            "collection": [{"track": track(2, "Two")}, {"track": track(1, "One")}],
            "next_href": format!("{NEXT}&client_id=OLD")
        });

        let page = likes(&body.to_string(), 42).expect("a page");

        let titles: Vec<_> = page.songs.iter().map(|s| s.track.title.as_str()).collect();
        assert_eq!(titles, ["Two", "One"]);
        assert_eq!(page.next.as_deref(), Some(NEXT));
    }

    #[test]
    fn a_next_address_elsewhere_refuses_the_page() {
        for next in [
            json!("https://evil.test/users/42/track_likes"),
            json!("http://api-v2.soundcloud.com/users/42/track_likes"),
            json!("https://api-v2.soundcloud.com:8443/users/42/track_likes"),
            json!("https://u@api-v2.soundcloud.com/users/42/track_likes"),
            json!("https://api-v2.soundcloud.com/users/43/track_likes"),
            json!("https://api-v2.soundcloud.com/me"),
            json!(7),
        ] {
            let body = json!({"collection": [], "next_href": next});

            assert_eq!(likes(&body.to_string(), 42), None, "{body}");
        }
    }

    #[test]
    fn a_reply_of_another_shape_is_refused() {
        for body in ["", "[]", "{}", r#"{"collection": [{"playlist": {}}]}"#] {
            assert_eq!(likes(body, 42), None, "{body}");
        }
        for body in ["{}", r#"{"collection": [{"kind": "user", "id": 1}]}"#] {
            assert_eq!(playlists(body, 42), None, "{body}");
        }
        for body in [
            "{}",
            r#"{"kind": "playlist", "id": 8, "tracks": []}"#,
            r#"{"kind": "playlist", "id": 9}"#,
            r#"{"kind": "playlist", "id": 9, "tracks": [{}]}"#,
        ] {
            assert_eq!(contents(body, 9), None, "{body}");
        }
        for body in ["{}", "[{}]"] {
            assert_eq!(songs(body, &[]), None, "{body}");
        }
    }

    #[test]
    fn an_asked_song_the_reply_does_not_name_is_gone() {
        let asked = ["1", "2", "3"].map(str::to_owned);
        let body = json!([track(1, "One"), {"id": 3, "kind": "track"}]);

        let found = songs(&body.to_string(), &asked).expect("songs");

        assert_eq!(found.songs.len(), 1);
        assert_eq!(found.gone, ["2"]);
    }

    #[test]
    fn an_empty_reply_says_gone_only_of_a_song_asked_for_alone() {
        let asked = ["1", "2"].map(str::to_owned);

        assert_eq!(songs("[]", &asked), None);
        assert_eq!(songs("[]", &asked[..1]).expect("songs").gone, ["1"]);
    }

    #[test]
    fn a_reply_that_only_names_songs_is_taken() {
        let asked = ["1", "2"].map(str::to_owned);

        let found = songs(r#"[{"id": 1, "kind": "track"}]"#, &asked).expect("songs");

        assert!(found.songs.is_empty());
        assert_eq!(found.gone, ["2"]);
    }

    #[test]
    fn a_playlist_names_every_song_and_describes_some() {
        let body = json!({"kind": "playlist", "id": 9, "tracks": [
            track(1, "One"), {"id": 2, "kind": "track"}
        ]});

        let found = contents(&body.to_string(), 9).expect("contents");

        assert_eq!(found.ids, ["1", "2"]);
        assert_eq!(found.songs.len(), 1);
    }

    #[test]
    fn a_listed_playlist_has_a_name_and_a_cover_from_a_known_host() {
        let body = json!({"collection": [
            {"kind": "playlist", "id": 9, "title": " Night ",
             "artwork_url": "https://i1.sndcdn.com/artworks-fake-large.jpg"},
            {"kind": "playlist", "id": 10, "title": "", "artwork_url": "https://evil.test/a.jpg"}
        ]});

        let found = playlists(&body.to_string(), 42).expect("a page").playlists;

        assert_eq!(found[0].name, "Night");
        assert_eq!(
            found[0].cover_url.as_deref(),
            Some("https://i1.sndcdn.com/artworks-fake-t500x500.jpg")
        );
        assert_eq!(
            (found[1].name.as_str(), found[1].cover_url.clone()),
            (UNNAMED, None)
        );
    }
}
