//! Gzip for stored chunks, with the same "only if it helps" rule the TypeScript service used.
//!
//! Compression is skipped when it is disabled, when the chunk is below the configured
//! floor, and — the rule that matters — when the compressed result is not strictly
//! smaller. Storing a gzip frame around incompressible bytes costs both CPU and space, and
//! a video chunk is exactly that case.

use std::io::Write;

/// The algorithm recorded on a stored part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compression {
    None,
    Gzip,
}

impl Compression {
    /// The database representation, matching the TypeScript union of `"gzip" | null`.
    pub fn as_db_value(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Gzip => Some("gzip"),
        }
    }

    /// Parses a stored value. Anything unrecognised is treated as uncompressed, because
    /// serving the bytes as-is is always correct for a part that was stored raw.
    pub fn from_db_value(value: Option<&str>) -> Self {
        match value {
            Some("gzip") => Self::Gzip,
            _ => Self::None,
        }
    }
}

/// The result of a compression attempt.
pub struct CompressedChunk {
    pub bytes: bytes::Bytes,
    pub algorithm: Compression,
}

/// Compresses a chunk when that is worthwhile.
pub fn maybe_compress_chunk(chunk: bytes::Bytes, enabled: bool, min_size_bytes: u64) -> CompressedChunk {
    if !enabled || (chunk.len() as u64) < min_size_bytes {
        return CompressedChunk {
            bytes: chunk,
            algorithm: Compression::None,
        };
    }

    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    if encoder.write_all(&chunk).is_err() {
        return CompressedChunk {
            bytes: chunk,
            algorithm: Compression::None,
        };
    }
    let Ok(gzipped) = encoder.finish() else {
        return CompressedChunk {
            bytes: chunk,
            algorithm: Compression::None,
        };
    };

    // Strictly smaller, not merely equal: an equal-size result only adds a decode step.
    if gzipped.len() >= chunk.len() {
        return CompressedChunk {
            bytes: chunk,
            algorithm: Compression::None,
        };
    }

    CompressedChunk {
        bytes: gzipped.into(),
        algorithm: Compression::Gzip,
    }
}

/// Decompresses a stored chunk.
///
/// A failure here is a real error, not something to paper over: the row says the part is
/// gzip, so returning the compressed bytes would serve a corrupt object under the correct
/// `Content-Length`.
pub fn decompress_chunk(bytes: Vec<u8>, algorithm: Compression) -> Result<Vec<u8>, std::io::Error> {
    match algorithm {
        Compression::None => Ok(bytes),
        Compression::Gzip => {
            use std::io::Read as _;
            let mut decoder = flate2::read::GzDecoder::new(bytes.as_slice());
            let mut out = Vec::with_capacity(bytes.len() * 4);
            decoder.read_to_end(&mut out)?;
            Ok(out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compressible_data_shrinks() {
        let chunk = vec![b'a'; 8192];
        let result = maybe_compress_chunk(chunk.clone().into(), true, 1024);
        assert_eq!(result.algorithm, Compression::Gzip);
        assert!(result.bytes.len() < chunk.len());
        assert_eq!(
            decompress_chunk(result.bytes.to_vec(), result.algorithm).unwrap(),
            chunk
        );
    }

    #[test]
    fn incompressible_data_is_stored_raw() {
        // Random bytes, which gzip cannot shrink. A counter sequence would not do: its
        // little-endian high bytes are mostly zero, so gzip still wins on it.
        use rand::RngCore as _;
        let mut chunk = vec![0u8; 4096];
        rand::rng().fill_bytes(&mut chunk);

        let result = maybe_compress_chunk(chunk.clone().into(), true, 1024);
        assert_eq!(result.algorithm, Compression::None);
        assert_eq!(result.bytes, chunk);
    }

    #[test]
    fn below_the_floor_is_never_attempted() {
        let chunk = vec![b'a'; 100];
        let result = maybe_compress_chunk(chunk.clone().into(), true, 1024);
        assert_eq!(result.algorithm, Compression::None);
    }

    #[test]
    fn raw_round_trip_reuses_the_allocation() {
        let chunk = vec![b'a'; 8192];
        let original = chunk.as_ptr();
        let result = maybe_compress_chunk(chunk.into(), false, 0);
        assert_eq!(result.algorithm, Compression::None);
        assert_eq!(result.bytes.as_ptr(), original);
        let raw = result.bytes.to_vec();
        let downloaded = raw.as_ptr();
        let decoded = decompress_chunk(raw, result.algorithm).unwrap();
        assert_eq!(decoded.as_ptr(), downloaded);
        assert_eq!(decoded, vec![b'a'; 8192]);
    }

    #[test]
    fn db_value_round_trips() {
        assert_eq!(Compression::Gzip.as_db_value(), Some("gzip"));
        assert_eq!(Compression::None.as_db_value(), None);
        assert_eq!(Compression::from_db_value(Some("gzip")), Compression::Gzip);
        assert_eq!(Compression::from_db_value(Some("brotli")), Compression::None);
        assert_eq!(Compression::from_db_value(None), Compression::None);
    }
}
