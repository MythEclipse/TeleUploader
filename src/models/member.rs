//! A user's membership in an organization.
//!
//! `user_id` is `text` on purpose and holds `users.id` rendered as a string. Changing it
//! to `uuid` would have required rewriting every membership row in the same migration
//! that introduced the identity table, and a failed cast would have stranded the
//! bootstrap organization.

use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

#[model(table = "members")]
pub struct Member {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub user_id: String,
    #[default]
    pub role: String,
    pub created_at: Option<Timestamp>,
}

/// The roles a membership may carry.
pub const ROLE_OWNER: &str = "owner";
pub const ROLE_ADMIN: &str = "admin";
pub const ROLE_MEMBER: &str = "member";

impl Member {
    /// Whether this membership may manage the organization and its credentials.
    pub fn can_manage(&self) -> bool {
        matches!(self.role.as_str(), ROLE_OWNER | ROLE_ADMIN)
    }
}
