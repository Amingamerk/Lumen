//! Search, random songs and scrobbling.

use std::time::Duration;

use lumen_core::library::EndReason;
use serde_json::{Value, json};

use crate::app::Params;
use crate::data::{LibraryData, Song};
use crate::envelope::ApiError;
use crate::rest::{album_json, artist_json, count, page, songs_json};

/// Whether `song` holds every word of `terms`, in its title, album or artists.
fn matches(song: &Song, terms: &[String]) -> bool {
    let mut hay = format!("{} {}", song.track.title, song.album_name());
    for artist in &song.track.artists {
        hay.push(' ');
        hay.push_str(artist);
    }
    let hay = hay.to_lowercase();
    terms.iter().all(|term| hay.contains(term.as_str()))
}

fn terms(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .map(|word| word.trim_matches('"').to_lowercase())
        .filter(|word| !word.is_empty())
        .collect()
}

pub fn search3(data: &LibraryData, params: &Params) -> Result<Value, ApiError> {
    let now = data.library().now_ms();
    let terms = terms(params.get("query").unwrap_or(""));
    let kept = data.kept()?;
    let found = |name: &str| {
        terms
            .iter()
            .all(|term| name.to_lowercase().contains(term.as_str()))
    };
    let songs: Vec<_> = kept
        .songs
        .iter()
        .filter(|song| matches(song, &terms))
        .cloned()
        .collect();
    let artists: Vec<Value> = page(
        kept.artists()
            .into_iter()
            .filter(|a| found(&a.name))
            .collect(),
        count(params, "artistOffset", 0, usize::MAX),
        count(params, "artistCount", 20, 500),
    )
    .iter()
    .map(|artist| Value::Object(artist_json(artist)))
    .collect();
    let albums: Vec<Value> = page(
        kept.albums()
            .into_iter()
            .filter(|a| found(&format!("{} {}", a.name, a.artist)))
            .collect(),
        count(params, "albumOffset", 0, usize::MAX),
        count(params, "albumCount", 20, 500),
    )
    .iter()
    .map(|album| Value::Object(album_json(album, now)))
    .collect();
    let songs = page(
        songs,
        count(params, "songOffset", 0, usize::MAX),
        count(params, "songCount", 20, 500),
    );
    Ok(json!({ "searchResult3": {
        "artist": artists,
        "album": albums,
        "song": songs_json(&songs, now),
    } }))
}

pub fn random_songs(data: &LibraryData, params: &Params) -> Result<Value, ApiError> {
    use std::hash::BuildHasher;
    let now = data.library().now_ms();
    let state = std::hash::RandomState::new();
    let mut songs = data.kept()?.songs;
    songs.sort_by_cached_key(|song| state.hash_one(song.id()));
    songs.truncate(count(params, "size", 10, 500));
    Ok(json!({ "randomSongs": { "song": songs_json(&songs, now) } }))
}

/// Records a finished play for each `id`. A now-playing ping
/// (`submission=false`) records nothing.
pub fn scrobble(data: &LibraryData, params: &Params) -> Result<Value, ApiError> {
    let ids = params.all("id");
    if ids.is_empty() {
        return Err(ApiError::missing_parameter("id"));
    }
    let library = data.library();
    let submit = !matches!(params.get("submission"), Some("false" | "0"));
    let now = library.now_ms();
    let times = params.all("time");
    let mut tracks = Vec::new();
    for (at, raw) in ids.iter().enumerate() {
        let id = uuid::Uuid::parse_str(raw).map_err(|_| ApiError::not_found())?;
        let track = library.track(id)?.ok_or_else(ApiError::not_found)?;
        // A time from the future is a clock gone wrong: use now.
        let started = times
            .get(at)
            .and_then(|time| time.trim().parse::<u64>().ok())
            .filter(|time| *time <= now)
            .unwrap_or(now);
        tracks.push((track, started));
    }
    if submit {
        for (track, started) in &tracks {
            let play = library.next_play_id()?;
            library.begin_play(play, track, *started)?;
            library.end_play(
                play,
                Duration::from_millis(u64::from(track.duration_ms)),
                EndReason::Finished,
            )?;
        }
    }
    Ok(json!({}))
}
