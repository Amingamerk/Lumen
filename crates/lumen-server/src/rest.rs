//! Plumbing shared by the library endpoints: running an operation off the async
//! threads, paging, and the JSON shapes of songs, albums, artists and playlists.

use std::sync::Arc;

use axum::Extension;
use axum::extract::State;
use axum::response::Response;
use axum::routing::{MethodRouter, get};
use lumen_core::library::LibraryError;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::app::{AppState, Params};
use crate::data::{AlbumEntry, ArtistEntry, LibraryData, Song};
use crate::envelope::{ApiError, Render, render_error, render_ok};

/// One endpoint that reads or writes the library. It runs on a blocking thread.
pub type Op = fn(&LibraryData, &Params) -> Result<Value, ApiError>;

impl From<LibraryError> for ApiError {
    fn from(err: LibraryError) -> Self {
        match err {
            LibraryError::NoPlaylist { .. } => ApiError::not_found(),
            LibraryError::BlankName => ApiError::missing_parameter("name"),
            other => {
                tracing::warn!(error = %other, "library call failed");
                ApiError::new(0, "The library failed")
            }
        }
    }
}

/// A route answering GET and POST with `f`.
pub fn op(f: Op) -> MethodRouter<AppState> {
    let handler = move |State(state): State<AppState>,
                        render: Option<Extension<Render>>,
                        params: Option<Extension<Params>>| async move {
        run(state, render, params, f).await
    };
    get(handler).post(handler)
}

async fn run(
    state: AppState,
    render: Option<Extension<Render>>,
    params: Option<Extension<Params>>,
    f: Op,
) -> Response {
    let render = render.map_or(Render::JSON, |ext| ext.0);
    let params = params.map(|ext| ext.0).unwrap_or_default();
    let Some(data) = state.library.clone() else {
        return render_error(&render, &ApiError::new(0, "The library is not available"));
    };
    match tokio::task::spawn_blocking(move || f(&data, &params)).await {
        Ok(Ok(payload)) => render_ok(&render, payload),
        Ok(Err(err)) => render_error(&render, &err),
        Err(_) => render_error(&render, &ApiError::new(0, "The request failed")),
    }
}

/// A non-negative number parameter, `default` if absent or not a number, never
/// more than `max`.
pub fn count(params: &Params, name: &str, default: usize, max: usize) -> usize {
    params
        .get(name)
        .and_then(|raw| raw.trim().parse::<usize>().ok())
        .unwrap_or(default)
        .min(max)
}

pub fn page<T>(items: Vec<T>, offset: usize, size: usize) -> Vec<T> {
    items.into_iter().skip(offset).take(size).collect()
}

pub fn required<'a>(params: &'a Params, name: &str) -> Result<&'a str, ApiError> {
    params
        .get(name)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| ApiError::missing_parameter(name))
}

pub fn uuid_param(params: &Params, name: &str) -> Result<Uuid, ApiError> {
    Uuid::parse_str(required(params, name)?).map_err(|_| ApiError::not_found())
}

/// Unix milliseconds as `2023-11-14T22:13:20Z`.
pub fn iso(ms: u64) -> String {
    let secs = ms / 1000;
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let rest = secs % 86_400;
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

pub fn song_json(song: &Song, now_ms: u64) -> Value {
    let id = song.id().to_string();
    let artist = song.artist_name();
    let album = song.album_name();
    let mut map = Map::new();
    map.insert("id".into(), json!(id));
    map.insert("parent".into(), json!(song.album_id()));
    map.insert("isDir".into(), json!(false));
    map.insert("title".into(), json!(song.track.title));
    map.insert("album".into(), json!(album));
    map.insert("artist".into(), json!(artist));
    map.insert("duration".into(), json!(song.track.duration_ms / 1000));
    map.insert("coverArt".into(), json!(id));
    map.insert("albumId".into(), json!(song.album_id()));
    map.insert("artistId".into(), json!(song.artist_id()));
    map.insert("type".into(), json!("music"));
    map.insert("isVideo".into(), json!(false));
    map.insert("contentType".into(), json!("audio/mp4"));
    map.insert("suffix".into(), json!("m4a"));
    map.insert(
        "path".into(),
        json!(format!("{artist}/{album}/{}.m4a", song.track.title)),
    );
    if song.liked {
        map.insert("starred".into(), json!(iso(now_ms)));
    }
    Value::Object(map)
}

pub fn songs_json(songs: &[Arc<Song>], now_ms: u64) -> Vec<Value> {
    songs.iter().map(|song| song_json(song, now_ms)).collect()
}

/// An album without its songs.
pub fn album_json(album: &AlbumEntry, now_ms: u64) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("id".into(), json!(album.id));
    map.insert("parent".into(), json!(album.artist_id));
    map.insert("isDir".into(), json!(true));
    map.insert("name".into(), json!(album.name));
    map.insert("title".into(), json!(album.name));
    map.insert("album".into(), json!(album.name));
    map.insert("artist".into(), json!(album.artist));
    map.insert("artistId".into(), json!(album.artist_id));
    map.insert("coverArt".into(), json!(album.id));
    map.insert("songCount".into(), json!(album.songs.len()));
    map.insert("duration".into(), json!(album.duration_ms() / 1000));
    map.insert("created".into(), json!(iso(now_ms)));
    if album.starred() {
        map.insert("starred".into(), json!(iso(now_ms)));
    }
    map
}

pub fn artist_json(artist: &ArtistEntry) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("id".into(), json!(artist.id));
    map.insert("name".into(), json!(artist.name));
    map.insert("coverArt".into(), json!(artist.id));
    map.insert("albumCount".into(), json!(artist.albums.len()));
    map
}

/// The cover id of a playlist, which `getCoverArt` resolves.
pub fn playlist_cover(id: &str) -> String {
    format!("pl-{id}")
}
