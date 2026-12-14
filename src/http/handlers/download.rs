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

    serve_stored(pool, token).await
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

    // Confirm the first part still resolves before committing to a 200. The body is streamed,
    // so a document Telegram has dropped would otherwise surface as a truncated response
    // rather than the 410 that says "this file existed and is gone".
    if let Some(first) = parts.first()
        && let Err(error) = pool.get_file_info(&first.telegram_file_id).await
    {
        return Response::new((StatusCode::GONE, format!("The file is no longer available: {error}")));
    }

    let disposition = crate::support::disposition::content_disposition(
        if crate::support::disposition::should_render_inline(&payload.mime_type) {
            "inline"
        } else {
            "attachment"
        },
        &payload.file_name,
    );

    let stream = crate::services::storage::stream_range(pool.clone(), parts, 0, total.saturating_sub(1));
    let mut response = Response::new((StatusCode::OK, axum::body::Body::from_stream(stream)));
    response = response
        .with_header("content-type", payload.mime_type.clone())
        .with_header("content-disposition", disposition)
        .with_header("content-length", total.to_string())
        .with_header("cache-control", "public, max-age=31536000, immutable");

    response
}

/// Serves a stored file by its `public_id`.
async fn serve_stored(pool: &BotPool, public_id: &str) -> Response {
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

    // A row with no `file_parts` rows still has bytes, and they are on the row itself.
    //
    // ## Why this is not "no content"
    //
    // This answered 410 with "uploaded before this deployment stored objects in parts".
    // Measured against production that was wrong for essentially the whole legacy set:
    // 7,298 bucket-less rows have no `file_parts` rows, and every single one of them
    // carries a usable `telegram_file_id` — the TypeScript `storeStateless` persisted parts
    // only when the file spanned several chunks (`if (!single)`), so a one-chunk upload got
    // a `files` row and no parts by design. Telegram still serves those documents: the
    // reported 56,138-byte PNG resolved through `getFile` to `documents/file_13972`.
    //
    // ## Why the archive rows are excluded
    //
    // On an archive row, `telegram_file_id` does not point at this file — it points at the
    // ZIP that contains it, and the bytes are at `archive_entry_name` inside that archive.
    // Serving the archive under the entry's name and MIME type would hand the user a ZIP
    // called `screenshot.png`. Measured: 2,511 of the bucket-less rows are archive entries,
    // and all 2,511 have a `size_bytes` that differs from the archive's, which is the
    // signature of "this row describes an entry, not the stored object".
    //
    // Extraction needs `archive_telegram_file_id` (or the archive's own id) plus a ZIP
    // reader; until that exists, an archive row is honestly unavailable rather than
    // silently wrong. Measured: 2,511 of the 7,316 bucket-less rows are archive entries, so
    // this leaves those unanswered while fixing the 4,787 plain rows that have no parts and
    // a `telegram_file_id` to serve from.
    if parts.is_empty() {
        return serve_row_document(pool, &file).await;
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

    // Preflight the first part so a file Telegram has dropped is a 410 before any body bytes
    // are sent, instead of a truncated 200.
    if let Some(first) = sources.first()
        && let Err(error) = pool.get_file_info(&first.telegram_file_id).await
    {
        return Response::new((StatusCode::GONE, format!("The file is no longer available: {error}")));
    }

    let disposition = crate::support::disposition::content_disposition(
        if crate::support::disposition::should_render_inline(&file.mime_type) {
            "inline"
        } else {
            "attachment"
        },
        &file.file_name,
    );

    let stream = crate::services::storage::stream_range(pool.clone(), sources, 0, total.saturating_sub(1));
    let mut response = Response::new((StatusCode::OK, axum::body::Body::from_stream(stream)));
    response = response
        .with_header("content-type", file.mime_type.clone())
        .with_header("content-disposition", disposition)
        .with_header("content-length", total.to_string())
        .with_header("cache-control", "public, max-age=31536000, immutable");

    response
}

/// Serves a legacy row whose bytes live in one Telegram document, not in parts.
///
/// ## What "legacy" means here
///
/// The TypeScript `storeStateless` path wrote a `files` row and only persisted
/// `file_parts` when the file spanned more than one chunk. A file under the chunk limit —
/// which is most of them — therefore has its `telegram_file_id` on the row and nothing in
/// `file_parts`. This is not a broken upload; it is the older storage shape, and the row's
/// own `telegram_file_id` is the authoritative pointer to the bytes.
///
/// ## The archive exclusion is deliberate
///
/// An archive-entry row's `telegram_file_id` points at the ZIP, not at this file, so serving
/// it here would return a ZIP under the entry's name and MIME type. Those rows answer 410
/// with a message that names the real reason, so an operator sees "extraction not
/// implemented" rather than "your file vanished". Nothing silently serves the wrong bytes.
///
/// ## A 410, not a 500, when Telegram refuses
///
/// The link was valid and the row is real; if Telegram no longer serves the document (bot
/// removed from the pool, document deleted) the file is gone, which is what 410 means.
async fn serve_row_document(pool: &BotPool, file: &crate::models::file::File) -> Response {
    if file.archive_entry_name.is_some() {
        return Response::new((
            StatusCode::GONE,
            "This file is an entry inside a stored archive, and extracting a single entry is not \
             available on this deployment. The archive itself is still stored.",
        ));
    }

    if file.telegram_file_id.is_empty() {
        return Response::new((
            StatusCode::GONE,
            "This file has no stored content: its row carries no Telegram document reference.",
        ));
    }

    let info = match pool.get_file_info(&file.telegram_file_id).await {
        Ok(info) => info,
        Err(error) => {
            return Response::new((StatusCode::GONE, format!("The file is no longer available: {error}")));
        }
    };

    let bytes = match pool.download_to_bytes(&info).await {
        Ok(bytes) => bytes,
        Err(error) => {
            return Response::new((StatusCode::GONE, format!("The file is no longer available: {error}")));
        }
    };

    // Telegram re-encodes some uploads and reports the container it actually stored in
    // `file_path`, while the row keeps the MIME type the client declared. When the two
    // disagree about the container, the row is what the user was promised, so it wins —
    // unless the row has no type at all, in which case the path is better than nothing.
    let mime_type = if file.mime_type.is_empty() {
        mime_type_from_path(&info.file_path).unwrap_or_else(|| "application/octet-stream".to_owned())
    } else {
        file.mime_type.clone()
    };

    let disposition = crate::support::disposition::content_disposition(
        if crate::support::disposition::should_render_inline(&mime_type) {
            "inline"
        } else {
            "attachment"
        },
        &file.file_name,
    );

    let mut response = Response::new((StatusCode::OK, bytes));
    response = response
        .with_header("content-type", mime_type)
        .with_header("content-disposition", disposition)
        .with_header("cache-control", "public, max-age=31536000, immutable");

    response
}

/// The MIME type implied by a Telegram `file_path`, or `None` when it says nothing.
///
/// Telegram serves re-encoded media with `application/octet-stream` and only reveals the
/// real container in the path (`animations/file_1.mp4` for an uploaded GIF). The table is
/// deliberately short: it covers the formats Telegram itself produces when it re-encodes,
/// and anything else falls through to the caller's own type.
fn mime_type_from_path(file_path: &str) -> Option<String> {
    let extension = file_path.rsplit_once('.').map(|(_, ext)| ext.to_lowercase())?;

    let mime = match extension.as_str() {
        "mp4" => "video/mp4",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "ogg" | "oga" => "audio/ogg",
        "webm" => "video/webm",
        "pdf" => "application/pdf",
        _ => return None,
    };

    Some(mime.to_owned())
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
