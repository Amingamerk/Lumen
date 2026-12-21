//! Browsing: folders, indexes, artists, albums, songs and starring.

use std::collections::BTreeMap;

use lumen_core::library::Library;
use serde_json::{Value, json};

use crate::app::Params;
use crate::data::{AlbumEntry, LibraryData};
use crate::envelope::ApiError;
use crate::rest::{
    album_json, artist_json, count, page, required, song_json, songs_json, uuid_param,
};

pub fn music_folders(_: &LibraryData, _: &Params) -> Result<Value, ApiError> {
    Ok(json!({ "musicFolders": { "musicFolder": [{ "id": 1, "name": "Lumen Library" }] } }))
}

/// The letter an artist is listed under.
fn initial(name: &str) -> String {
    match name.chars().next() {
        Some(c) if c.is_alphabetic() => c.to_uppercase().collect(),
        Some(_) => "#".to_owned(),
        None => "#".to_owned(),
    }
}

fn indexed(data: &LibraryData) -> Result<Vec<Value>, ApiError> {
    let mut groups: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for artist in data.kept()?.artists() {
        groups
            .entry(initial(&artist.name))
            .or_default()
            .push(Value::Object(artist_json(&artist)));
    }
    Ok(groups
        .into_iter()
        .map(|(name, artist)| json!({ "name": name, "artist": artist }))
        .collect())
}

pub fn indexes(data: &LibraryData, _: &Params) -> Result<Value, ApiError> {
    Ok(json!({ "indexes": {
        "ignoredArticles": "",
        "lastModified": data.library().now_ms(),
        "index": indexed(data)?,
    } }))
}

pub fn artists(data: &LibraryData, _: &Params) -> Result<Value, ApiError> {
    Ok(json!({ "artists": { "ignoredArticles": "", "index": indexed(data)? } }))
}

pub fn artist(data: &LibraryData, params: &Params) -> Result<Value, ApiError> {
    let id = required(params, "id")?;
    let now = data.library().now_ms();
    let found = data
        .kept()?
        .artists()
        .into_iter()
        .find(|artist| artist.id == id)
        .ok_or_else(ApiError::not_found)?;
    let mut map = artist_json(&found);
    let albums: Vec<Value> = found
        .albums
        .iter()
        .map(|album| Value::Object(album_json(album, now)))
        .collect();
    map.insert("album".into(), Value::Array(albums));
    Ok(json!({ "artist": map }))
}

pub fn album(data: &LibraryData, params: &Params) -> Result<Value, ApiError> {
    let id = required(params, "id")?;
    let now = data.library().now_ms();
    let found = data
        .kept()?
        .albums()
        .into_iter()
        .find(|album| album.id == id)
        .ok_or_else(ApiError::not_found)?;
    let mut map = album_json(&found, now);
    map.insert("song".into(), Value::Array(songs_json(&found.songs, now)));
    Ok(json!({ "album": map }))
}

pub fn song(data: &LibraryData, params: &Params) -> Result<Value, ApiError> {
    let id = uuid_param(params, "id")?;
    let found = data.song(id)?.ok_or_else(ApiError::not_found)?;
    Ok(json!({ "song": song_json(&found, data.library().now_ms()) }))
}

/// Orders the albums as `type` asks. Types that need a play history or a year
/// fall back to the name order.
fn order(albums: &mut Vec<AlbumEntry>, kind: &str) {
    match kind {
        "random" => {
            use std::hash::BuildHasher;
            let state = std::hash::RandomState::new();
            albums.sort_by_cached_key(|album| state.hash_one(&album.id));
        }
        "alphabeticalByArtist" => {
            albums.sort_by_cached_key(|album| {
                (album.artist.to_lowercase(), album.name.to_lowercase())
            });
        }
        "starred" => albums.retain(AlbumEntry::starred),
        _ => {}
    }
}

pub fn album_list2(data: &LibraryData, params: &Params) -> Result<Value, ApiError> {
    let kind = required(params, "type")?;
    let now = data.library().now_ms();
    let mut albums = data.kept()?.albums();
    order(&mut albums, kind);
    let chosen = page(
        albums,
        count(params, "offset", 0, usize::MAX),
        count(params, "size", 10, 500),
    );
    let list: Vec<Value> = chosen
        .iter()
        .map(|album| Value::Object(album_json(album, now)))
        .collect();
    Ok(json!({ "albumList2": { "album": list } }))
}

pub fn starred2(data: &LibraryData, _: &Params) -> Result<Value, ApiError> {
    let now = data.library().now_ms();
    let kept = data.kept()?;
    let liked: Vec<_> = kept
        .songs
        .iter()
        .filter(|song| song.liked)
        .cloned()
        .collect();
    Ok(json!({ "starred2": { "song": songs_json(&liked, now) } }))
}

/// Likes or unlikes every song named by an `id` parameter. Album and artist
/// ids are accepted and ignored: only songs are liked in Lumen.
fn set_starred(data: &LibraryData, params: &Params, liked: bool) -> Result<Value, ApiError> {
    let library: &Library = data.library();
    let ids = params.all("id");
    if ids.is_empty() && params.all("albumId").is_empty() && params.all("artistId").is_empty() {
        return Err(ApiError::missing_parameter("id"));
    }
    // Every id is checked before the first change.
    let mut tracks = Vec::new();
    for raw in ids {
        let id = uuid::Uuid::parse_str(raw).map_err(|_| ApiError::not_found())?;
        tracks.push(library.track(id)?.ok_or_else(ApiError::not_found)?);
    }
    for track in tracks {
        if liked {
            library.like(&track)?;
        } else {
            library.unlike(track.id)?;
        }
    }
    Ok(json!({}))
}

pub fn star(data: &LibraryData, params: &Params) -> Result<Value, ApiError> {
    set_starred(data, params, true)
}

pub fn unstar(data: &LibraryData, params: &Params) -> Result<Value, ApiError> {
    set_starred(data, params, false)
}
