//! A stored object.
//!
//! One row is either a Telegram-backed upload or an S3 object: `bucket_id` and `s3_key`
//! are set for the S3 surface and null for the legacy bot uploads, and `storage_backend`
//! says which. `is_deleted` is a soft delete so a key can be re-uploaded; the partial
//! unique index on `(bucket_id, s3_key)` is what enforces that.
//!
//! `public_id` holds either a 21-character nanoid or, for a stateless upload, the whole
//! signed token. It is `varchar(512)` for the second case — a realistic two-part token
//! measures about 370 characters, and the original `varchar(21)` rejected every stateless
//! insert after the Telegram upload had already succeeded, so the row vanished silently
//! and the dashboard stayed empty.

use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

#[model(table = "files")]
pub struct File {
    pub id: Uuid,
    pub public_id: String,
    pub telegram_file_id: String,
    pub telegram_file_unique_id: String,
    pub storage_chat_id: i64,
    pub storage_message_id: i64,
    pub file_name: String,
    pub mime_type: String,
    pub size_bytes: i64,
    pub file_type: String,
    /// Telegram's numeric sender id on the bot path. Every dashboard write sets it to 0.
    pub uploader_id: i64,
    /// The dashboard user, distinct from `uploader_id` on purpose.
    pub uploader_user_id: Option<Uuid>,
    pub file_hash: Option<String>,
    pub archive_telegram_file_id: Option<String>,
    pub archive_storage_message_id: Option<i64>,
    pub archive_file_name: Option<String>,
    pub archive_entry_name: Option<String>,
    pub archive_mime_type: Option<String>,
    pub archive_size_bytes: Option<i64>,
    pub bucket_id: Option<Uuid>,
    pub s3_key: Option<String>,
    #[default]
    pub storage_backend: Option<String>,
    #[default]
    pub is_deleted: Option<bool>,
    pub multipart_upload_id: Option<String>,
    pub part_count: Option<i32>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}

impl File {
    /// Whether this row is an S3 object rather than a legacy bot upload.
    pub fn is_s3_object(&self) -> bool {
        self.bucket_id.is_some() && self.s3_key.is_some()
    }

    /// Whether the row has been soft-deleted.
    pub fn is_soft_deleted(&self) -> bool {
        self.is_deleted.unwrap_or(false)
    }

    /// Whether the bytes are split across several Telegram documents.
    pub fn is_chunked(&self) -> bool {
        self.part_count.is_some_and(|count| count > 1)
    }
}
