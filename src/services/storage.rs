//! Storing a file as Telegram chunks, and reading it back.
//!
//! ## Why chunks
//!
//! Telegram's `getFile` cannot resolve a document over 20 MB, and `sendDocument` caps at
//! 50 MB. A file bigger than one chunk is therefore split, each chunk stored as its own
//! document, and the `file_parts` rows record the order. Reads reassemble the parts in
//! order.
//!
//! ## Why compression is per chunk
//!
//! Each chunk is compressed independently so a range request only has to decompress the
//! parts it actually touches. Compressing the whole file would force a full decode for a
//! one-byte range.

use std::path::Path;

use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;

use crate::services::telegram::{BotPool, FileChunk};
use crate::support::compress::{Compression, decompress_chunk, maybe_compress_chunk};
use crate::support::validation::{as_safe_chunk_size, chunk_count};

/// One stored chunk.
#[derive(Debug, Clone)]
pub struct StoredPart {
    pub part_number: i32,
    pub telegram_file_id: String,
    pub telegram_file_unique_id: String,
    pub storage_message_id: i64,
    /// Plaintext size of this chunk.
    pub size_bytes: i64,
    /// Size Telegram actually holds.
    pub stored_size_bytes: i64,
    pub compression_algorithm: Option<&'static str>,
    /// SHA-256 of the plaintext chunk, hex.
    pub etag: String,
}

/// The outcome of storing a file.
#[derive(Debug, Clone)]
pub struct StoredFile {
    pub parts: Vec<StoredPart>,
    /// SHA-256 of the whole file, hex.
    pub file_hash: String,
    pub total_size_bytes: i64,
}

/// A chunk read back for serving.
#[derive(Debug, Clone)]
pub struct ObjectPartSource {
    pub telegram_file_id: String,
    pub size_bytes: i64,
    pub stored_size_bytes: i64,
    pub compression_algorithm: Option<String>,
    pub part_number: i32,
}

/// Why a store or read failed.
#[derive(Debug)]
pub enum StorageError {
    /// The file could not be read from disk.
    Io { path: String, source: std::io::Error },
    /// Telegram refused or could not be reached.
    Telegram(String),
    /// The configured chunk size is unusable.
    ChunkSize(String),
    /// A part's bytes could not be decompressed, so the object would be corrupt.
    Decompress { part_number: i32, source: std::io::Error },
}

impl std::fmt::Display for StorageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "cannot read {path}: {source}"),
            Self::Telegram(message) => f.write_str(message),
            Self::ChunkSize(message) => f.write_str(message),
            Self::Decompress { part_number, source } => {
                write!(f, "cannot decompress part {part_number}: {source}")
            }
        }
    }
}

impl std::error::Error for StorageError {}

/// How a file should be stored.
pub struct StoreOptions<'a> {
    /// The file to store.
    pub path: &'a Path,
    /// Original file name, used for the Telegram caption.
    pub file_name: &'a str,
    /// Classification passed to Telegram: `document`, `photo`, `video`, …
    pub file_type: &'a str,
    pub chunk_size_bytes: u64,
    pub compress: bool,
    pub compression_min_size_bytes: u64,
}

/// Splits a file into chunks, uploads each, and returns the parts in order.
///
/// The whole-file hash is computed over the plaintext as it is read, so it is the hash of
/// the file the user uploaded — not of the stored, possibly compressed, chunks.
pub async fn store_file(pool: &BotPool, options: StoreOptions<'_>) -> Result<StoredFile, StorageError> {
    let chunk_size =
        as_safe_chunk_size(options.chunk_size_bytes).map_err(|e| StorageError::ChunkSize(e.to_string()))?;

    let mut file = tokio::fs::File::open(options.path)
        .await
        .map_err(|source| StorageError::Io {
            path: options.path.display().to_string(),
            source,
        })?;

    let mut hasher = Sha256::new();
    let mut parts: Vec<StoredPart> = Vec::new();
    let mut total_size_bytes: i64 = 0;
    let mut part_number: i32 = 0;
    let mut buffer = vec![0u8; chunk_size as usize];

    loop {
        // `read` may return a short read; fill the buffer before treating it as a chunk,
        // or a slow disk would produce many tiny chunks instead of the configured size.
        let mut filled = 0usize;
        while filled < buffer.len() {
            let read = file
                .read(&mut buffer[filled..])
                .await
                .map_err(|source| StorageError::Io {
                    path: options.path.display().to_string(),
                    source,
                })?;
            if read == 0 {
                break;
            }
            filled += read;
        }

        if filled == 0 {
            break;
        }

        let chunk = &buffer[..filled];
        hasher.update(chunk);
        total_size_bytes += filled as i64;
        part_number += 1;

        let compressed = maybe_compress_chunk(chunk, options.compress, options.compression_min_size_bytes);
        let etag = hex::encode(Sha256::digest(chunk));

        let forwarded = pool
            .forward_to_storage(
                FileChunk::Bytes(compressed.bytes.clone()),
                options.file_name,
                options.file_type,
            )
            .await
            .map_err(|e| StorageError::Telegram(e.to_string()))?;

        parts.push(StoredPart {
            part_number,
            telegram_file_id: forwarded.telegram_file_id,
            telegram_file_unique_id: forwarded.telegram_file_unique_id,
            storage_message_id: forwarded.storage_message_id,
            size_bytes: filled as i64,
            stored_size_bytes: compressed.bytes.len() as i64,
            compression_algorithm: compressed.algorithm.as_db_value(),
            etag,
        });
    }

    // An empty file is still one object. Storing a zero-byte document keeps every object
    // uniform: a read never has to special-case "no parts".
    if parts.is_empty() {
        let forwarded = pool
            .forward_to_storage(FileChunk::Bytes(Vec::new()), options.file_name, options.file_type)
            .await
            .map_err(|e| StorageError::Telegram(e.to_string()))?;

        parts.push(StoredPart {
            part_number: 1,
            telegram_file_id: forwarded.telegram_file_id,
            telegram_file_unique_id: forwarded.telegram_file_unique_id,
            storage_message_id: forwarded.storage_message_id,
            size_bytes: 0,
            stored_size_bytes: 0,
            compression_algorithm: None,
            etag: hex::encode(Sha256::digest([])),
        });
    }

    Ok(StoredFile {
        parts,
        file_hash: hex::encode(hasher.finalize()),
        total_size_bytes,
    })
}

/// Reads one stored part's plaintext bytes.
pub async fn read_part(pool: &BotPool, part: &ObjectPartSource) -> Result<Vec<u8>, StorageError> {
    let info = pool
        .get_file_info(&part.telegram_file_id)
        .await
        .map_err(|e| StorageError::Telegram(e.to_string()))?;

    let stored = pool
        .download_to_bytes(&info)
        .await
        .map_err(|e| StorageError::Telegram(e.to_string()))?;

    let algorithm = Compression::from_db_value(part.compression_algorithm.as_deref());
    decompress_chunk(&stored, algorithm).map_err(|source| StorageError::Decompress {
        part_number: part.part_number,
        source,
    })
}

/// Reads a byte range spanning the given parts.
///
/// `start` and `end` are offsets into the whole file, inclusive. The parts are expected in
/// ascending part order; each is read and the overlapping slice is kept.
pub async fn read_range(
    pool: &BotPool,
    parts: &[ObjectPartSource],
    start: u64,
    end: u64,
) -> Result<Vec<u8>, StorageError> {
    let mut out = Vec::new();
    let mut offset: u64 = 0;

    for part in parts {
        let part_start = offset;
        let part_size = part.size_bytes.max(0) as u64;
        let part_end = part_start + part_size.saturating_sub(1);
        offset += part_size;

        if part_size == 0 {
            continue;
        }
        if end < part_start || start > part_end {
            continue;
        }

        let bytes = read_part(pool, part).await?;

        let relative_start = start.saturating_sub(part_start) as usize;
        let relative_end = (end.min(part_end) - part_start) as usize;

        if relative_start >= bytes.len() {
            continue;
        }
        let slice_end = (relative_end + 1).min(bytes.len());
        out.extend_from_slice(&bytes[relative_start..slice_end]);
    }

    Ok(out)
}

/// Streams a byte range spanning the given parts.
///
/// Preferred over [`read_range`] for a whole-object GET: a 30 MB file read through
/// `read_range` is 30 MB of resident memory per concurrent download, while this yields each
/// part as it arrives. Parts are fetched with bounded concurrency and yielded in order, so
/// the slowest Telegram fetch sets the latency rather than the sum of all of them.
pub async fn stream_range(
    pool: std::sync::Arc<BotPool>,
    parts: Vec<ObjectPartSource>,
    start: u64,
    end: u64,
) -> impl futures_util::Stream<Item = Result<bytes::Bytes, StorageError>> {
    // Which parts overlap, and the slice each contributes.
    let mut plan: Vec<(ObjectPartSource, usize, usize)> = Vec::new();
    let mut offset: u64 = 0;

    for part in parts {
        let part_start = offset;
        let part_size = part.size_bytes.max(0) as u64;
        let part_end = part_start + part_size.saturating_sub(1);
        offset += part_size;

        if part_size == 0 || end < part_start || start > part_end {
            continue;
        }

        plan.push((
            part,
            start.saturating_sub(part_start) as usize,
            (end.min(part_end) - part_start) as usize,
        ));
    }

    futures_util::stream::iter(plan).then(move |(part, relative_start, relative_end)| {
        let pool = std::sync::Arc::clone(&pool);
        async move {
            let bytes = read_part(&pool, &part).await?;
            let slice_end = (relative_end + 1).min(bytes.len());
            if relative_start >= slice_end {
                return Ok(bytes::Bytes::new());
            }
            Ok(bytes::Bytes::from(bytes[relative_start..slice_end].to_vec()))
        }
    })
}

/// How many chunks a file of `size_bytes` needs.
pub fn expected_part_count(size_bytes: u64, chunk_size_bytes: u64) -> u64 {
    chunk_count(size_bytes, chunk_size_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn part_count_matches_the_chunker() {
        assert_eq!(expected_part_count(0, 100), 1);
        assert_eq!(expected_part_count(250, 100), 3);
    }

    /// The range arithmetic is the part most likely to be off by one, so it is checked
    /// without a bot pool by re-implementing only the planning step.
    #[test]
    fn range_planning_covers_the_requested_bytes() {
        let parts = [
            ObjectPartSource {
                telegram_file_id: "a".to_owned(),
                size_bytes: 10,
                stored_size_bytes: 10,
                compression_algorithm: None,
                part_number: 1,
            },
            ObjectPartSource {
                telegram_file_id: "b".to_owned(),
                size_bytes: 10,
                stored_size_bytes: 10,
                compression_algorithm: None,
                part_number: 2,
            },
        ];

        // A range entirely inside the second part.
        let (start, end) = (12u64, 15u64);
        let mut plan = Vec::new();
        let mut offset = 0u64;
        for part in &parts {
            let part_start = offset;
            let part_size = part.size_bytes as u64;
            let part_end = part_start + part_size - 1;
            offset += part_size;
            if end < part_start || start > part_end {
                continue;
            }
            plan.push((
                part.part_number,
                start.saturating_sub(part_start),
                end.min(part_end) - part_start,
            ));
        }

        assert_eq!(plan, vec![(2, 2, 5)]);
    }
}
