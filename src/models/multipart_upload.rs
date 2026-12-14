//! An in-flight S3 multipart upload.
//!
//! `status` moves from `in_progress` to `completed` or `aborted`. The `upload_id` is the
//! primary key because it is what the client sends back on every subsequent call.

use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

#[model(table = "multipart_uploads")]
pub struct MultipartUpload {
    #[key]
    pub upload_id: String,
    pub bucket_id: Uuid,
    pub s3_key: String,
    pub initiated_at: Option<Timestamp>,
    #[default]
    pub status: Option<String>,
    pub initiated_by: Option<String>,
    pub content_type: Option<String>,
}

pub const STATUS_IN_PROGRESS: &str = "in_progress";
pub const STATUS_COMPLETED: &str = "completed";
pub const STATUS_ABORTED: &str = "aborted";

impl MultipartUpload {
    /// Whether the upload may still accept parts.
    pub fn is_open(&self) -> bool {
        self.status.as_deref().unwrap_or(STATUS_IN_PROGRESS) == STATUS_IN_PROGRESS
    }
}
