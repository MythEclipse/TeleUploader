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
///
/// ## Why a failed decode falls through to the database
///
/// The two kinds of id are told apart by shape: a stateless token is a long base64url string,
/// and a stored id is also a long base64url string — the stored ids in production run to 214
/// characters, well past `MIN_TOKEN_LENGTH`. So "looks like a token" does not mean "is a
/// token", and answering 404 when the decode fails is wrong: a perfectly valid stored id was
/// being refused, and every public download link 404'd.
///
/// A token that decodes is served from the payload, with no query. Anything else — a short
/// nanoid, a long stored id, a token signed with a different secret — is looked up in
/// `files`, which is where the id came from in the first place.
async fn serve(config: &TeleUploaderConfig, pool: &BotPool, id: &str) -> Response {
    let (token, _extension) = crate::support::stateless_link::split_token(id);

    // A stateless token carries everything needed, so a small upload costs no query.
    // A token that does not decode — because it was never a token, or was signed with a key
    // this deployment does not hold — falls through to the database, where the id may still
    // name a stored file.
    if crate::support::stateless_link::is_stateless_token(token)
        && let Some(payload) = crate::support::stateless_link::decode(token, &config.stateless_link_secret)
    {
        return serve_stateless(pool, &payload).await;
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

    // A row with no parts has no bytes. That is what the pre-Rust implementation left
    // behind: the file was recorded before parts became the storage unit, so the metadata
    // survives and the content does not. Answering 200 with an empty body would look like a
    // zero-byte file — a client would save an empty PNG and call it success — so say plainly
    // that the content is gone.
    if parts.is_empty() {
        return Response::new((
            StatusCode::GONE,
            "This file has no stored content. It was uploaded before this deployment stored \
             objects in parts, and its bytes are not available.",
        ));
    }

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

#[cfg(test)]
mod tests {
    use crate::support::stateless_link;

    /// A stored `public_id` is long enough to look like a stateless token, and the two are
    /// told apart by shape alone. This is the shape production actually holds — 214 base64url
    /// characters — so the test would fail if the length rule ever narrowed past it.
    const STORED_ID: &str = concat!(
        "A4xcWNVRroGcn0P7VPJo2WNDQ7MZxR0o_MZCgU7icrcbnNTeIFyj3swN6vxpVgSfmVjvIZrchivMI9zdLLd8xGcvEsX",
        "TfQl7dtRa9PTVlY_QasuU_yqehAVMISXJQMRi8DAUN6ACIgCFCg-G9b-8sBO6dElF0B6RYbN7MJlb3lr7XT0FmiVIS0CZCwPm",
        "-rC5rIp__0iaviQaG1UZXk2coA",
    );

    #[test]
    fn a_stored_id_is_shaped_like_a_token() {
        // The premise of the fallthrough: shape alone cannot separate the two, so a failed
        // decode must not be treated as "no such file".
        assert!(stateless_link::is_stateless_token(STORED_ID));
    }

    #[test]
    fn a_stored_id_does_not_decode() {
        // With no secret configured — production has none — a stored id must not decode,
        // which is exactly the case that used to answer 404 instead of querying.
        assert!(stateless_link::decode(STORED_ID, "").is_none());
    }

    #[test]
    fn a_stored_id_survives_the_token_split() {
        // `split_token` must hand the whole id through: it carries no dot, so the token is
        // the id and the extension is empty. A truncated token would miss the row.
        let (token, extension) = stateless_link::split_token(STORED_ID);
        assert_eq!(token, STORED_ID);
        assert_eq!(extension, "");
    }
}
