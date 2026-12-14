//! An S3 access key, resolved to the organization that owns it.
//!
//! The SigV4 wire protocol is unchanged — only the lookup moves. A key seeded from the
//! `S3_ACCESS_KEY`/`S3_SECRET_KEY` environment pair keeps every existing aws-cli, rclone
//! and Docker-registry client working with no configuration change.

use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

#[model(table = "s3_credentials")]
pub struct S3Credential {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub access_key: String,
    pub secret_key: String,
    pub label: Option<String>,
    pub created_at: Option<Timestamp>,
    pub last_used_at: Option<Timestamp>,
}
