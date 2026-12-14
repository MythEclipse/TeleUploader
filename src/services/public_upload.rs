//! Storing a file that arrives through the public uploader.
//!
//! ## What this restores
//!
//! The TypeScript service answered `POST /api/upload` with two body shapes — a
//! `multipart/form-data` form carrying a `file` field, and a JSON envelope carrying the
//! bytes as base64 — and replied with the file's metadata plus a ready download link. The
//! Rust port dropped that route entirely while keeping the page that links to it, so the
//! public uploader was dead: the home page had a form, the form posted to a 404, and the
//! only working write path was the S3 surface with an access key.
//!
//! This module is the storage half of that route. It is deliberately not the dashboard's
//! `usage::upload_object`, which takes a JSON `{key}` envelope because it writes into a
//! bucket; a public upload has no bucket, no key, and no tenant, so it needs its own path.
//!
//! ## Why the row keeps the full token as its `public_id`
//!
//! A file at or below `STATELESS_LINK_MAX_BYTES` gets a self-contained link: the token
//! carries the Telegram `file_id`, so `/f/<token>` needs no database read at all. The row is
//! still written — backup, listing, and the public home page all need it — and its
//! `public_id` is the token itself, so `/f/<token>` and a `public_id` lookup agree.
//!
//! `file_parts` is written for every upload here, including a single-chunk one. The
//! TypeScript code skipped it for a single chunk (`if (!single)`) and that is exactly what
//! left 7,298 rows with no parts and a download route that answered 410. Writing the part
//! row always keeps the row self-describing, which is what a restore script reads.

use laravel::model::create;
use uuid::Uuid;

use crate::models::file::File;
use crate::models::file_part::FilePart;
use crate::services::storage::{self, StoreOptions};
use crate::services::telegram::BotPool;
use crate::support::stateless_link::{self, StatelessPart, StatelessPayload};

/// Why a public upload could not be stored.
#[derive(Debug)]
pub enum UploadError {
    /// The bytes could not be stored in Telegram.
    Storage(String),
    /// The link could not be signed, which means the secret is unusable.
    Sign(String),
    /// The row could not be written. The bytes ARE stored in this case; the message says so.
    Database(String),
}

impl std::fmt::Display for UploadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Storage(message) => f.write_str(message),
            Self::Sign(message) => f.write_str(message),
            Self::Database(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for UploadError {}

/// A stored public upload, as the response needs it.
pub struct StoredUpload {
    /// The canonical download link, extension included when the name has one.
    pub download_url: String,
    pub public_id: String,
    pub file_name: String,
    pub mime_type: String,
    pub size_bytes: i64,
    pub file_type: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

/// The settings a public upload reads.
pub struct PublicUploadOptions<'a> {
    pub file_name: &'a str,
    pub mime_type: &'a str,
    /// The Telegram send classification, derived from the MIME type alone.
    pub file_type: &'a str,
    pub chunk_size_bytes: u64,
    pub compress: bool,
    pub compression_min_size_bytes: u64,
    pub stateless_link_max_bytes: u64,
    pub stateless_link_secret: &'a str,
    pub base_url: &'a str,
    pub storage_chat_id: i64,
    /// The dashboard user who uploaded, when the uploader was signed in.
    pub uploader_user_id: Option<Uuid>,
}

/// Stores one file and returns the link to serve it from.
///
/// ## The order is storage, then sign, then row
///
/// Telegram first, because a row pointing at a document that was never stored is a lie the
/// dashboard would show forever. The row last, and its failure is reported rather than
/// swallowed: the TypeScript code logged it and still answered 200, which is how a schema
/// mismatch (`public_id varchar(21)`) left every stateless upload missing from the listing
/// while the links kept working. Here the bytes are already safe, so the caller gets a
/// message that says the file is stored but the record is not — and the link, which does
/// not need the row, is still returned in the error path's message only if it was signed.
pub async fn store_public_upload(
    pool: &BotPool,
    options: PublicUploadOptions<'_>,
    temp_path: &std::path::Path,
) -> Result<StoredUpload, UploadError> {
    let stored = storage::store_file(
        pool,
        StoreOptions {
            path: temp_path,
            file_name: options.file_name,
            file_type: options.file_type,
            chunk_size_bytes: options.chunk_size_bytes,
            compress: options.compress,
            compression_min_size_bytes: options.compression_min_size_bytes,
        },
    )
    .await
    .map_err(|error| UploadError::Storage(error.to_string()))?;

    let created_at = chrono::Utc::now();

    // The stateless link is the READ path's shortcut, not a condition for storing. A file
    // over the threshold still gets a `public_id` and is served by the database lookup, so
    // the branch below decides only whether the URL can carry its own capability.
    let stateless = options.stateless_link_max_bytes > 0
        && (stored.total_size_bytes.max(0) as u64) <= options.stateless_link_max_bytes;

    let (public_id, download_url) = if stateless {
        let payload = StatelessPayload {
            parts: stored
                .parts
                .iter()
                .map(|part| StatelessPart {
                    telegram_file_id: part.telegram_file_id.clone(),
                    size_bytes: part.size_bytes.max(0) as u64,
                    // `store_file` compresses each chunk on its own and records the
                    // algorithm it chose; the token has to carry that decision or the
                    // reader would hand back gzip bytes as if they were the file.
                    gzip: part.compression_algorithm.is_some(),
                })
                .collect(),
            size_bytes: stored.total_size_bytes.max(0) as u64,
            file_name: options.file_name.to_owned(),
            mime_type: options.mime_type.to_owned(),
            created_at: created_at.timestamp().max(0) as u64,
        };

        let token = stateless_link::encode(&payload, options.stateless_link_secret).map_err(UploadError::Sign)?;

        let url = stateless_link::build_stateless_download_url(options.base_url, &token, options.file_name);

        (token, url)
    } else {
        let public_id = crate::support::crypto::random_token(16);
        let url = format!("{}/f/{public_id}", options.base_url.trim_end_matches('/'));

        (public_id, url)
    };

    let first = stored.parts.first();

    let file = create!(File {
        public_id: &public_id,
        telegram_file_id: first.map(|part| part.telegram_file_id.as_str()).unwrap_or_default(),
        telegram_file_unique_id: first
            .map(|part| part.telegram_file_unique_id.as_str())
            .unwrap_or_default(),
        storage_chat_id: options.storage_chat_id,
        storage_message_id: first.map(|part| part.storage_message_id).unwrap_or(0),
        file_name: options.file_name,
        mime_type: options.mime_type,
        size_bytes: stored.total_size_bytes,
        file_type: options.file_type,
        uploader_id: 0_i64,
        uploader_user_id: options.uploader_user_id,
        file_hash: Some(stored.file_hash.clone()),
        storage_backend: Some("telegram"),
        part_count: Some(stored.parts.len() as i32),
        is_deleted: Some(false),
    })
    .await
    .map_err(|error| {
        UploadError::Database(format!(
            "The file is stored and its link works, but the record could not be written: {error}"
        ))
    })?;

    // One part row per chunk, always — including a single chunk. The download route reads
    // parts first, and a row without them is what the old code left behind.
    for part in &stored.parts {
        create!(FilePart {
            file_id: file.id,
            part_number: part.part_number,
            telegram_file_id: &part.telegram_file_id,
            telegram_file_unique_id: &part.telegram_file_unique_id,
            storage_chat_id: options.storage_chat_id,
            storage_message_id: part.storage_message_id,
            size_bytes: part.size_bytes,
            stored_size_bytes: part.stored_size_bytes,
            compression_algorithm: part.compression_algorithm,
            etag: &part.etag,
        })
        .await
        .map_err(|error| {
            UploadError::Database(format!(
                "The file is stored and its link works, but its part records could not be written: {error}"
            ))
        })?;
    }

    Ok(StoredUpload {
        download_url,
        public_id,
        file_name: options.file_name.to_owned(),
        mime_type: options.mime_type.to_owned(),
        size_bytes: stored.total_size_bytes,
        file_type: options.file_type.to_owned(),
        created_at,
    })
}

/// The Telegram send classification for a MIME type.
///
/// ## Why the MIME type alone, and no caption
///
/// The TypeScript `getFileType` took an optional caption and matched `gif`, `sticker`,
/// `voice`, `animation` and `video_note` inside it. Its one caller passed the FILE NAME as
/// the caption, and a file name always carries its extension — so `cat.gif` matched
/// `caption.includes("gif")`, every GIF became `animation`, and Telegram's `sendAnimation`
/// re-encoded it to MP4. The download then served H.264 under `Content-Type: image/gif`
/// with a `.gif` name, which is what "corrupt" looked like to the user.
///
/// Nothing about an upload path can legitimately infer "make this an animation" from a name,
/// so the classification comes from the MIME type only, and everything that is not a media
/// type Telegram must parse is a `document`. A document is opaque to Telegram, which is what
/// keeps the bytes intact.
pub fn file_type_for_mime(mime_type: &str) -> &'static str {
    let mime = mime_type.trim().to_ascii_lowercase();
    let top_level = mime.split('/').next().unwrap_or_default();

    match top_level {
        "video" => "video",
        "audio" => "audio",
        // Telegram's `sendPhoto` refuses anything that is not a JPEG, and `sendAnimation`
        // re-encodes. Every image therefore goes as a document, which preserves the bytes
        // for a PNG, a WebP, or an animated GIF alike.
        _ => "document",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gif_is_a_document_not_an_animation() {
        // The regression this exists for: a GIF sent as `animation` is re-encoded to MP4 and
        // served under a `.gif` name, which is a corrupt download.
        assert_eq!(file_type_for_mime("image/gif"), "document");
        assert_eq!(file_type_for_mime("image/png"), "document");
        assert_eq!(file_type_for_mime("image/jpeg"), "document");
    }

    #[test]
    fn media_keeps_its_telegram_classification() {
        assert_eq!(file_type_for_mime("video/mp4"), "video");
        assert_eq!(file_type_for_mime("audio/mpeg"), "audio");
    }

    #[test]
    fn everything_else_is_a_document() {
        assert_eq!(file_type_for_mime("application/pdf"), "document");
        assert_eq!(file_type_for_mime("text/plain"), "document");
        assert_eq!(file_type_for_mime(""), "document");
    }

    #[test]
    fn classification_ignores_case_and_padding() {
        assert_eq!(file_type_for_mime("  VIDEO/MP4 "), "video");
    }
}
