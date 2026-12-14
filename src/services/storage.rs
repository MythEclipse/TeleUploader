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

/// How many parts a streaming read fetches ahead at once.
///
/// Bounded so a single download cannot hold an unbounded number of decompressed chunks in
/// memory: at the 19 MiB chunk limit this is at most ~76 MiB in flight, and the bot pool's
/// per-bot semaphore bounds the real concurrency again.
const STREAM_CONCURRENCY: usize = 4;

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

/// Fill one chunk across short reads. Freezing transfers the allocation to the uploader.
async fn read_chunk(reader: &mut (impl tokio::io::AsyncRead + Unpin), size: u64) -> std::io::Result<bytes::Bytes> {
    let mut limited = reader.take(size);
    let mut buffer = bytes::BytesMut::with_capacity(size as usize);
    while limited.limit() > 0 && limited.read_buf(&mut buffer).await? != 0 {}
    Ok(buffer.freeze())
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
    loop {
        let chunk = read_chunk(&mut file, chunk_size)
            .await
            .map_err(|source| StorageError::Io {
                path: options.path.display().to_string(),
                source,
            })?;
        let filled = chunk.len();
        if filled == 0 {
            break;
        }

        hasher.update(&chunk);
        total_size_bytes += filled as i64;
        part_number += 1;

        let etag = hex::encode(Sha256::digest(&chunk));
        let compressed = maybe_compress_chunk(chunk, options.compress, options.compression_min_size_bytes);
        let stored_size_bytes = compressed.bytes.len() as i64;

        let forwarded = pool
            .forward_to_storage(FileChunk::Bytes(compressed.bytes), options.file_name, options.file_type)
            .await
            .map_err(|e| StorageError::Telegram(e.to_string()))?;

        parts.push(StoredPart {
            part_number,
            telegram_file_id: forwarded.telegram_file_id,
            telegram_file_unique_id: forwarded.telegram_file_unique_id,
            storage_message_id: forwarded.storage_message_id,
            size_bytes: filled as i64,
            stored_size_bytes,
            compression_algorithm: compressed.algorithm.as_db_value(),
            etag,
        });
        if filled < chunk_size as usize {
            break;
        }
    }

    // An empty file is still one object. Storing a zero-byte document keeps every object
    // uniform: a read never has to special-case "no parts".
    if parts.is_empty() {
        let forwarded = pool
            .forward_to_storage(
                FileChunk::Bytes(bytes::Bytes::new()),
                options.file_name,
                options.file_type,
            )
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
    decompress_chunk(stored, algorithm).map_err(|source| StorageError::Decompress {
        part_number: part.part_number,
        source,
    })
}

/// The slice of a part that the file range `[start, end]` selects.
///
/// Returns inclusive offsets within the part, or `None` when the range misses it. Both the
/// buffered and the streaming reader plan through this one function so they cannot drift
/// apart; an off-by-one here silently truncates or duplicates bytes at a chunk boundary.
fn overlap(part_start: u64, part_size: u64, start: u64, end: u64) -> Option<(usize, usize)> {
    if part_size == 0 {
        return None;
    }

    let part_end = part_start + part_size - 1;
    if end < part_start || start > part_end {
        return None;
    }

    Some((
        start.saturating_sub(part_start) as usize,
        (end.min(part_end) - part_start) as usize,
    ))
}

/// Reads a slice of one part, asking Telegram only for the bytes it can address.
///
/// A raw part's stored bytes are its plaintext bytes, so a slice inside it is a byte range
/// Telegram can serve directly — a seek into a video reads a few kilobytes instead of a
/// whole 19 MiB chunk. A gzip part has no such mapping (the decoder needs the stream from
/// its first byte), so the chunk is fetched, decoded, and then sliced.
async fn read_part_slice(
    pool: &BotPool,
    part: &ObjectPartSource,
    start: usize,
    end: usize,
) -> Result<Vec<u8>, StorageError> {
    let algorithm = Compression::from_db_value(part.compression_algorithm.as_deref());
    let length = end.saturating_sub(start) + 1;
    let part_size = part.size_bytes.max(0) as usize;

    // A slice that is not the whole part is worth addressing directly; one that is the whole
    // part would save nothing and cost an extra header.
    if algorithm == Compression::None && (start > 0 || length < part_size) {
        let info = pool
            .get_file_info(&part.telegram_file_id)
            .await
            .map_err(|e| StorageError::Telegram(e.to_string()))?;

        match pool.download_byte_range(&info, start as u64, length as u64).await {
            Ok(bytes) => return Ok(bytes),
            // A row can outlive the bytes Telegram actually holds, so a range the record
            // says exists can be refused. Falling back to the whole part and slicing is
            // what the reader did before ranged reads existed, and it still recovers a
            // part whose stored size is understated.
            Err(error) => {
                tracing::debug!(
                    part_number = part.part_number,
                    %error,
                    "ranged telegram read failed; falling back to the whole part"
                );
            }
        }
    }

    let bytes = read_part(pool, part).await?;
    let slice_end = (end + 1).min(bytes.len());
    if start == 0 && slice_end == bytes.len() {
        return Ok(bytes);
    }
    if start >= slice_end {
        return Ok(Vec::new());
    }

    Ok(bytes[start..slice_end].to_vec())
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
        let part_size = part.size_bytes.max(0) as u64;
        let part_start = offset;
        offset += part_size;

        let Some((relative_start, relative_end)) = overlap(part_start, part_size, start, end) else {
            continue;
        };

        out.extend_from_slice(&read_part_slice(pool, part, relative_start, relative_end).await?);
    }

    Ok(out)
}

/// Streams a byte range spanning the given parts.
///
/// Preferred over [`read_range`] for a whole-object GET: a 30 MB file read through
/// `read_range` is 30 MB of resident memory per concurrent download, while this yields each
/// part as it arrives. Parts are fetched with bounded concurrency and yielded in order, so
/// the slowest Telegram fetch in a window sets the latency rather than the sum of all of them.
///
/// The pool is taken by value because the returned stream must own it: the response body
/// outlives the handler that built it. `BotPool` is cheap to clone and every clone shares the
/// same bots, semaphores and file-info cache.
pub fn stream_range(
    pool: BotPool,
    parts: Vec<ObjectPartSource>,
    start: u64,
    end: u64,
) -> impl futures_util::Stream<Item = Result<bytes::Bytes, StorageError>> {
    // Which parts overlap, and the slice each contributes.
    let mut plan: Vec<(ObjectPartSource, usize, usize)> = Vec::new();
    let mut offset: u64 = 0;

    for part in parts {
        let part_size = part.size_bytes.max(0) as u64;
        let part_start = offset;
        offset += part_size;

        if let Some((relative_start, relative_end)) = overlap(part_start, part_size, start, end) {
            plan.push((part, relative_start, relative_end));
        }
    }

    futures_util::stream::iter(plan)
        .map(move |(part, relative_start, relative_end)| {
            let pool = pool.clone();
            async move {
                let bytes = read_part_slice(&pool, &part, relative_start, relative_end).await?;
                Ok(bytes::Bytes::from(bytes))
            }
        })
        .buffered(STREAM_CONCURRENCY)
}

/// How many chunks a file of `size_bytes` needs.
pub fn expected_part_count(size_bytes: u64, chunk_size_bytes: u64) -> u64 {
    chunk_count(size_bytes, chunk_size_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn short_reads_fill_chunks_without_crossing_boundaries() {
        let mut source = (&b"ab"[..]).chain(&b"cdefghi"[..]);
        assert_eq!(read_chunk(&mut source, 4).await.unwrap(), "abcd");
        assert_eq!(read_chunk(&mut source, 4).await.unwrap(), "efgh");
        assert_eq!(read_chunk(&mut source, 4).await.unwrap(), "i");
        assert!(read_chunk(&mut source, 4).await.unwrap().is_empty());
    }

    #[test]
    fn part_count_matches_the_chunker() {
        assert_eq!(expected_part_count(0, 100), 1);
        assert_eq!(expected_part_count(250, 100), 3);
    }

    /// The range arithmetic is what decides which bytes each part contributes, so an
    /// off-by-one here truncates or repeats data at a chunk boundary. Two 10-byte parts:
    /// `a` holds 0..=9 and `b` holds 10..=19.
    #[test]
    fn overlap_selects_the_bytes_a_range_needs() {
        // A range entirely inside the second part.
        assert_eq!(overlap(10, 10, 12, 15), Some((2, 5)));
        // A range that starts in one part and ends in the next.
        assert_eq!(overlap(0, 10, 8, 12), Some((8, 9)));
        assert_eq!(overlap(10, 10, 8, 12), Some((0, 2)));
        // A whole-part read reaches its last byte.
        assert_eq!(overlap(10, 10, 10, 19), Some((0, 9)));
        // A range past the end selects nothing.
        assert_eq!(overlap(10, 10, 20, 30), None);
        // An empty part contributes nothing, even when the range points at it.
        assert_eq!(overlap(0, 0, 0, 0), None);
    }
}
