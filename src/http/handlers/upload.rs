//! `POST /api/upload` — the public uploader.
//!
//! ## Why this route exists again
//!
//! The TypeScript service answered `POST /api/upload` for the home page's upload form, and
//! the Rust port removed the route without removing the form. The form posted to a path
//! nothing served, so the only write path left was the S3 surface with an access key. This
//! restores the two body shapes that route accepted, because a client written against the
//! old service must keep working:
//!
//! * `multipart/form-data` with a `file` field and an optional `fileName` override;
//! * `application/json` with `{"file": "<base64>", "fileName": "…"}`.
//!
//! ## Why it is in the `api` group and not `web`
//!
//! `web` runs `PreventRequestForgery`, which refuses a non-GET request without a CSRF token.
//! An uploader that any visitor may use has no session to take a token from, so a CSRF
//! token would make the public form unusable. The route is rate-limited by client address
//! instead, which is the control the TypeScript service used for the same reason.
//!
//! ## Why the response shape is snake_case
//!
//! It is the shape the old endpoint returned — `public_id`, `file_name`, `download_url` —
//! and a client that parsed that response is what "restore the endpoint" means. The Inertia
//! pages use camelCase props because those are this port's own contract; this route is a
//! compatibility surface and keeps the contract it is compatible with.

use laravel::http::{Json, Request, Response, StatusCode, UploadedFile};
use laravel::prelude::*;
use laravel::validation::Validate;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::config::TeleUploaderConfig;
use crate::services::public_upload::{self, PublicUploadOptions, StoredUpload};
use crate::services::telegram::BotPool;

/// The largest JSON base64 body this route accepts, in bytes of DECODED file.
///
/// Base64 inflates by about a third, so a 50 MB file arrives as a ~67 MB body. The cap is on
/// the decoded size because that is what the user thinks they uploaded, and the message says
/// so. Larger files must use multipart, which streams to disk instead of being held as one
/// string in memory.
pub const JSON_UPLOAD_LIMIT_BYTES: u64 = 50 * 1024 * 1024;

/// The largest JSON request body, in bytes as it arrives on the wire.
///
/// ## Why this is not `MAX_REQUEST_BODY_BYTES`
///
/// A multipart file part streams to a temporary file, so a multipart upload may legitimately
/// be gigabytes. A JSON body is read into memory WHOLE before the handler runs, and
/// `MAX_REQUEST_BODY_BYTES` defaults to 2 GiB — admitting that much as JSON would let one
/// request allocate 2 GiB of this process's 512 MB memory limit and be killed by the OOM
/// killer rather than answered.
///
/// So the JSON ceiling is derived from the decoded limit instead: base64 expands by 4/3, and
/// the surrounding JSON adds a little, which this rounds up. The route and the handler both
/// read this constant, so the pre-body limit and the post-decode check cannot disagree.
pub const JSON_BODY_LIMIT_BYTES: usize = (JSON_UPLOAD_LIMIT_BYTES as usize).div_ceil(3) * 4 + 64 * 1024;

/// The `multipart/form-data` shape.
///
/// `#[validate(anyone)]` is what lets an anonymous visitor submit it; without it the
/// framework would require an authenticated user and the public form would 403.
#[derive(Debug, Deserialize, Validate)]
#[validate(anyone)]
pub struct MultipartUpload {
    #[validate(required, file)]
    file: UploadedFile,
    /// Optional override for the stored name. A browser sends the file's own name in the
    /// part's filename, so this is only needed by a client that wants a different one.
    #[serde(default, rename = "fileName")]
    file_name: Option<String>,
}

/// The JSON shape: the bytes as base64, with an optional name.
#[derive(Debug, Deserialize, Validate)]
#[validate(anyone)]
pub struct JsonUpload {
    #[validate(required)]
    file: String,
    #[serde(default, rename = "fileName")]
    file_name: Option<String>,
}

/// `POST /api/upload` — stores one file and answers with its link.
pub async fn upload(config: Inject<TeleUploaderConfig>, pool: Inject<BotPool>, request: Request) -> Response {
    let content_type = request.header("content-type").unwrap_or_default().to_ascii_lowercase();

    if content_type.starts_with("multipart/form-data") {
        return upload_multipart(&config, &pool, request).await;
    }

    if content_type.starts_with("application/json") {
        return upload_json(&config, &pool, request).await;
    }

    fail(
        StatusCode::BAD_REQUEST,
        "Unsupported content type. Send multipart/form-data or application/json.",
    )
}

/// The multipart branch.
///
/// The framework parses the form and streams each file part to a temporary file, so this
/// never holds the upload in memory. The `UploadedFile` handle owns that temp file and
/// deletes it when the request finishes, which is why storage has to happen inside this
/// function.
async fn upload_multipart(config: &TeleUploaderConfig, pool: &BotPool, request: Request) -> Response {
    let form: MultipartUpload = match request.validate().await {
        Ok(form) => form,
        Err(error) => return validation_failure(error),
    };

    // The declared name wins over the browser's own, but an empty override must not produce
    // an unnamed file: fall back to the client name rather than storing "".
    let file_name = form
        .file_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| form.file.client_name().to_owned());

    // `content_type()` is detected from the file's BYTES by the framework, and
    // `client_content_type()` is what the browser claimed. The detected type wins: a client
    // that lies about the type would otherwise decide how Telegram classifies the upload.
    // Plain text is not a recognised format, so `content_type()` is `None` for a `.txt` and
    // the browser's own claim is the only information there is.
    let mime_type = form
        .file
        .content_type()
        .map(str::to_owned)
        .or_else(|| form.file.client_content_type().map(str::to_owned))
        .unwrap_or_else(|| "application/octet-stream".to_owned());

    let size_bytes = form.file.size();
    if size_bytes > config.max_request_body_bytes {
        return fail(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!(
                "The file is {} bytes, over the {} byte upload limit.",
                size_bytes, config.max_request_body_bytes
            ),
        );
    }

    store(
        config,
        pool,
        request_uploader(&request).await,
        form.file.path(),
        &file_name,
        &mime_type,
    )
    .await
}

/// The JSON branch.
///
/// The bytes arrive as one base64 string, which means the whole file is in memory twice
/// (the string and the decoded buffer) for as long as this runs. That is why this path is
/// capped far below the multipart limit.
async fn upload_json(config: &TeleUploaderConfig, pool: &BotPool, request: Request) -> Response {
    let body: JsonUpload = match request.validate().await {
        Ok(body) => body,
        Err(error) => return validation_failure(error),
    };

    let (decoded, mime_from_data_uri) = match decode_base64_payload(&body.file) {
        Ok(decoded) => decoded,
        Err(message) => return fail(StatusCode::BAD_REQUEST, message),
    };

    let size_bytes = decoded.len() as u64;
    if size_bytes > JSON_UPLOAD_LIMIT_BYTES || size_bytes > config.max_request_body_bytes {
        return fail(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!(
                "JSON base64 uploads are limited to {JSON_UPLOAD_LIMIT_BYTES} bytes. \
                 Use multipart/form-data for larger files."
            ),
        );
    }

    // Written to a temp file rather than handed to storage as a buffer, because storage
    // chunks by reading a path — one code path for both body shapes, and no second
    // chunker to keep in step with the first.
    let temp = match crate::support::file_sink::TempUpload::new() {
        Ok(temp) => temp,
        Err(error) => {
            return fail(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Cannot stage the upload: {error}"),
            );
        }
    };

    if let Err(error) = tokio::fs::write(temp.path(), &decoded).await {
        return fail(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Cannot stage the upload: {error}"),
        );
    }

    let name = body
        .file_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or("file")
        .to_owned();

    // The declared type is preferred, then the data URI's own, then the magic bytes. Sniffing
    // last means a caller that declares a type is believed, and one that sends bare base64 —
    // which carries no type at all — still gets a PNG stored as a PNG instead of as an opaque
    // octet stream the browser cannot open.
    let mime_type = mime_from_data_uri
        .or_else(|| sniff_mime_type(&decoded).map(str::to_owned))
        .unwrap_or_else(|| "application/octet-stream".to_owned());

    let file_name = with_extension(&name, &mime_type);

    store(
        config,
        pool,
        request_uploader(&request).await,
        temp.path(),
        &file_name,
        &mime_type,
    )
    .await
}

/// Stores one staged file and renders the response.
async fn store(
    config: &TeleUploaderConfig,
    pool: &BotPool,
    uploader_user_id: Option<uuid::Uuid>,
    path: &std::path::Path,
    file_name: &str,
    mime_type: &str,
) -> Response {
    let file_type = public_upload::file_type_for_mime(mime_type);

    let stored = match public_upload::store_public_upload(
        pool,
        PublicUploadOptions {
            file_name,
            mime_type,
            file_type,
            chunk_size_bytes: config.telegram_chunk_size_bytes,
            compress: config.compress_chunked_uploads,
            compression_min_size_bytes: config.chunk_compression_min_size_bytes,
            stateless_link_max_bytes: config.stateless_link_max_bytes,
            stateless_link_secret: &config.stateless_link_secret,
            base_url: &config.base_url,
            storage_chat_id: config.storage_chat_id,
            uploader_user_id,
        },
        path,
    )
    .await
    {
        Ok(stored) => stored,
        Err(error) => {
            // A storage failure means nothing was written; a database failure means the
            // bytes ARE stored. The message carries that distinction because it is the
            // difference between "retry" and "the file is safe, fix the record".
            return fail(StatusCode::INTERNAL_SERVER_ERROR, error.to_string());
        }
    };

    (StatusCode::OK, Json(upload_response(&stored))).into_response()
}

/// The response body, in the shape the TypeScript endpoint returned.
fn upload_response(stored: &StoredUpload) -> Value {
    json!({
        "public_id": stored.public_id,
        "file_name": stored.file_name,
        "mime_type": stored.mime_type,
        "size_bytes": stored.size_bytes,
        "file_type": stored.file_type,
        "created_at": stored.created_at.to_rfc3339(),
        "download_url": stored.download_url,
    })
}

/// The MIME type implied by a file's first bytes, or `None` when they say nothing.
///
/// ## Why sniff at all
///
/// A JSON upload carries no type unless it is a data URI, and a multipart part's declared
/// type is user input. The TypeScript endpoint handled this by reading the magic bytes and
/// appending the matching extension to a name that had none, so a base64 PNG stored as
/// `image/png` and downloaded as `.png`. Without it the same upload is recorded as
/// `application/octet-stream` with no extension, and a browser saves it as a file it cannot
/// open — the "it downloaded but won't open" complaint.
///
/// ## Why these four signatures
///
/// They are the formats the old `ensureExtension` recognised, and they are the ones whose
/// misidentification is user-visible: a PDF, a PNG, a JPEG and a GIF each open by extension
/// association. Everything else keeps the declared type, because guessing wrong is worse
/// than saying `application/octet-stream`.
fn sniff_mime_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"%PDF") {
        return Some("application/pdf");
    }

    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        return Some("image/png");
    }

    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg");
    }

    if bytes.starts_with(b"GIF8") {
        return Some("image/gif");
    }

    None
}

/// The extension that goes with a MIME type, when a name needs one.
fn extension_for_mime(mime_type: &str) -> Option<&'static str> {
    match mime_type {
        "application/pdf" => Some("pdf"),
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        "image/gif" => Some("gif"),
        "text/plain" => Some("txt"),
        "application/zip" => Some("zip"),
        _ => None,
    }
}

/// A name that has an extension already, or one with the detected extension appended.
///
/// The test for "has an extension" is the same one the TypeScript code used: a dot whose
/// trailing segment is at least two characters. That is what keeps `v1.2` from counting as
/// an extension while `notes.txt` and `a.gz` do.
fn with_extension(file_name: &str, mime_type: &str) -> String {
    let has_extension = file_name
        .rsplit_once('.')
        .is_some_and(|(_, extension)| extension.len() >= 2);

    if has_extension {
        return file_name.to_owned();
    }

    match extension_for_mime(mime_type) {
        Some(extension) => format!("{file_name}.{extension}"),
        None => file_name.to_owned(),
    }
}

/// Decodes a base64 body, accepting an RFC 2397 data URI and reporting its MIME type.
///
/// A bare base64 string carries no type, so the caller falls back to the declared or
/// detected one. The data URI form does carry it, and that is the only case where the type
/// can be trusted from the body itself.
fn decode_base64_payload(value: &str) -> Result<(Vec<u8>, Option<String>), String> {
    use base64::Engine as _;

    let trimmed = value.trim();

    if let Some(rest) = trimmed.strip_prefix("data:") {
        // `data:<mime>;base64,<payload>` — the MIME type is between `data:` and the first
        // `;`, and everything after the first comma is the payload.
        let Some((meta, payload)) = rest.split_once(',') else {
            return Err("The data URI is missing its payload.".to_owned());
        };

        let mime = meta
            .split(';')
            .next()
            .map(str::trim)
            .filter(|mime| !mime.is_empty() && *mime != "base64")
            .map(str::to_owned);

        let bytes = base64::engine::general_purpose::STANDARD
            .decode(payload.trim())
            .map_err(|_| "The base64 payload in the data URI is not valid.".to_owned())?;

        return Ok((bytes, mime));
    }

    let bytes = base64::engine::general_purpose::STANDARD
        .decode(trimmed)
        .map_err(|_| "The file field is not valid base64.".to_owned())?;

    Ok((bytes, None))
}

/// The signed-in uploader, when there is one.
///
/// The uploader is public, so this is attribution rather than authorization: a row uploaded
/// anonymously has no user, and one uploaded while signed in records who did it. A failure
/// to resolve the session must never fail the upload — the file is still a valid upload.
async fn request_uploader(request: &Request) -> Option<uuid::Uuid> {
    let config = laravel::config()
        .section::<crate::config::teleuploader::TeleUploaderSection>()
        .config
        .clone()?;

    crate::http::middleware::auth::get_authenticated_caller(&config, request)
        .await
        .and_then(|caller| caller.user_id)
        .and_then(|id| id.parse().ok())
}

/// Renders a validation failure as JSON.
///
/// The framework's own rendering for an invalid form is a redirect back with errors, which
/// is right for a page and wrong for a client that posted JSON or a binary form expecting
/// an error body. `ValidationError::Invalid` carries the per-field messages, so they are
/// passed through rather than collapsed to one string.
fn validation_failure(error: laravel::validation::ValidationError) -> Response {
    match error {
        laravel::validation::ValidationError::Invalid(input) => {
            // `InvalidInput` is `Serialize` as its own field→messages map, so it is the
            // error body rather than something to re-shape.
            let messages: Value = serde_json::to_value(input).unwrap_or_else(|_| json!({}));
            (StatusCode::UNPROCESSABLE_ENTITY, Json(json!({ "errors": messages }))).into_response()
        }
        laravel::validation::ValidationError::Failed(error) => fail(StatusCode::BAD_REQUEST, error.to_string()),
    }
}

/// A JSON error body, which is what a client of this route parses.
fn fail(status: StatusCode, message: impl Into<String>) -> Response {
    (status, Json(json!({ "error": message.into() }))).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_base64_body_decodes_with_no_type() {
        let (bytes, mime) = decode_base64_payload("aGVsbG8=").expect("valid base64");
        assert_eq!(bytes, b"hello");
        assert_eq!(mime, None);
    }

    #[test]
    fn a_data_uri_carries_its_type() {
        let (bytes, mime) = decode_base64_payload("data:image/png;base64,aGVsbG8=").expect("valid data uri");
        assert_eq!(bytes, b"hello");
        assert_eq!(mime.as_deref(), Some("image/png"));
    }

    #[test]
    fn a_broken_data_uri_is_refused() {
        assert!(decode_base64_payload("data:image/png;base64").is_err());
    }

    #[test]
    fn invalid_base64_is_refused() {
        assert!(decode_base64_payload("not base64!!").is_err());
    }

    #[test]
    fn magic_bytes_identify_the_formats_a_browser_opens_by_extension() {
        assert_eq!(sniff_mime_type(b"%PDF-1.7"), Some("application/pdf"));
        assert_eq!(sniff_mime_type(&[0x89, b'P', b'N', b'G', 0x0D]), Some("image/png"));
        assert_eq!(sniff_mime_type(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(sniff_mime_type(b"GIF89a"), Some("image/gif"));
    }

    #[test]
    fn unknown_bytes_are_not_guessed() {
        assert_eq!(sniff_mime_type(b"hello world"), None);
        assert_eq!(sniff_mime_type(b""), None);
    }

    #[test]
    fn a_nameless_upload_gets_the_detected_extension() {
        assert_eq!(with_extension("file", "image/png"), "file.png");
        assert_eq!(with_extension("file", "application/pdf"), "file.pdf");
    }

    #[test]
    fn an_existing_extension_is_left_alone() {
        // The regression this guards: appending to a name that already has an extension
        // produces `photo.png.png`.
        assert_eq!(with_extension("photo.png", "image/png"), "photo.png");
        assert_eq!(with_extension("report.pdf", "application/pdf"), "report.pdf");
        assert_eq!(with_extension("archive.tar.gz", "application/zip"), "archive.tar.gz");
    }

    #[test]
    fn a_short_dot_suffix_does_not_count_as_an_extension() {
        // `v1.2` is a name, not an extension; the TypeScript code used the same rule.
        assert_eq!(with_extension("v1.2", "image/png"), "v1.2.png");
    }

    #[test]
    fn a_type_with_no_known_extension_leaves_the_name_alone() {
        assert_eq!(with_extension("blob", "application/octet-stream"), "blob");
    }
}
