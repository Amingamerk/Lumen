//! Playlists. Entries are numbered as the client sees them: songs that cannot
//! play are left out, so an index sent back is mapped to the real position.

use std::sync::Arc;

use lumen_core::catalog::Track;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::app::Params;
use crate::data::{LibraryData, Song};
use crate::envelope::ApiError;
use crate::rest::{iso, playlist_cover, required, song_json};

fn summary(
    data: &LibraryData,
    id: &str,
    name: &str,
    songs: &[(usize, Arc<Song>)],
) -> Map<String, Value> {
    let now = iso(data.library().now_ms());
    let mut map = Map::new();
    map.insert("id".into(), json!(id));
    map.insert("name".into(), json!(name));
    map.insert("owner".into(), json!("lumen"));
    map.insert("public".into(), json!(false));
    map.insert("songCount".into(), json!(songs.len()));
    let ms: u64 = songs
        .iter()
        .map(|(_, song)| u64::from(song.track.duration_ms))
        .sum();
    map.insert("duration".into(), json!(ms / 1000));
    map.insert("created".into(), json!(now));
    map.insert("changed".into(), json!(now));
    map.insert("coverArt".into(), json!(playlist_cover(id)));
    map
}

fn with_entries(data: &LibraryData, id: &str) -> Result<Value, ApiError> {
    let name = data
        .library()
        .playlists_including_hidden()?
        .into_iter()
        .find(|playlist| playlist.id == id)
        .ok_or_else(ApiError::not_found)?
        .name;
    let songs = data.playlist_songs(id)?;
    let mut map = summary(data, id, &name, &songs);
    let now = data.library().now_ms();
    let entries: Vec<Value> = songs.iter().map(|(_, song)| song_json(song, now)).collect();
    map.insert("entry".into(), Value::Array(entries));
    Ok(json!({ "playlist": map }))
}

pub fn list(data: &LibraryData, _: &Params) -> Result<Value, ApiError> {
    let mut out = Vec::new();
    for playlist in data.library().playlists()? {
        let songs = data.playlist_songs(&playlist.id)?;
        out.push(Value::Object(summary(
            data,
            &playlist.id,
            &playlist.name,
            &songs,
        )));
    }
    Ok(json!({ "playlists": { "playlist": out } }))
}

pub fn get(data: &LibraryData, params: &Params) -> Result<Value, ApiError> {
    with_entries(data, required(params, "id")?)
}

/// Resolves every id to a known track, failing before anything is changed.
fn resolve(data: &LibraryData, ids: &[&str]) -> Result<Vec<Track>, ApiError> {
    let mut tracks = Vec::new();
    for raw in ids {
        let id = Uuid::parse_str(raw).map_err(|_| ApiError::not_found())?;
        tracks.push(data.library().track(id)?.ok_or_else(ApiError::not_found)?);
    }
    Ok(tracks)
}

fn add_all(data: &LibraryData, playlist: &str, tracks: &[Track]) -> Result<(), ApiError> {
    for track in tracks {
        data.library().add_to_playlist(playlist, track)?;
    }
    Ok(())
}

pub fn create(data: &LibraryData, params: &Params) -> Result<Value, ApiError> {
    let library = data.library();
    let tracks = resolve(data, &params.all("songId"))?;
    if let Some(id) = params.get("playlistId").filter(|id| !id.is_empty()) {
        // With an id this replaces the playlist's songs.
        if !library.has_playlist(id)? {
            return Err(ApiError::not_found());
        }
        if let Some(name) = params.get("name").filter(|name| !name.trim().is_empty()) {
            library.rename_playlist(id, name)?;
        }
        let existing = library.playlist_track_ids(id)?;
        for (at, track) in existing.iter().enumerate().rev() {
            library.remove_from_playlist(id, at, *track)?;
        }
        add_all(data, id, &tracks)?;
        return with_entries(data, id);
    }
    let name = required(params, "name")?;
    let made = library.create_playlist(name)?;
    add_all(data, &made.id, &tracks)?;
    with_entries(data, &made.id)
}

pub fn update(data: &LibraryData, params: &Params) -> Result<Value, ApiError> {
    let library = data.library();
    let id = required(params, "playlistId")?;
    if !library.has_playlist(id)? {
        return Err(ApiError::not_found());
    }
    // Everything is checked before the first change. Indexes count the songs
    // the client was shown.
    let shown = data.playlist_songs(id)?;
    let mut positions = Vec::new();
    for raw in params.all("songIndexToRemove") {
        let index: usize = raw.trim().parse().map_err(|_| ApiError::not_found())?;
        let (at, song) = shown.get(index).ok_or_else(ApiError::not_found)?;
        positions.push((*at, song.id()));
    }
    let additions = resolve(data, &params.all("songIdToAdd"))?;
    let name = params.get("name").filter(|name| !name.trim().is_empty());
    if let Some(name) = name {
        library.rename_playlist(id, name)?;
    }
    positions.sort_unstable_by(|a, b| b.cmp(a));
    positions.dedup();
    for (at, track) in positions {
        library.remove_from_playlist(id, at, track)?;
    }
    add_all(data, id, &additions)?;
    Ok(json!({}))
}

pub fn delete(data: &LibraryData, params: &Params) -> Result<Value, ApiError> {
    data.library().delete_playlist(required(params, "id")?)?;
    Ok(json!({}))
}
