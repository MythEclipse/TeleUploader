//! Streaming a request body to a temporary file.
//!
//! An upload may be gigabytes, so nothing buffers it whole. The TypeScript service wrote
//! through an `fs.WriteStream` and handed the resulting path to the reader; this does the
//! same with `tokio::fs::File`.
//!
//! The one guarantee callers depend on: after [`FileSink::finish`] returns `Ok`, every byte
//! is flushed and the file is closed. A path handed to a reader before that point can read
//! a truncated file, which for an S3 upload means storing a silently short object.

use std::path::{Path, PathBuf};

use tokio::io::{AsyncWriteExt, BufWriter};

/// An ordered, append-only sink for streaming chunks to disk.
pub struct FileSink {
    writer: BufWriter<tokio::fs::File>,
    path: PathBuf,
    finished: bool,
}

/// Raised when a temporary file cannot be created or written.
#[derive(Debug)]
pub struct FileSinkError {
    pub path: PathBuf,
    pub source: std::io::Error,
}

impl std::fmt::Display for FileSinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "cannot write {}: {}", self.path.display(), self.source)
    }
}

impl std::error::Error for FileSinkError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

impl FileSink {
    /// Creates the file, truncating any existing one at that path.
    pub async fn create(path: impl AsRef<Path>) -> Result<Self, FileSinkError> {
        let path = path.as_ref().to_path_buf();
        let file = tokio::fs::File::create(&path).await.map_err(|source| FileSinkError {
            path: path.clone(),
            source,
        })?;

        Ok(Self {
            writer: BufWriter::new(file),
            path,
            finished: false,
        })
    }

    /// The path being written.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends a chunk.
    pub async fn write(&mut self, chunk: &[u8]) -> Result<(), FileSinkError> {
        self.writer.write_all(chunk).await.map_err(|source| FileSinkError {
            path: self.path.clone(),
            source,
        })
    }

    /// Flushes, closes, and returns the path.
    pub async fn finish(mut self) -> Result<PathBuf, FileSinkError> {
        self.writer.flush().await.map_err(|source| FileSinkError {
            path: self.path.clone(),
            source,
        })?;
        self.writer.get_ref().sync_all().await.map_err(|source| FileSinkError {
            path: self.path.clone(),
            source,
        })?;
        self.finished = true;
        Ok(self.path.clone())
    }
}

/// A temporary file that removes itself when dropped.
///
/// The TypeScript service wrote to `os.tmpdir()` and relied on the caller to unlink. A
/// dropped handle here does it automatically, which matters on the error paths: a failed
/// upload must not leave gigabytes behind.
pub struct TempUpload {
    file: Option<tempfile::NamedTempFile>,
}

impl TempUpload {
    /// Creates a temporary file in the configured scratch directory.
    pub fn new() -> Result<Self, FileSinkError> {
        tempfile::NamedTempFile::new()
            .map(|file| Self { file: Some(file) })
            .map_err(|source| FileSinkError {
                path: std::env::temp_dir(),
                source,
            })
    }

    /// The path of the temporary file.
    pub fn path(&self) -> &Path {
        self.file.as_ref().map(|f| f.path()).unwrap_or_else(|| Path::new(""))
    }

    /// Keeps the file past this handle's lifetime, returning its path.
    pub fn persist(mut self) -> Result<PathBuf, FileSinkError> {
        let Some(file) = self.file.take() else {
            return Err(FileSinkError {
                path: PathBuf::new(),
                source: std::io::Error::other("temporary file already taken"),
            });
        };

        let (_, path) = file.keep().map_err(|error| FileSinkError {
            path: error.file.path().to_path_buf(),
            source: error.error,
        })?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn writes_chunks_in_order_and_flushes() {
        let temp = TempUpload::new().expect("temp file");
        let path = temp.path().to_path_buf();

        let mut sink = FileSink::create(&path).await.expect("create");
        sink.write(b"hello ").await.expect("write");
        sink.write(b"world").await.expect("write");
        let path = sink.finish().await.expect("finish");

        let contents = tokio::fs::read_to_string(&path).await.expect("read back");
        assert_eq!(contents, "hello world");
    }

    #[tokio::test]
    async fn an_empty_file_is_still_a_file() {
        let temp = TempUpload::new().expect("temp file");
        let sink = FileSink::create(temp.path()).await.expect("create");
        let path = sink.finish().await.expect("finish");

        let metadata = tokio::fs::metadata(&path).await.expect("metadata");
        assert_eq!(metadata.len(), 0);
    }
}
