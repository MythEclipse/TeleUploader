//! Database connection.
//!
//! TeleUploader runs on PostgreSQL in every environment (the drizzle migrations are
//! Postgres DDL), so this starts from the framework default and honours the same
//! `DATABASE_URL` variable the TypeScript service read.

use laravel::config::database::{ConnectionConfig, Database};
use laravel::config::{self, Env};

#[config::section]
fn database(env: &Env) -> Database {
    let mut database = Database::from_env(env);

    let url = env
        .get::<String>("DATABASE_URL")
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "postgres://postgres@127.0.0.1/teleuploader".to_owned());

    let max_connections = env.get::<u32>("DATABASE_POOL_MAX").filter(|&v| v > 0).unwrap_or(10);

    database.add_connection("postgres", ConnectionConfig::new(url).max_connections(max_connections));

    database
}
