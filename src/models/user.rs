//! A person who can sign in.
//!
//! `google_sub` is the join key, not the email. A Google account's email can change and a
//! Workspace admin can reassign one, while `sub` is immutable for the life of the
//! account — so an email-keyed upsert can silently hand one person's files to another.
//! It is nullable because a user row can outlive a provider unlink.

use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

#[model(table = "users")]
pub struct User {
    pub id: Uuid,
    /// Lowercased at the boundary; the unique index is the identity key.
    pub email: String,
    #[default]
    pub name: String,
    pub avatar_url: Option<String>,
    pub google_sub: Option<String>,
    pub last_login_at: Option<Timestamp>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}

impl User {
    /// The initials shown when there is no avatar.
    pub fn initials(&self) -> String {
        let name = if self.name.trim().is_empty() {
            self.email.split('@').next().unwrap_or_default()
        } else {
            &self.name
        };

        name.split_whitespace()
            .filter_map(|word| word.chars().next())
            .take(2)
            .flat_map(|c| c.to_uppercase())
            .collect()
    }
}
