//! Chunk-size validation.
//!
//! Telegram's `getFile` cannot resolve a document larger than 20 MB, and every chunk of a
//! chunked upload is fetched back through `getFile`. A chunk at or above that limit would
//! store bytes that can never be downloaded again — the upload succeeds, the row exists,
//! and every read fails. The limit is therefore enforced at the boundary, not trusted from
//! configuration.

/// The largest chunk a stored part may hold: 19 MiB, leaving margin under Telegram's 20 MB.
pub const TELEGRAM_CHUNK_SIZE_MAX_BYTES: u64 = 19 * 1024 * 1024;

/// Why a chunk size was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChunkSizeError {
    NotPositive,
    TooLarge { requested: u64, maximum: u64 },
}

impl std::fmt::Display for ChunkSizeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotPositive => f.write_str("Invalid Telegram chunk size"),
            Self::TooLarge { requested, maximum } => write!(
                f,
                "Telegram chunk size {requested} exceeds the maximum allowed part size {maximum} bytes ({} MB). \
                 Telegram getFile cannot download files larger than 20 MB, so such parts would be undownloadable.",
                maximum / (1024 * 1024)
            ),
        }
    }
}

impl std::error::Error for ChunkSizeError {}

/// Validates a chunk size, returning it when it is usable.
pub fn as_safe_chunk_size(chunk_size_bytes: u64) -> Result<u64, ChunkSizeError> {
    if chunk_size_bytes == 0 {
        return Err(ChunkSizeError::NotPositive);
    }
    if chunk_size_bytes > TELEGRAM_CHUNK_SIZE_MAX_BYTES {
        return Err(ChunkSizeError::TooLarge {
            requested: chunk_size_bytes,
            maximum: TELEGRAM_CHUNK_SIZE_MAX_BYTES,
        });
    }
    Ok(chunk_size_bytes)
}

/// The chunk size to use, clamped rather than refused.
///
/// Used where a bad configured value should degrade to the maximum instead of stopping the
/// service: an operator who sets a chunk size too high gets the largest working value, and
/// a warning in the log, rather than a process that refuses to store anything.
pub fn clamp_chunk_size(chunk_size_bytes: u64) -> u64 {
    if chunk_size_bytes == 0 {
        TELEGRAM_CHUNK_SIZE_MAX_BYTES
    } else {
        chunk_size_bytes.min(TELEGRAM_CHUNK_SIZE_MAX_BYTES)
    }
}

/// The number of chunks a file of `size_bytes` will occupy.
///
/// Returns 1 for an empty file, which is still one document: an empty object exists and
/// must be storable.
pub fn chunk_count(size_bytes: u64, chunk_size_bytes: u64) -> u64 {
    if size_bytes == 0 || chunk_size_bytes == 0 {
        return 1;
    }
    size_bytes.div_ceil(chunk_size_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_a_positive_size_within_the_limit() {
        assert_eq!(as_safe_chunk_size(1024).unwrap(), 1024);
        assert_eq!(
            as_safe_chunk_size(TELEGRAM_CHUNK_SIZE_MAX_BYTES).unwrap(),
            TELEGRAM_CHUNK_SIZE_MAX_BYTES
        );
    }

    #[test]
    fn refuses_zero() {
        assert_eq!(as_safe_chunk_size(0), Err(ChunkSizeError::NotPositive));
    }

    #[test]
    fn refuses_one_byte_over_the_limit() {
        let requested = TELEGRAM_CHUNK_SIZE_MAX_BYTES + 1;
        assert!(matches!(
            as_safe_chunk_size(requested),
            Err(ChunkSizeError::TooLarge { .. })
        ));
    }

    #[test]
    fn clamping_degrades_instead_of_failing() {
        assert_eq!(clamp_chunk_size(0), TELEGRAM_CHUNK_SIZE_MAX_BYTES);
        assert_eq!(clamp_chunk_size(u64::MAX), TELEGRAM_CHUNK_SIZE_MAX_BYTES);
        assert_eq!(clamp_chunk_size(1024), 1024);
    }

    #[test]
    fn chunk_count_rounds_up_and_handles_empty() {
        assert_eq!(chunk_count(0, 100), 1);
        assert_eq!(chunk_count(100, 100), 1);
        assert_eq!(chunk_count(101, 100), 2);
        assert_eq!(chunk_count(1000, 300), 4);
    }
}
