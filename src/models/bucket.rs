//! An S3 bucket.
//!
//! `name` is unique per organization, not globally: two organizations may each own a
//! bucket called `assets`. Every lookup therefore takes the organization as well as the
//! name.

use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

#[model(table = "buckets")]
pub struct Bucket {
    pub id: Uuid,
    pub name: String,
    /// Set by migration 0002, which made it `NOT NULL` after backfilling.
    pub organization_id: Option<Uuid>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}
