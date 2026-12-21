//! A song search: what the reply of the web client's track search says, as
//! Tracks. Songs only.

use std::collections::HashSet;

use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use crate::art::allowed_address;
use crate::catalog::{Playability, Results, SourceKind, SourceRef, Track, Unplayable};
use crate::library::SoundcloudSong;

/// The stream forms Lumen can hand to the player. The others are encrypted.
pub(super) const PLAIN_PROTOCOLS: [&str; 2] = ["progressive", "hls"];
/// The size SoundCloud names in a picture's address, which is 100 px wide, and
/// the one asked for instead: 500 px.
const SMALL_ART: &str = "-large.";
const LARGE_ART: &str = "-t500x500.";

/// One item of a search reply. Anything it lacks makes it no song, or an
/// unplayable one; no field fails the whole reply.
#[derive(Deserialize)]
struct Item {
    kind: String,
    id: u64,
    title: String,
    user: User,
    duration: Option<u32>,
    /// A preview's `duration` is the preview's; this is the song's.
    full_duration: Option<u32>,
    artwork_url: Option<String>,
    publisher_metadata: Option<Publisher>,
    policy: Option<String>,
    streamable: Option<bool>,
    media: Option<Media>,
}

#[derive(Deserialize)]
struct User {
    username: String,
    avatar_url: Option<String>,
}

#[derive(Deserialize)]
struct Publisher {
    artist: Option<String>,
    album_title: Option<String>,
    isrc: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct Media {
    #[serde(default)]
    pub transcodings: Vec<Transcoding>,
}

#[derive(Deserialize)]
pub(super) struct Transcoding {
    /// Where the web client asks for its address.
    pub url: Option<String>,
    #[serde(default)]
    pub snipped: bool,
    pub format: Format,
}

#[derive(Deserialize)]
pub(super) struct Format {
    pub protocol: String,
}

impl Transcoding {
    /// A whole stream that is not encrypted (DRM).
    pub fn plain(&self) -> bool {
        !self.snipped && PLAIN_PROTOCOLS.contains(&self.format.protocol.as_str())
    }
}

/// Whether the song can be played: not blocked, not cut to a preview, and with
/// a whole stream that is not encrypted (DRM).
pub(super) fn playability(
    policy: Option<&str>,
    streamable: Option<bool>,
    media: Option<&Media>,
) -> Playability {
    let no = Playability::No;
    match policy {
        Some("BLOCK") => return no(Unplayable::Blocked),
        Some("SNIP") => return no(Unplayable::Preview),
        _ => {}
    }
    if streamable == Some(false) {
        return no(Unplayable::Refused);
    }
    let forms = media.map_or(&[][..], |media| &media.transcodings);
    if forms.is_empty() {
        Playability::Unsaid
    } else if forms.iter().any(Transcoding::plain) {
        Playability::Whole
    } else if forms.iter().any(|form| form.snipped) {
        no(Unplayable::Preview)
    } else {
        no(Unplayable::Refused)
    }
}

impl Item {
    fn playability(&self) -> Playability {
        playability(self.policy.as_deref(), self.streamable, self.media.as_ref())
    }

    /// The song as a Track, if it has a title and an artist.
    fn track(self) -> Option<Track> {
        let publisher = self.publisher_metadata;
        let (artist, album, isrc) = match publisher {
            Some(p) => (said(p.artist), said(p.album_title), said(p.isrc)),
            None => (None, None, None),
        };
        let title = said(Some(self.title))?;
        let artist = artist.or_else(|| said(Some(self.user.username)))?;
        let artwork_url = [self.artwork_url, self.user.avatar_url]
            .into_iter()
            .flatten()
            .find_map(|address| picture(&address));
        let id = self.id.to_string();
        Some(Track {
            id: Uuid::new_v5(&Uuid::NAMESPACE_URL, format!("soundcloud:{id}").as_bytes()),
            title,
            artists: vec![artist],
            album,
            duration_ms: self.full_duration.or(self.duration).unwrap_or(0),
            artwork_url,
            isrc,
            sources: vec![SourceRef {
                kind: SourceKind::SoundCloud,
                id,
            }],
        })
    }
}

/// A text that says something.
fn said(text: Option<String>) -> Option<String> {
    text.filter(|text| !text.trim().is_empty())
}

/// The larger form of a picture's address, if artwork may be fetched from it.
pub(super) fn picture(address: &str) -> Option<String> {
    let larger = address.replace(SMALL_ART, LARGE_ART);
    allowed_address(&larger).map(|_| larger)
}

/// One song as the web API describes it in full, for an import. `None` for
/// anything else.
pub(super) fn imported(item: Value) -> Option<SoundcloudSong> {
    let item: Item = serde_json::from_value(item).ok()?;
    if item.kind != "track" {
        return None;
    }
    let playability = item.playability();
    let track = item.track()?;
    Some(SoundcloudSong { track, playability })
}

/// The songs of a reply, at most `limit`. `None` when it is not a search reply.
pub fn parse(body: &str, limit: usize) -> Option<Results> {
    #[derive(Deserialize)]
    struct Reply {
        collection: Vec<Value>,
    }
    // The serde error is dropped on purpose: it can quote the body.
    let reply: Reply = serde_json::from_str(body).ok()?;
    let mut found = Results::default();
    let items = reply
        .collection
        .into_iter()
        .filter_map(|item| serde_json::from_value::<Item>(item).ok())
        .filter(|item| item.kind == "track");
    for item in items {
        if found.songs.len() == limit {
            break;
        }
        // A result that names no stream has none to play.
        let playable = item.playability() == Playability::Whole;
        let Some(track) = item.track() else {
            continue;
        };
        if !playable {
            found.unplayable.push(track.id);
        }
        found.songs.push(track);
    }
    Some(found)
}

/// The songs of a related songs reply that can be played, in its order, each
/// once. `None` when it is not such a reply.
pub fn related(body: &str, limit: usize) -> Option<Vec<Track>> {
    // The reply is shaped as a search's.
    let Results {
        mut songs,
        unplayable,
        ..
    } = parse(body, limit)?;
    let mut seen = HashSet::new();
    songs.retain(|song| !unplayable.contains(&song.id) && seen.insert(song.id));
    Some(songs)
}

/// Search replies as the web API shapes them, for the tests.
#[cfg(any(test, feature = "test-support"))]
pub mod fake {
    use serde_json::{Value, json};

    /// A song anyone may play, three minutes and twenty seconds long.
    pub fn track(id: u64, title: &str) -> Value {
        json!({
            "kind": "track",
            "id": id,
            "title": title,
            "duration": 200_000,
            "full_duration": 200_000,
            "artwork_url": format!("https://i1.sndcdn.com/artworks-fake{id}-large.jpg"),
            "policy": "ALLOW",
            "streamable": true,
            "user": {"username": "Ada Brook", "avatar_url": "https://i1.sndcdn.com/avatars-fake-large.jpg"},
            "publisher_metadata": null,
            "media": {"transcodings": [
                transcoding("hls", false),
                transcoding("progressive", false),
            ]}
        })
    }

    pub fn transcoding(protocol: &str, snipped: bool) -> Value {
        json!({"snipped": snipped, "format": {"protocol": protocol, "mime_type": "audio/mpeg"}})
    }

    pub fn reply(tracks: Vec<Value>) -> String {
        json!({"collection": tracks, "next_href": null, "total_results": 1}).to_string()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use uuid::Uuid;

    use super::fake::{reply, track, transcoding};
    use super::*;
    use crate::catalog::{Playability, SourceKind, SourceRef, Track, Unplayable};

    fn songs(tracks: Vec<Value>) -> Vec<Track> {
        parse(&reply(tracks), 50).expect("a search reply").songs
    }

    #[test]
    fn a_result_is_a_track_with_a_soundcloud_ref() {
        let found = songs(vec![track(42, "Paper Lanterns")]);

        assert_eq!(
            found,
            [Track {
                id: Uuid::new_v5(&Uuid::NAMESPACE_URL, b"soundcloud:42"),
                title: "Paper Lanterns".to_owned(),
                artists: vec!["Ada Brook".to_owned()],
                album: None,
                duration_ms: 200_000,
                artwork_url: Some("https://i1.sndcdn.com/artworks-fake42-t500x500.jpg".to_owned()),
                isrc: None,
                sources: vec![SourceRef {
                    kind: SourceKind::SoundCloud,
                    id: "42".to_owned(),
                }],
            }]
        );
    }

    #[test]
    fn the_publisher_names_the_artist_album_and_isrc() {
        let mut release = track(1, "Release");
        release["publisher_metadata"] = json!({
            "artist": "Juno Park", "album_title": "Low Tide", "isrc": "XXFAKE000001"
        });
        let mut blank = track(2, "Blank");
        blank["publisher_metadata"] = json!({"artist": " ", "album_title": "", "isrc": ""});

        let found = songs(vec![release, blank]);

        assert_eq!(found[0].artists, ["Juno Park"]);
        assert_eq!(found[0].album.as_deref(), Some("Low Tide"));
        assert_eq!(found[0].isrc.as_deref(), Some("XXFAKE000001"));
        assert_eq!(found[1].artists, ["Ada Brook"]);
        assert_eq!(
            (found[1].album.as_deref(), found[1].isrc.as_deref()),
            (None, None)
        );
    }

    #[test]
    fn a_song_without_a_cover_shows_the_uploaders_and_only_from_a_known_host() {
        let mut bare = track(1, "Bare");
        bare["artwork_url"] = Value::Null;
        let mut elsewhere = track(2, "Elsewhere");
        elsewhere["artwork_url"] = json!("https://evil.example/a-large.jpg");
        elsewhere["user"]["avatar_url"] = json!("http://i1.sndcdn.com/avatars-fake-large.jpg");

        let found = songs(vec![bare, elsewhere]);

        assert_eq!(
            found[0].artwork_url.as_deref(),
            Some("https://i1.sndcdn.com/avatars-fake-t500x500.jpg")
        );
        assert_eq!(found[1].artwork_url, None);
    }

    #[test]
    fn drm_only_blocked_and_preview_only_songs_are_marked_unplayable() {
        let changed = |id, key: &str, value: Value| {
            let mut changed = track(id, key);
            changed[key] = value;
            changed
        };
        let media = |list: Vec<Value>| json!({ "transcodings": list });
        let found = parse(
            &reply(vec![
                track(1, "Fine"),
                changed(2, "policy", json!("MONETIZE")),
                changed(3, "policy", json!("BLOCK")),
                changed(4, "policy", json!("SNIP")),
                changed(5, "streamable", json!(false)),
                changed(
                    6,
                    "media",
                    media(vec![
                        transcoding("ctr-encrypted-hls", false),
                        transcoding("cbc-encrypted-hls", false),
                    ]),
                ),
                changed(7, "media", media(vec![transcoding("progressive", true)])),
                changed(8, "media", media(vec![])),
                changed(9, "media", Value::Null),
                changed(
                    10,
                    "media",
                    media(vec![
                        transcoding("ctr-encrypted-hls", false),
                        transcoding("hls", false),
                    ]),
                ),
            ]),
            50,
        )
        .unwrap();

        assert_eq!(found.songs.len(), 10);
        let marked: Vec<&str> = found
            .songs
            .iter()
            .filter(|song| found.unplayable.contains(&song.id))
            .map(|song| song.sources[0].id.as_str())
            .collect();
        assert_eq!(marked, ["3", "4", "5", "6", "7", "8", "9"]);
    }

    #[test]
    fn an_imported_song_says_whether_and_why_it_cannot_be_played() {
        use Playability::{Unsaid, Whole};
        let no = Playability::No;
        let changed = |key: &str, value: Value| {
            let mut changed = track(1, "Song");
            changed[key] = value;
            changed
        };
        let forms = |list: Vec<Value>| changed("media", json!({ "transcodings": list }));

        for (item, expected) in [
            (track(1, "Fine"), Whole),
            (changed("policy", json!("MONETIZE")), Whole),
            (changed("policy", json!("BLOCK")), no(Unplayable::Blocked)),
            (changed("policy", json!("SNIP")), no(Unplayable::Preview)),
            (changed("streamable", json!(false)), no(Unplayable::Refused)),
            (
                forms(vec![
                    transcoding("ctr-encrypted-hls", false),
                    transcoding("cbc-encrypted-hls", false),
                ]),
                no(Unplayable::Refused),
            ),
            (
                forms(vec![transcoding("progressive", true)]),
                no(Unplayable::Preview),
            ),
            // A reply that names no streams does not say there are none.
            (forms(vec![]), Unsaid),
            (changed("media", Value::Null), Unsaid),
        ] {
            let read = imported(item.clone()).expect("a song");

            assert_eq!(read.playability, expected, "{item}");
        }
    }

    #[test]
    fn a_preview_still_shows_the_length_of_the_whole_song() {
        let mut preview = track(1, "Preview");
        preview["duration"] = json!(30_000);

        assert_eq!(songs(vec![preview])[0].duration_ms, 200_000);
    }

    #[test]
    fn only_complete_songs_are_taken() {
        let mut user = track(1, "A user");
        user["kind"] = json!("user");
        let mut untitled = track(2, " ");
        untitled["title"] = json!(" ");
        let mut nameless = track(3, "Nameless");
        nameless["user"] = Value::Null;
        let items = vec![
            user,
            untitled,
            nameless,
            json!({}),
            json!(7),
            track(4, "Kept"),
        ];

        let found = songs(items);

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "Kept");
    }

    #[test]
    fn at_most_the_limit() {
        let tracks = (1..=5).map(|id| track(id, "Song")).collect();

        assert_eq!(parse(&reply(tracks), 2).unwrap().songs.len(), 2);
    }

    #[test]
    fn a_reply_without_a_collection_is_not_a_search_reply() {
        assert_eq!(parse(&reply(vec![]), 50), Some(Results::default()));
        for other in ["", "[]", "{}", "<html></html>", r#"{"collection": 7}"#] {
            assert_eq!(parse(other, 50), None, "{other}");
        }
    }
}
