//! TeleUploader — an S3-compatible object store backed by Telegram.
//!
//! The application follows the Laravel for Rust directory structure: `config` holds the
//! typed settings, `models` the database tables, `http::handlers` the request handlers,
//! `routes` the route files, and `services` the long-lived clients (Telegram, storage,
//! signing). There is no domain/application/infrastructure layering; a handler calls a
//! model or a service directly, the way the framework's own documentation does.

pub mod app;
pub mod config;
mod console;
pub mod events;
pub mod http;
pub mod listeners;
pub mod metrics;
pub mod migrate;
pub mod models;
pub mod routes;
#[path = "../database/seeders/mod.rs"]
pub mod seeders;
pub mod services;
pub mod support;
pub mod testing;

pub use app::{configure, create};
