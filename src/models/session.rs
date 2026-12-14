//! A server-side session.
//!
//! The whole point of this table is revocability. The previous session was a stateless
//! `base64url({u,e}) + "." + HMAC`, so logout could only ask the browser to forget its
//! copy and a captured cookie kept working until it expired. `token_hash` stores SHA-256
//! of the cookie value and never the value itself, so reading this table cannot mint a
//! working session.

use laravel::model::model;
use laravel::str::Uuid;
use laravel::time::Timestamp;

#[model(table = "sessions")]
pub struct Session {
    pub id: Uuid,
    pub user_id: Uuid,
    /// SHA-256 hex of the opaque cookie token.
    pub token_hash: String,
    pub expires_at: Timestamp,
    pub created_at: Option<Timestamp>,
    pub last_seen_at: Option<Timestamp>,
    pub user_agent: Option<String>,
}

impl Session {
    /// Whether the session is past its expiry.
    pub fn is_expired(&self, now: Timestamp) -> bool {
        self.expires_at < now
    }
}
