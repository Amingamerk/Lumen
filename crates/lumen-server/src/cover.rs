//! `getCoverArt`: serves cached artwork bytes with safe, cacheable headers.

use std::future::Future;
use std::pin::Pin;

use axum::extract::State;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use lumen_core::art::{ArtCache, Clock, Fetch, Size, allowed_address};

use crate::app::{AppState, Params};
use crate::envelope::{ApiError, Render, render_error};

/// Smallest and largest `size` a client may ask for, in pixels.
pub const MIN_SIZE: u32 = 16;
pub const MAX_SIZE: u32 = 1024;

pub type CoverFuture<'a> = Pin<Box<dyn Future<Output = Option<Vec<u8>>> + Send + 'a>>;

/// Where cover bytes come from. `None` means there is no such cover.
pub trait CoverArtSource: Send + Sync + 'static {
    fn cover<'a>(&'a self, id: &'a str, size: Option<u32>) -> CoverFuture<'a>;
}

/// The art cache serves only addresses on its allowlist, so an id that is not
/// one is a miss and nothing is fetched for it.
impl<F: Fetch, C: Clock> CoverArtSource for ArtCache<F, C> {
    fn cover<'a>(&'a self, id: &'a str, size: Option<u32>) -> CoverFuture<'a> {
        Box::pin(async move {
            allowed_address(id)?;
            let size = match size {
                Some(px) if px <= Size::Small.px() => Size::Small,
                _ => Size::Large,
            };
            self.get(id, size).await.ok()
        })
    }
}

/// `size` as a number, clamped to the supported range. Not a number means unset.
pub fn clamp_size(raw: Option<&str>) -> Option<u32> {
    raw?.trim()
        .parse::<u32>()
        .ok()
        .map(|px| px.clamp(MIN_SIZE, MAX_SIZE))
}

/// The image type, from the bytes themselves.
pub fn sniff(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

pub async fn get_cover_art(
    State(state): State<AppState>,
    render: Option<axum::Extension<Render>>,
    params: Option<axum::Extension<Params>>,
) -> Response {
    let render = render.map_or(Render::JSON, |ext| ext.0);
    let params = params.map(|ext| ext.0).unwrap_or_default();
    let Some(id) = params.get("id").filter(|id| !id.is_empty()) else {
        return render_error(&render, &ApiError::missing_parameter("id"));
    };
    let size = clamp_size(params.get("size"));
    let found = match &state.art {
        Some(art) => art.cover(id, size).await,
        None => None,
    };
    let Some(bytes) = found else {
        return render_error(&render, &ApiError::new(70, "Cover art not found"));
    };
    let Some(content_type) = sniff(&bytes) else {
        return render_error(&render, &ApiError::new(70, "Cover art not found"));
    };
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, HeaderValue::from_static(content_type)),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=86400"),
            ),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
        ],
        bytes,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_is_clamped_and_garbage_ignored() {
        assert_eq!(clamp_size(Some("1")), Some(MIN_SIZE));
        assert_eq!(clamp_size(Some("300")), Some(300));
        assert_eq!(clamp_size(Some("99999")), Some(MAX_SIZE));
        assert_eq!(clamp_size(Some("big")), None);
        assert_eq!(clamp_size(None), None);
    }

    #[test]
    fn sniffs_image_types() {
        assert_eq!(sniff(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(sniff(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(sniff(b"<html>"), None);
    }
}
