//! The replies of the playlist queries: the library's list of playlists, and a
//! page of one playlist's songs.

use serde_json::Value;

use super::page::{self, PageError};
use crate::catalog::Track;
use crate::library::SpotifyPlaylist;

const UNNAMED: &str = "Untitled playlist";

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
    /// Spotify has no such playlist.
    Gone,
    Page {
        total: Option<usize>,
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
        cover_url: page::cover(&data["images"]["items"][0]["sources"]),
    })
}

pub fn parse_contents(body: &str) -> Result<Contents, PageError> {
    let reply = page::reply(body)?;
    let playlist = &reply["data"]["playlistV2"];
    if playlist["__typename"] == "NotFound" {
        return Ok(Contents::Gone);
    }
    let content = &playlist["content"];
    let items = content["items"].as_array().ok_or(PageError::Unreadable)?;
    Ok(Contents::Page {
        total: count(&content["totalCount"]),
        returned: items.len(),
        songs: items
            .iter()
            .enumerate()
            .filter_map(|(place, item)| Some((place, song(&item["itemV2"]["data"])?)))
            .collect(),
    })
}

fn song(data: &Value) -> Option<Track> {
    if data["__typename"] != "Track" {
        return None;
    }
    page::read_track(data["uri"].as_str()?, data, &data["trackDuration"])
}
