//! The replies of the playlist queries: the library's list of playlists, and a
//! page of one playlist's songs.

use serde_json::Value;

use super::page::{self, PageError};
use crate::art;
use crate::catalog::Track;
use crate::library::SpotifyPlaylist;

const UNNAMED: &str = "Untitled playlist";
/// The kinds of playlist item that are known to be no song Lumen can list. A
/// local file can also come as a track with a `spotify:local:` address.
const NO_SONG: &[&str] = &[
    "Chapter",
    "Episode",
    "LocalTrack",
    "NotFound",
    "RestrictedContent",
];

#[derive(Debug, PartialEq)]
pub struct ListPage {
    /// Size of the whole list, as Spotify reports it.
    pub total: Option<usize>,
    /// Items on this page, playlists or not.
    pub returned: usize,
    /// The playlists, each with its place on this page.
    pub playlists: Vec<(usize, SpotifyPlaylist)>,
}

#[derive(Debug, PartialEq)]
pub enum Contents {
    /// Spotify cannot show the playlist: it is gone, or of a kind Lumen does
    /// not know.
    Unavailable,
    Page {
        total: usize,
        /// Items on this page, songs or not.
        returned: usize,
        /// The readable songs, each with its place on this page. Episodes,
        /// local files and removed songs are left out.
        songs: Vec<(usize, Track)>,
    },
}

fn count(value: &Value) -> Option<usize> {
    value.as_u64().and_then(|count| usize::try_from(count).ok())
}

pub fn parse_list(body: &str) -> Result<ListPage, PageError> {
    let reply = page::reply(body)?;
    let library = &reply["data"]["me"]["libraryV3"];
    let items = library["items"].as_array().ok_or(PageError::Unreadable)?;
    Ok(ListPage {
        total: count(&library["totalCount"]),
        returned: items.len(),
        playlists: items
            .iter()
            .enumerate()
            .filter_map(|(place, item)| Some((place, playlist(&item["item"]["data"])?)))
            .collect(),
    })
}

/// An entry that is a playlist. A folder or the liked songs entry is not.
fn playlist(data: &Value) -> Option<SpotifyPlaylist> {
    if data["__typename"] != "Playlist" {
        return None;
    }
    let id = data["uri"]
        .as_str()?
        .strip_prefix("spotify:playlist:")
        // It goes into the local playlist's id.
        .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()))?;
    let name = data["name"].as_str().map(str::trim).unwrap_or_default();
    Some(SpotifyPlaylist {
        spotify_id: id.to_owned(),
        name: if name.is_empty() { UNNAMED } else { name }.to_owned(),
        // One that could never be fetched would hide the songs' pictures.
        cover_url: page::cover(&data["images"]["items"][0]["sources"])
            .filter(|url| art::allowed_address(url).is_some()),
        marker: marker(data),
    })
}

/// What changes with a playlist's songs: its revision, or else how many there
/// are, if the list says.
fn marker(data: &Value) -> Option<String> {
    let revision = data["revisionId"]
        .as_str()
        .filter(|revision| !revision.is_empty());
    revision
        .map(str::to_owned)
        .or_else(|| count(&data["content"]["totalCount"]).map(|songs| format!("{songs} songs")))
}

/// A page is only read if Lumen knows all it holds: a reply or an item of
/// another shape must not empty or shorten the local playlist.
pub fn parse_contents(body: &str) -> Result<Contents, PageError> {
    let reply = page::reply(body)?;
    let playlist = &reply["data"]["playlistV2"];
    let kind = playlist["__typename"].as_str();
    if kind.is_some_and(|kind| kind != "Playlist") {
        return Ok(Contents::Unavailable);
    }
    let content = &playlist["content"];
    let items = content["items"].as_array().ok_or(PageError::Unreadable)?;
    let total = count(&content["totalCount"]).ok_or(PageError::Unreadable)?;
    let mut songs = Vec::new();
    for (place, item) in items.iter().enumerate() {
        match read_item(&item["itemV2"]) {
            Item::Song(track) => songs.push((place, *track)),
            Item::NoSong => {}
            Item::Unknown => return Err(PageError::Unreadable),
        }
    }
    Ok(Contents::Page {
        total,
        returned: items.len(),
        songs,
    })
}

enum Item {
    Song(Box<Track>),
    NoSong,
    Unknown,
}

fn read_item(item: &Value) -> Item {
    let data = &item["data"];
    match data["__typename"].as_str() {
        Some("Track") => {}
        Some(kind) if NO_SONG.contains(&kind) => return Item::NoSong,
        _ => return Item::Unknown,
    }
    let Some(uri) = data["uri"].as_str().or_else(|| item["_uri"].as_str()) else {
        return Item::Unknown;
    };
    if uri.starts_with("spotify:local:") {
        return Item::NoSong;
    }
    page::read_track(uri, data, &data["trackDuration"])
        .map_or(Item::Unknown, |track| Item::Song(Box::new(track)))
}
