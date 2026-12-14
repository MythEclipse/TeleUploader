//! Framework sessions.
//!
//! ## Why this section exists
//!
//! The framework's default session driver is `Cookie`, whose payload is encrypted — so every
//! request resolves an encrypter, and without `APP_KEY` every request fails with
//! `no application encryption key has been specified`. That was a 500 on `/health` from a
//! server that was otherwise running correctly.
//!
//! This service does not use framework sessions at all. It has its own `sessions` table
//! holding the SHA-256 of an opaque cookie token, and its own middleware resolves the caller
//! from that. The framework's session middleware still runs, though, so it must be
//! configured to something that does not demand a key.
//!
//! `Database` is that: it uses the store backend with `encrypt` off by default, so no
//! encrypter is resolved. The table is the framework's own (`sessions` is already taken by
//! this application, so a distinct name is used) — and since nothing reads a framework
//! session, it stays empty. That is the point: the middleware is satisfied without inventing
//! an encryption key for data nobody stores.
//!
//! An operator who sets `SESSION_DRIVER` or `APP_KEY` explicitly still overrides this.

use laravel::config::session::{Driver, Session};
use laravel::config::{self, Env};

#[config::section]
fn session(env: &Env) -> Session {
    let mut session = Session::from_env(env);

    // Only change the default. An explicit SESSION_DRIVER is the operator's decision, and
    // overriding it here would silently ignore their configuration.
    //
    // `Memory` rather than `Database`: nothing in this service reads or writes a framework
    // session, so persisting one would mean a table and a write per request for data no
    // caller ever looks at. `Memory` keeps the middleware satisfied with no storage, and
    // this service's real sessions live in its own `sessions` table under its own
    // middleware. A framework session that is lost on restart costs nothing here.
    if env.get::<String>("SESSION_DRIVER").is_none() {
        session.driver = Driver::Memory;
    }

    // Never encrypt: this service stores no framework session data, and encryption here is
    // what demanded an APP_KEY in the first place.
    if env.get::<String>("SESSION_ENCRYPT").is_none() {
        session.encrypt = false;
    }

    session
}
