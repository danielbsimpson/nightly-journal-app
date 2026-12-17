//! Embedded zero-build iOS PWA static asset handler.

use axum::body::Body;
use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use rust_embed::Embed;

use crate::errors::ApiError;

#[derive(Embed)]
#[folder = "pwa/"]
struct PwaAssets;

pub async fn serve_pwa(uri: Uri) -> Response {
    let raw_path = uri.path().trim_start_matches('/');
    let asset_path = match raw_path {
        "" => "index.html",
        // Browsers and bookmark fetchers request /favicon.ico regardless of <link rel="icon">.
        "favicon.ico" => "icons/icon-192.png",
        other => other,
    };

    let Some(file) = PwaAssets::get(asset_path) else {
        return ApiError::not_found("The requested resource was not found.").into_response();
    };

    let content_type = if asset_path == "manifest.json" {
        "application/manifest+json; charset=utf-8".to_string()
    } else if asset_path.ends_with(".html") {
        "text/html; charset=utf-8".to_string()
    } else if asset_path.ends_with(".css") {
        "text/css; charset=utf-8".to_string()
    } else if asset_path.ends_with(".js") {
        "text/javascript; charset=utf-8".to_string()
    } else {
        mime_guess::from_path(asset_path)
            .first_or_octet_stream()
            .to_string()
    };

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(file.data.into_owned()))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}
