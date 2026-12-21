//! The Axum router: parameter parsing, authentication and the system endpoints.

use std::sync::Arc;

use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::header::CONTENT_TYPE;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::auth::{AuthParams, AuthProvider, verify};
use crate::cover::{CoverArtSource, get_cover_art};
use crate::data::LibraryData;
use crate::envelope::{ApiError, Render, SERVER_VERSION, render_error, render_ok};
use crate::rest::{Op, op};
use crate::{browse, discover, playlists};

/// Largest form body read for parameters.
const MAX_FORM_BYTES: usize = 64 * 1024;

#[derive(Clone)]
pub struct AppState {
    pub auth: Arc<dyn AuthProvider>,
    pub art: Option<Arc<dyn CoverArtSource>>,
    pub library: Option<Arc<LibraryData>>,
}

/// Query and form parameters of one request. The first value of a name wins.
#[derive(Debug, Clone, Default)]
pub struct Params(Vec<(String, String)>);

impl Params {
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// Every value of a name that may repeat, in order.
    pub fn all(&self, name: &str) -> Vec<&str> {
        self.0
            .iter()
            .filter(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
            .collect()
    }
}

/// The library endpoints. Each answers with and without `.view`.
const LIBRARY_OPS: &[(&str, Op)] = &[
    ("getMusicFolders", browse::music_folders),
    ("getIndexes", browse::indexes),
    ("getArtists", browse::artists),
    ("getArtist", browse::artist),
    ("getAlbumList2", browse::album_list2),
    ("getAlbum", browse::album),
    ("getSong", browse::song),
    ("getStarred2", browse::starred2),
    ("star", browse::star),
    ("unstar", browse::unstar),
    ("getPlaylists", playlists::list),
    ("getPlaylist", playlists::get),
    ("createPlaylist", playlists::create),
    ("updatePlaylist", playlists::update),
    ("deletePlaylist", playlists::delete),
    ("search3", discover::search3),
    ("getRandomSongs", discover::random_songs),
    ("scrobble", discover::scrobble),
];

pub fn router(auth: Arc<dyn AuthProvider>) -> Router {
    router_with_art(auth, None)
}

/// The router with a cover art source; without one every cover is missing.
pub fn router_with_art(
    auth: Arc<dyn AuthProvider>,
    art: Option<Arc<dyn CoverArtSource>>,
) -> Router {
    router_with(auth, art, None)
}

/// The full router: cover art and the library endpoints are each optional.
pub fn router_with(
    auth: Arc<dyn AuthProvider>,
    art: Option<Arc<dyn CoverArtSource>>,
    library: Option<Arc<LibraryData>>,
) -> Router {
    let state = AppState { auth, art, library };

    let mut authed = Router::new()
        .route("/rest/ping", get(ping).post(ping))
        .route("/rest/ping.view", get(ping).post(ping))
        .route("/rest/getLicense", get(license).post(license))
        .route("/rest/getLicense.view", get(license).post(license))
        .route("/rest/getCoverArt", get(get_cover_art).post(get_cover_art))
        .route(
            "/rest/getCoverArt.view",
            get(get_cover_art).post(get_cover_art),
        )
        .route("/rest/{*unknown}", get(not_found).post(not_found));
    for (name, f) in LIBRARY_OPS {
        authed = authed
            .route(&format!("/rest/{name}"), op(*f))
            .route(&format!("/rest/{name}.view"), op(*f));
    }
    let authed = authed.layer(middleware::from_fn_with_state(state.clone(), authenticate));

    // The extension list is how clients discover a server, so it needs no login.
    let open = Router::new()
        .route(
            "/rest/getOpenSubsonicExtensions",
            get(extensions).post(extensions),
        )
        .route(
            "/rest/getOpenSubsonicExtensions.view",
            get(extensions).post(extensions),
        );

    authed
        .merge(open)
        .layer(middleware::from_fn(parse_params))
        .route("/api/health", get(health))
        .with_state(state)
}

/// Reads query and form parameters and the response format into the request.
async fn parse_params(request: Request, next: Next) -> Response {
    let (parts, body) = request.into_parts();
    let mut pairs: Vec<(String, String)> = parts
        .uri
        .query()
        .and_then(|query| serde_urlencoded::from_str(query).ok())
        .unwrap_or_default();

    let is_form = parts
        .headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value.split(';').next().is_some_and(|media| {
                media
                    .trim()
                    .eq_ignore_ascii_case("application/x-www-form-urlencoded")
            })
        });
    let body = if is_form {
        match to_bytes(body, MAX_FORM_BYTES).await {
            Ok(bytes) => {
                if let Ok(form) = serde_urlencoded::from_bytes::<Vec<(String, String)>>(&bytes) {
                    pairs.extend(form);
                }
                Body::from(bytes)
            }
            Err(_) => {
                return render_error(&Render::JSON, &ApiError::new(0, "Request body too large"));
            }
        }
    } else {
        body
    };

    let params = Params(pairs);
    let render = match Render::from_params(params.get("f"), params.get("callback")) {
        Ok(render) => render,
        Err(err) => return render_error(&Render::JSON, &err),
    };
    let mut request = Request::from_parts(parts, body);
    request.extensions_mut().insert(params);
    request.extensions_mut().insert(render);
    next.run(request).await
}

async fn authenticate(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let (Some(params), Some(render)) = (
        request.extensions().get::<Params>().cloned(),
        request.extensions().get::<Render>().cloned(),
    ) else {
        return render_error(&Render::JSON, &ApiError::unauthorized());
    };
    for name in ["v", "c"] {
        if params.get(name).is_none() {
            return render_error(&render, &ApiError::missing_parameter(name));
        }
    }
    let auth = state.auth.clone();
    // The store may read and decrypt a file, so keep it off the async threads.
    let result = tokio::task::spawn_blocking(move || {
        let auth_params = AuthParams {
            u: params.get("u"),
            p: params.get("p"),
            t: params.get("t"),
            s: params.get("s"),
        };
        verify(
            &auth_params,
            auth.credential().as_ref(),
            auth.supports_token_auth(),
        )
    })
    .await;
    match result {
        Ok(Ok(())) => next.run(request).await,
        Ok(Err(err)) => {
            tracing::debug!(code = err.code, "rest request rejected");
            render_error(&render, &err)
        }
        Err(_) => render_error(&render, &ApiError::unauthorized()),
    }
}

fn render_of(request_render: Option<axum::Extension<Render>>) -> Render {
    request_render.map_or(Render::JSON, |ext| ext.0)
}

async fn ping(render: Option<axum::Extension<Render>>) -> Response {
    render_ok(&render_of(render), json!({}))
}

async fn license(render: Option<axum::Extension<Render>>) -> Response {
    // A self-hosted server is always licensed.
    render_ok(
        &render_of(render),
        json!({ "license": { "valid": true, "email": "", "licenseExpires": "2099-12-31T00:00:00.000Z" } }),
    )
}

async fn extensions(render: Option<axum::Extension<Render>>) -> Response {
    render_ok(
        &render_of(render),
        json!({ "openSubsonicExtensions": [{ "name": "formPost", "versions": [1] }] }),
    )
}

async fn not_found(render: Option<axum::Extension<Render>>) -> Response {
    render_error(&render_of(render), &ApiError::not_found())
}

async fn health() -> impl IntoResponse {
    Json::<Value>(json!({ "status": "ok", "version": SERVER_VERSION }))
}
