//! Writing and reading S3 objects.
//!
//! An S3 object is stored exactly like a bot upload: bytes in Telegram, one `files` row for
//! the metadata, and `file_parts` rows for the chunks. What differs is that the object has a
//! `bucket_id` and an `s3_key`, so it appears in the bucket listing and is addressable by
//! key.
//!
//! ## Why a PUT buffers the body
//!
//! Telegram's `sendDocument` needs a known length up front, and a part's size decides
//! whether it is compressed. The body is therefore read once and then split, rather than
//! streamed straight through. The size ceiling is `MAX_REQUEST_BODY_BYTES` (2 GB by
//! default), which is the same ceiling the TypeScript service enforced.
//!
//! ## Multipart is the path for anything large
//!
//! A client uploading a 500 MB object does not use a single PUT — it uses multipart, and
//! each part arrives as its own bounded request. That is why buffering a single PUT is
//! acceptable: the protocol provides the streaming path, and the S3 clients all use it.

use laravel::http::{Response, StatusCode};
use laravel::model::{create, update};
use uuid::Uuid;

use crate::models::file::File;
use crate::models::file_part::FilePart;
use crate::models::multipart_part::MultipartPart;
use crate::models::multipart_upload::{MultipartUpload, STATUS_ABORTED, STATUS_COMPLETED};
use crate::services::telegram::{BotPool, FileChunk};
use crate::support::compress::{Compression, maybe_compress_chunk};
use crate::support::crypto::sha256_hex;
use crate::support::xml::CompletePart;

/// Why a write or read failed.
#[derive(Debug)]
pub enum ObjectError {
    Database(String),
    Telegram(String),
    /// A completed part's etag does not match what the client listed.
    InvalidPart(String),
    /// The upload id is unknown or already finished.
    NoSuchUpload(String),
}

impl std::fmt::Display for ObjectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Database(message) => write!(f, "database error: {message}"),
            Self::Telegram(message) => write!(f, "telegram error: {message}"),
            Self::InvalidPart(message) => f.write_str(message),
            Self::NoSuchUpload(id) => write!(f, "no such upload: {id}"),
        }
    }
}

impl std::error::Error for ObjectError {}

/// The chunk size for S3 objects: 19 MiB, the largest a `getFile` can resolve.
const S3_CHUNK_SIZE_BYTES: u64 = 19 * 1024 * 1024;
/// Below this, compression is not attempted.
const S3_COMPRESSION_MIN_BYTES: u64 = 4096;

/// Stores an object's bytes, replacing any existing object at that key.
///
/// Replacement is a soft delete of the old row followed by an insert, not an update. The
/// partial unique index on `(bucket_id, s3_key)` covers only live rows, so the old row must
/// stop being live before the new one is inserted — an update would collide with itself.
pub async fn write_object(
    pool: &BotPool,
    organization_id: Uuid,
    bucket_id: Uuid,
    key: &str,
    body: &[u8],
    content_type: &str,
) -> Result<File, ObjectError> {
    let _ = organization_id;

    let etag = sha256_hex(body);

    // Upload the bytes first. If Telegram fails, no row is written, so a failed upload
    // leaves the bucket exactly as it was.
    let parts = upload_chunks(pool, body, key).await?;

    // Retire the previous object at this key, if any.
    update!(File::query()
        .filter(File::bucket_id.eq(bucket_id))
        .filter(File::s3_key.eq(key))
        .filter(File::is_deleted.eq(false)) {
        is_deleted: true,
    })
    .await
    .map_err(|e| ObjectError::Database(e.to_string()))?;

    let total: i64 = parts.iter().map(|p| p.size_bytes).sum();
    let part_count = parts.len() as i32;

    let file = create!(File {
        public_id: crate::support::crypto::random_token(16),
        bucket_id: bucket_id,
        s3_key: key,
        file_name: key.rsplit('/').next().unwrap_or(key),
        mime_type: content_type,
        size_bytes: total,
        file_type: "document",
        storage_chat_id: 0_i64,
        storage_message_id: parts.first().map(|p| p.storage_message_id).unwrap_or(0),
        telegram_file_id: parts.first().map(|p| p.telegram_file_id.clone()).unwrap_or_default(),
        telegram_file_unique_id: parts
            .first()
            .map(|p| p.telegram_file_unique_id.clone())
            .unwrap_or_default(),
        uploader_id: 0_i64,
        file_hash: Some(etag.clone()),
        storage_backend: Some("telegram"),
        part_count: Some(part_count),
        is_deleted: Some(false),
    })
    .await
    .map_err(|e| ObjectError::Database(e.to_string()))?;

    for part in &parts {
        create!(FilePart {
            file_id: file.id,
            part_number: part.part_number,
            telegram_file_id: &part.telegram_file_id,
            telegram_file_unique_id: &part.telegram_file_unique_id,
            storage_chat_id: 0_i64,
            storage_message_id: part.storage_message_id,
            size_bytes: part.size_bytes,
            stored_size_bytes: part.stored_size_bytes,
            compression_algorithm: part.compression_algorithm,
            etag: &part.etag,
        })
        .await
        .map_err(|e| ObjectError::Database(e.to_string()))?;
    }

    Ok(file)
}

/// One uploaded chunk, before it is written to the database.
struct UploadedChunk {
    part_number: i32,
    telegram_file_id: String,
    telegram_file_unique_id: String,
    storage_message_id: i64,
    size_bytes: i64,
    stored_size_bytes: i64,
    compression_algorithm: Option<&'static str>,
    etag: String,
}

/// Splits bytes into chunks and uploads each.
async fn upload_chunks(pool: &BotPool, body: &[u8], key: &str) -> Result<Vec<UploadedChunk>, ObjectError> {
    let mut chunks = Vec::new();
    let mut part_number = 0i32;

    // An empty object still needs one stored document, so every object is uniform.
    if body.is_empty() {
        let forwarded = pool
            .forward_to_storage(FileChunk::Bytes(Vec::new()), key, "document")
            .await
            .map_err(|e| ObjectError::Telegram(e.to_string()))?;

        return Ok(vec![UploadedChunk {
            part_number: 1,
            telegram_file_id: forwarded.telegram_file_id,
            telegram_file_unique_id: forwarded.telegram_file_unique_id,
            storage_message_id: forwarded.storage_message_id,
            size_bytes: 0,
            stored_size_bytes: 0,
            compression_algorithm: None,
            etag: sha256_hex(&[]),
        }]);
    }

    for chunk in body.chunks(S3_CHUNK_SIZE_BYTES as usize) {
        part_number += 1;

        let compressed = maybe_compress_chunk(chunk, true, S3_COMPRESSION_MIN_BYTES);

        let forwarded = pool
            .forward_to_storage(FileChunk::Bytes(compressed.bytes.clone()), key, "document")
            .await
            .map_err(|e| ObjectError::Telegram(e.to_string()))?;

        chunks.push(UploadedChunk {
            part_number,
            telegram_file_id: forwarded.telegram_file_id,
            telegram_file_unique_id: forwarded.telegram_file_unique_id,
            storage_message_id: forwarded.storage_message_id,
            size_bytes: chunk.len() as i64,
            stored_size_bytes: compressed.bytes.len() as i64,
            compression_algorithm: compressed.algorithm.as_db_value(),
            etag: sha256_hex(chunk),
        });
    }

    Ok(chunks)
}

/// Copies an existing object to a new key.
///
/// The bytes are not re-uploaded: the new `files` row and its `file_parts` rows point at the
/// same Telegram documents. That is correct because a `file_id` is not consumed by being
/// referenced, and it makes a copy of a large object instantaneous.
pub async fn copy_object(pool: &BotPool, bucket_id: Uuid, key: &str, source: &File) -> Result<File, ObjectError> {
    let _ = pool;

    let source_parts = FilePart::query()
        .filter(FilePart::file_id.eq(source.id))
        .order_by(FilePart::part_number.asc())
        .get()
        .await
        .map_err(|e| ObjectError::Database(e.to_string()))?;

    update!(File::query()
        .filter(File::bucket_id.eq(bucket_id))
        .filter(File::s3_key.eq(key))
        .filter(File::is_deleted.eq(false)) {
        is_deleted: true,
    })
    .await
    .map_err(|e| ObjectError::Database(e.to_string()))?;

    let file = create!(File {
        public_id: crate::support::crypto::random_token(16),
        bucket_id: bucket_id,
        s3_key: key,
        file_name: key.rsplit('/').next().unwrap_or(key),
        mime_type: &source.mime_type,
        size_bytes: source.size_bytes,
        file_type: "document",
        storage_chat_id: source.storage_chat_id,
        storage_message_id: source.storage_message_id,
        telegram_file_id: &source.telegram_file_id,
        telegram_file_unique_id: &source.telegram_file_unique_id,
        uploader_id: 0_i64,
        file_hash: source.file_hash.as_deref(),
        storage_backend: Some("telegram"),
        part_count: Some(source_parts.len() as i32),
        is_deleted: Some(false),
    })
    .await
    .map_err(|e| ObjectError::Database(e.to_string()))?;

    for part in &source_parts {
        create!(FilePart {
            file_id: file.id,
            part_number: part.part_number,
            telegram_file_id: &part.telegram_file_id,
            telegram_file_unique_id: &part.telegram_file_unique_id,
            storage_chat_id: part.storage_chat_id,
            storage_message_id: part.storage_message_id,
            size_bytes: part.size_bytes,
            stored_size_bytes: part.stored_size_bytes,
            compression_algorithm: part.compression_algorithm.as_deref(),
            etag: &part.etag,
        })
        .await
        .map_err(|e| ObjectError::Database(e.to_string()))?;
    }

    Ok(file)
}

/// Stores one multipart part and returns its etag.
///
/// A part is stored raw, not compressed: the client's etag is the MD5 of the part it sent,
/// and `CompleteMultipartUpload` compares that value. Compressing here would still work,
/// but it would mean the stored size and the client's expectation differ for no gain on
/// data the client is already choosing to split.
pub async fn store_part(pool: &BotPool, upload_id: &str, part_number: i32, body: &[u8]) -> Result<String, ObjectError> {
    // The part etag is the MD5 of the bytes the client sent, which is what
    // `CompleteMultipartUpload` compares against.
    let etag = {
        use md5::Digest as _;
        hex::encode(md5::Md5::digest(body))
    };

    let forwarded = pool
        .forward_to_storage(FileChunk::Bytes(body.to_vec()), "part", "document")
        .await
        .map_err(|e| ObjectError::Telegram(e.to_string()))?;

    // A re-uploaded part replaces the previous one for that number, which is what the S3
    // protocol requires: a retried part upload must not create two rows.
    MultipartPart::query()
        .filter(MultipartPart::upload_id.eq(upload_id))
        .filter(MultipartPart::part_number.eq(part_number))
        .delete()
        .await
        .map_err(|e| ObjectError::Database(e.to_string()))?;

    create!(MultipartPart {
        upload_id: upload_id,
        part_number: part_number,
        telegram_file_id: &forwarded.telegram_file_id,
        telegram_file_unique_id: &forwarded.telegram_file_unique_id,
        storage_message_id: forwarded.storage_message_id,
        size_bytes: body.len() as i64,
        etag: &etag,
    })
    .await
    .map_err(|e| ObjectError::Database(e.to_string()))?;

    Ok(etag)
}

/// Assembles the listed parts into an object and marks the upload complete.
pub async fn complete_multipart(
    pool: &BotPool,
    upload: &MultipartUpload,
    requested: &[CompletePart],
    key: &str,
) -> Result<String, ObjectError> {
    let stored = MultipartPart::query()
        .filter(MultipartPart::upload_id.eq(&upload.upload_id))
        .order_by(MultipartPart::part_number.asc())
        .get()
        .await
        .map_err(|e| ObjectError::Database(e.to_string()))?;

    if stored.is_empty() {
        return Err(ObjectError::InvalidPart(
            "No parts have been uploaded for this multipart upload.".to_owned(),
        ));
    }

    // The client's list decides the order and the membership. A part it lists that was
    // never uploaded, or whose etag disagrees, is refused: assembling the wrong bytes under
    // the right key is worse than failing.
    let mut ordered: Vec<&MultipartPart> = Vec::with_capacity(requested.len());

    for wanted in requested {
        let found = stored
            .iter()
            .find(|part| part.part_number == wanted.part_number)
            .ok_or_else(|| {
                ObjectError::InvalidPart(format!(
                    "Part {} was listed in CompleteMultipartUpload but was never uploaded.",
                    wanted.part_number
                ))
            })?;

        let normalized = wanted.etag.trim().trim_matches('"').to_lowercase();
        if !found.etag.eq_ignore_ascii_case(&normalized) {
            return Err(ObjectError::InvalidPart(format!(
                "The ETag for part {} does not match the uploaded part.",
                wanted.part_number
            )));
        }

        ordered.push(found);
    }

    // Parts must be listed in ascending order, which is what makes the assembled object
    // deterministic.
    let ascending = ordered.windows(2).all(|w| w[0].part_number < w[1].part_number);
    if !ascending {
        return Err(ObjectError::InvalidPart(
            "The parts you specified are not in ascending order.".to_owned(),
        ));
    }

    let total: i64 = ordered.iter().map(|p| p.size_bytes).sum();

    // A multipart upload replaces any existing object at the key.
    update!(File::query()
        .filter(File::bucket_id.eq(upload.bucket_id))
        .filter(File::s3_key.eq(key))
        .filter(File::is_deleted.eq(false)) {
        is_deleted: true,
    })
    .await
    .map_err(|e| ObjectError::Database(e.to_string()))?;

    let first = ordered[0];
    let etag =
        crate::support::crypto::sha256_hex(ordered.iter().map(|p| p.etag.as_str()).collect::<String>().as_bytes());

    let file = create!(File {
        public_id: crate::support::crypto::random_token(16),
        bucket_id: upload.bucket_id,
        s3_key: key,
        file_name: key.rsplit('/').next().unwrap_or(key),
        mime_type: upload.content_type.as_deref().unwrap_or("application/octet-stream"),
        size_bytes: total,
        file_type: "document",
        storage_chat_id: 0_i64,
        storage_message_id: first.storage_message_id,
        telegram_file_id: &first.telegram_file_id,
        telegram_file_unique_id: &first.telegram_file_unique_id,
        uploader_id: 0_i64,
        file_hash: Some(etag.clone()),
        storage_backend: Some("telegram"),
        multipart_upload_id: Some(upload.upload_id.clone()),
        part_count: Some(ordered.len() as i32),
        is_deleted: Some(false),
    })
    .await
    .map_err(|e| ObjectError::Database(e.to_string()))?;

    for part in &ordered {
        create!(FilePart {
            file_id: file.id,
            part_number: part.part_number,
            telegram_file_id: &part.telegram_file_id,
            telegram_file_unique_id: &part.telegram_file_unique_id,
            storage_chat_id: 0_i64,
            storage_message_id: part.storage_message_id,
            size_bytes: part.size_bytes,
            stored_size_bytes: part.size_bytes,
            compression_algorithm: None,
            etag: &part.etag,
        })
        .await
        .map_err(|e| ObjectError::Database(e.to_string()))?;
    }

    update!(MultipartUpload::query()
        .filter(MultipartUpload::upload_id.eq(&upload.upload_id)) {
        status: STATUS_COMPLETED,
    })
    .await
    .map_err(|e| ObjectError::Database(e.to_string()))?;

    // The part rows are protocol state and are no longer needed: the object has its own
    // `file_parts` rows now.
    MultipartPart::query()
        .filter(MultipartPart::upload_id.eq(&upload.upload_id))
        .delete()
        .await
        .map_err(|e| ObjectError::Database(e.to_string()))?;

    let _ = pool;

    Ok(etag)
}

/// Abandons a multipart upload, discarding its parts.
pub async fn abort_multipart(pool: &BotPool, bucket_id: Uuid, key: &str, upload_id: &str) -> Result<(), ObjectError> {
    let _ = (pool, bucket_id, key);

    MultipartPart::query()
        .filter(MultipartPart::upload_id.eq(upload_id))
        .delete()
        .await
        .map_err(|e| ObjectError::Database(e.to_string()))?;

    update!(MultipartUpload::query()
        .filter(MultipartUpload::upload_id.eq(upload_id)) {
        status: STATUS_ABORTED,
    })
    .await
    .map_err(|e| ObjectError::Database(e.to_string()))?;

    Ok(())
}

/// The compression algorithm for a stored part, as the reader needs it.
pub fn part_compression(stored: Option<&str>) -> Compression {
    Compression::from_db_value(stored)
}

/// Loads an object's stored parts in part order.
pub async fn object_parts(file: &File) -> Result<Vec<FilePart>, ObjectError> {
    FilePart::query()
        .filter(FilePart::file_id.eq(file.id))
        .order_by(FilePart::part_number.asc())
        .get()
        .await
        .map_err(|e| ObjectError::Database(e.to_string()))
}

/// Serves an object, honouring a `Range` header.
///
/// The whole body is assembled before it is returned rather than streamed, because the S3
/// route answers through the framework's `Response`, which takes a complete body. A range
/// request still avoids fetching parts it does not need, which is where the cost actually
/// is: the Telegram round-trip, not the copy.
pub async fn serve_object(
    context: &crate::services::s3::S3Context,
    bucket: &str,
    key: &str,
    file: &File,
    parts: &[FilePart],
    range_header: Option<&str>,
    etag: &str,
) -> Result<Response, ObjectError> {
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

    let total_size = file.size_bytes.max(0) as u64;
    let disposition = crate::support::disposition::content_disposition(
        if crate::support::disposition::should_render_inline(&file.mime_type) {
            "inline"
        } else {
            "attachment"
        },
        &file.file_name,
    );

    let range = crate::support::range::parse_range_header(range_header, total_size);

    let (body, status, content_range) = match range {
        crate::support::range::RangeSpec::Invalid => {
            let mut response = context.empty(StatusCode::RANGE_NOT_SATISFIABLE);
            response = response.with_header(
                "content-range",
                crate::support::range::unsatisfied_content_range(total_size),
            );
            return Ok(response);
        }
        crate::support::range::RangeSpec::Valid { start, end } => {
            let bytes = crate::services::storage::read_range(&context.pool, &sources, start, end)
                .await
                .map_err(|e| ObjectError::Telegram(e.to_string()))?;

            (
                bytes,
                StatusCode::PARTIAL_CONTENT,
                Some(crate::support::range::content_range(start, end, total_size)),
            )
        }
        crate::support::range::RangeSpec::None => {
            let bytes = crate::services::storage::read_range(&context.pool, &sources, 0, total_size.saturating_sub(1))
                .await
                .map_err(|e| ObjectError::Telegram(e.to_string()))?;

            (bytes, StatusCode::OK, None)
        }
    };

    let _ = (bucket, key);

    let length = body.len();
    let mut response = Response::new((status, body));

    for (name, value) in crate::http::s3_headers::base_headers(&context.request_id) {
        response = response.with_header(name, value);
    }

    response = response
        .with_header("content-type", file.mime_type.clone())
        .with_header("content-length", length.to_string())
        .with_header("etag", format!("\"{etag}\""))
        .with_header("accept-ranges", "bytes")
        .with_header("content-disposition", disposition);

    if let Some(content_range) = content_range {
        response = response.with_header("content-range", content_range);
    }

    Ok(response)
}
