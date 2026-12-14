//! One permanent chunk of a large file.
//!
//! This is how a file bigger than Telegram's per-document limit is actually stored:
//! separate from `multipart_parts`, which is S3 protocol state that disappears once the
//! upload completes. A row here outlives the upload, because it *is* the file.
//!
//! `size_bytes` is the plaintext size and `stored_size_bytes` what Telegram holds; they
//! differ when `compression_algorithm` is set.

use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

#[model(table = "file_parts")]
pub struct FilePart {
    pub id: i32,
    pub file_id: Uuid,
    pub part_number: i32,
    pub telegram_file_id: String,
    pub telegram_file_unique_id: String,
    pub storage_chat_id: i64,
    pub storage_message_id: i64,
    pub size_bytes: i64,
    pub stored_size_bytes: i64,
    pub compression_algorithm: Option<String>,
    pub etag: String,
    pub created_at: Option<Timestamp>,
}

impl FilePart {
    /// Whether the stored bytes are compressed relative to the plaintext.
    pub fn is_compressed(&self) -> bool {
        self.compression_algorithm
            .as_deref()
            .is_some_and(|algorithm| !algorithm.is_empty())
    }
}
