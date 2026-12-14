//! An organization. Buckets and S3 credentials belong to one.
//!
//! `personal_owner_user_id` is set for a personal workspace and null for a shared one. A
//! partial unique index on it (in migration 0004) is what stops a double-click from
//! creating two personal organizations for the same person.

use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

#[model(table = "organizations")]
pub struct Organization {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    pub personal_owner_user_id: Option<Uuid>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}

/// The slug of the organization every existing bucket was backfilled onto.
pub const BOOTSTRAP_ORGANIZATION_SLUG: &str = "default";

impl Organization {
    /// Whether this is somebody's personal workspace.
    pub fn is_personal(&self) -> bool {
        self.personal_owner_user_id.is_some()
    }
}
