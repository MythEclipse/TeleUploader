//! `/f/{id}` — public download links.
//!
//! One route serves both kinds of `public_id`:
//!
//! * a stateless token, decoded in place with no database read;
//! * a legacy nanoid, looked up in `files`.
//!
//! The distinction is made by [`crate::support::stateless_link::is_stateless_token`], and the
//! same function decides whether the URL carries an extension. Keeping that rule in one
//! place is what stops the download route and the dashboard from disagreeing about what a
//! file's link is.

use laravel::http::{Response, StatusCode};
use laravel::prelude::*;
use laravel::routing::Params;
use serde::Deserialize;

/// The `/f/{id}` route parameters.
#[derive(Debug, Deserialize)]
pub struct FileRoute {
    pub id: String,
}

use crate::config::TeleUploaderConfig;
use crate::services::telegram::BotPool;

/// `GET /f/{id}` — serves the file.
pub async fn show(config: Inject<TeleUploaderConfig>, pool: Inject<BotPool>, params: Params<FileRoute>) -> Response {
    serve(&config, &pool, &params.id).await
}

/// Serves a file by its `public_id`.
async fn serve(config: &TeleUploaderConfig, pool: &BotPool, id: &str) -> Response {
    let (token, _extension) = crate::support::stateless_link::split_token(id);

    // A stateless token carries everything needed, so a small upload costs no query.
    if crate::support::stateless_link::is_stateless_token(token) {
        if let Some(payload) = crate::support::stateless_link::decode(token, &config.stateless_link_secret) {
            return serve_stateless(pool, &payload).await;
        }
        // A token that does not verify is not a file: answering 404 rather than 403 keeps a
        // forged token from confirming that the format exists.
        return Response::new((StatusCode::NOT_FOUND, "Not found"));
    }

    serve_stored(config, pool, token).await
}

/// Serves a stateless payload.
async fn serve_stateless(pool: &BotPool, payload: &crate::support::stateless_link::StatelessPayload) -> Response {
    let parts: Vec<crate::services::storage::ObjectPartSource> = payload
        .parts
        .iter()
        .enumerate()
        .map(|(index, part)| crate::services::storage::ObjectPartSource {
            telegram_file_id: part.telegram_file_id.clone(),
            size_bytes: part.size_bytes as i64,
            stored_size_bytes: part.size_bytes as i64,
            compression_algorithm: part.gzip.then(|| "gzip".to_owned()),
            part_number: index as i32 + 1,
        })
        .collect();

    let total = payload.size_bytes;
    let bytes = match crate::services::storage::read_range(pool, &parts, 0, total.saturating_sub(1)).await {
        Ok(bytes) => bytes,
        Err(error) => {
            // The link is valid but the bytes are gone — the bot left the pool, or Telegram
            // dropped the document. That is a 410, not a 404: the file existed.
            return Response::new((StatusCode::GONE, format!("The file is no longer available: {error}")));
        }
    };

    let disposition = crate::support::disposition::content_disposition(
        if crate::support::disposition::should_render_inline(&payload.mime_type) {
            "inline"
        } else {
            "attachment"
        },
        &payload.file_name,
    );

    let mut response = Response::new((StatusCode::OK, bytes));
    response = response
        .with_header("content-type", payload.mime_type.clone())
        .with_header("content-disposition", disposition)
        .with_header("cache-control", "public, max-age=31536000, immutable");

    response
}

/// Serves a stored file by its `public_id`.
async fn serve_stored(config: &TeleUploaderConfig, pool: &BotPool, public_id: &str) -> Response {
    let _ = config;

    let file = crate::models::file::File::query()
        .filter(crate::models::file::File::public_id.eq(public_id))
        .filter(crate::models::file::File::is_deleted.eq(false))
        .first()
        .await
        .ok()
        .flatten();

    let Some(file) = file else {
        return Response::new((StatusCode::NOT_FOUND, "Not found"));
    };

    let parts = match crate::services::object::object_parts(&file).await {
        Ok(parts) => parts,
        Err(error) => {
            return Response::new((
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Cannot read the file's parts: {error}"),
            ));
        }
    };

    let sources: Vec<crate::services::storage::ObjectPartSource> = parts
        .iter()
        .map(|part| crate::services::storage::ObjectPartSource {
            telegram_file_id: part.telegram_file_id.clone(),
            size_bytes: part.size_bytes,
            stored_size_bytes: part.stored_size_bytes,
            compression_algorithm: part.compression_algorithm.clone(),
            part_number: part.part_number,
        })
        .collect();

    let total = file.size_bytes.max(0) as u64;
    let bytes = match crate::services::storage::read_range(pool, &sources, 0, total.saturating_sub(1)).await {
        Ok(bytes) => bytes,
        Err(error) => {
            return Response::new((StatusCode::GONE, format!("The file is no longer available: {error}")));
        }
    };

    let disposition = crate::support::disposition::content_disposition(
        if crate::support::disposition::should_render_inline(&file.mime_type) {
            "inline"
        } else {
            "attachment"
        },
        &file.file_name,
    );

    let mut response = Response::new((StatusCode::OK, bytes));
    response = response
        .with_header("content-type", file.mime_type.clone())
        .with_header("content-disposition", disposition)
        .with_header("cache-control", "public, max-age=31536000, immutable");

    response
}

/// `HEAD /f/{id}` — the metadata without the bytes.
///
/// Registered through the same handler as `GET`: the router's `any` covers HEAD, and a
/// separate body-less path would duplicate the lookup.
pub async fn head(config: Inject<TeleUploaderConfig>, pool: Inject<BotPool>, params: Params<FileRoute>) -> Response {
    let mut response = show(config, pool, params).await;
    *response.body_mut() = axum::body::Body::empty();
    response
}
