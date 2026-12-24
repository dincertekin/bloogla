//! The admin panel's CSS and JS (and KaTeX, which public pages with
//! formulas use), compiled into the binary so a deploy is a
//! single executable.

use axum::extract::Path;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;

/// Admin panel CSS and JS, and KaTeX, served from memory at `/static`.
#[derive(RustEmbed)]
#[folder = "admin/static/"]
struct StaticAssets;

/// GET /static/*path -> Embedded admin asset, with `ETag` revalidation.
pub async fn serve_static(Path(path): Path<String>, headers: HeaderMap) -> Response {
    let Some(file) = StaticAssets::get(&path) else {
        return StatusCode::NOT_FOUND.into_response();
    };

    let etag = format!(
        "\"{}\"",
        crate::app::security::to_hex(&file.metadata.sha256_hash()[..8])
    );
    // File names don't change between versions, so browsers must check for a
    // newer copy each time (a quick 304 when nothing changed). Fonts are kept
    // for a year, so text never flickers while one is checked: a new version
    // of a font needs a new file name.
    let keep = if path.starts_with("fonts/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let cache_headers = [
        (header::ETAG, etag.clone()),
        (header::CACHE_CONTROL, keep.to_string()),
    ];

    if headers
        .get(header::IF_NONE_MATCH)
        .is_some_and(|v| v.as_bytes() == etag.as_bytes())
    {
        return (StatusCode::NOT_MODIFIED, cache_headers).into_response();
    }

    (
        cache_headers,
        [(header::CONTENT_TYPE, file.metadata.mimetype().to_string())],
        file.data.into_owned(),
    )
        .into_response()
}
