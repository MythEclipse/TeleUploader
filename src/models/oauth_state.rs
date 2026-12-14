//! An in-flight OAuth authorization.
//!
//! This lives in the database rather than a cookie for two reasons that both matter: the
//! PKCE `code_verifier` is a server secret that must never reach the browser, and `state`
//! must be single-use across every worker process, not just the one that started the
//! flow. `nonce` is separate from `state` because it binds the ID token — Google echoes it
//! inside the signed token, and without it every sign-in fails "nonce does not match".

use laravel::model::model;
use laravel::time::Timestamp;

#[model(table = "oauth_states")]
pub struct OAuthState {
    #[key]
    pub state: String,
    pub nonce: String,
    pub code_verifier: String,
    #[default]
    pub redirect_to: String,
    pub expires_at: Timestamp,
    pub created_at: Option<Timestamp>,
}
