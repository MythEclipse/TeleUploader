//! One part of an in-flight S3 multipart upload.
//!
//! These rows are protocol state: they are deleted when the upload completes or is
//! aborted. The bytes themselves are Telegram documents; `etag` is the MD5 of the part,
//! which is what the client echoes back in `CompleteMultipartUpload`.

use laravel::model::model;
use laravel::time::Timestamp;

#[model(table = "multipart_parts")]
pub struct MultipartPart {
    pub id: i32,
    pub upload_id: String,
    pub part_number: i32,
    pub telegram_file_id: String,
    pub telegram_file_unique_id: String,
    pub storage_message_id: i64,
    pub size_bytes: i64,
    pub etag: String,
    pub created_at: Option<Timestamp>,
}
