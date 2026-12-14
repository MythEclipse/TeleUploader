//! `teleuploader migrate` — applies the SQL in `database/sql/`.
//!
//! ## Why this is a subcommand rather than a boot-time step
//!
//! The deploy needs the schema applied BEFORE the service restarts: the binary selects on
//! columns the migrations introduce, so a restart without them crash-loops the unit. Making
//! it a subcommand lets the deploy run it as its own step, with its own exit code, between
//! installing the new binary and restarting the unit.
//!
//! ## Why it needs no application config
//!
//! A migration needs `DATABASE_URL` and nothing else. Building the container would demand
//! `STORAGE_CHANNEL_ID` and `BOT_TOKENS` too, which makes the first deploy of a fresh
//! environment impossible — there is no chat to point at until the service has run once.
//!
//! ## Idempotency
//!
//! Every statement in `database/sql/` is guarded (`CREATE TABLE IF NOT EXISTS`, `ADD COLUMN
//! IF NOT EXISTS`, `DO` blocks), so re-running the journal is a no-op. That matters because
//! a failed migration leaves the statements before it applied, and the deploy re-runs the
//! whole set.

use std::path::{Path, PathBuf};

use tokio_postgres::NoTls;

/// The migration files, in the order they must be applied.
///
/// Order is the filename order and it is not negotiable: `0002` adds a NOT NULL column that
/// `0003` backfills, and `0007` widens a column that `0001` created too narrowly.
const MIGRATIONS: &[&str] = &[
    "0001_baseline.sql",
    "0002_tenancy_tables.sql",
    "0003_bucket_organization.sql",
    "0004_multi_user_identity.sql",
    "0005_better_auth.sql",
    "0006_oauth_nonce.sql",
    "0007_widen_public_id.sql",
];

/// Applies every migration in `sql_dir`, or in `./sql` when none is given.
pub fn run(sql_dir: Option<PathBuf>) -> Result<(), String> {
    let directory = sql_dir.unwrap_or_else(|| PathBuf::from("sql"));

    if !directory.is_dir() {
        return Err(format!(
            "the migration directory {} does not exist. Pass --sql-dir, or run from the \
             directory that contains sql/.",
            directory.display()
        ));
    }

    let database_url = std::env::var("DATABASE_URL")
        .map_err(|_| "DATABASE_URL is not set; the migrator needs a database".to_owned())?;

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start the async runtime: {e}"))?;

    runtime.block_on(async move {
        let (client, connection) = tokio_postgres::connect(&database_url, NoTls)
            .await
            .map_err(|e| format!("cannot connect to the database: {e}"))?;

        // The connection task drives the socket; without it every query hangs.
        let driver = tokio::spawn(async move {
            if let Err(error) = connection.await {
                eprintln!("database connection error: {error}");
            }
        });

        // One advisory lock for the whole run, so two concurrent deploys cannot apply the
        // same journal at once. The lock is released when the session closes.
        client
            .batch_execute("SELECT pg_advisory_lock(hashtext('teleuploader_migrations'))")
            .await
            .map_err(|e| format!("cannot take the migration lock: {e}"))?;

        for name in MIGRATIONS {
            let path = directory.join(name);

            if !path.is_file() {
                return Err(format!("the migration file {} is missing", path.display()));
            }

            let sql = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;

            // `batch_execute` runs a multi-statement string, which is what a journal entry
            // is. `simple_query` would work too but discards errors from later statements.
            client
                .batch_execute(&sql)
                .await
                .map_err(|e| format!("{name} failed: {e}"))?;

            println!("applied {name}");
        }

        client
            .batch_execute("SELECT pg_advisory_unlock(hashtext('teleuploader_migrations'))")
            .await
            .ok();

        driver.abort();

        println!("migrations complete ({} file(s))", MIGRATIONS.len());
        Ok(())
    })
}

/// The migration files this build expects, for a test to compare against the directory.
pub fn expected_files() -> &'static [&'static str] {
    MIGRATIONS
}

/// Whether a directory holds every expected migration file.
pub fn directory_matches(directory: &Path) -> Result<(), String> {
    for name in MIGRATIONS {
        if !directory.join(name).is_file() {
            return Err(format!("missing {}", directory.join(name).display()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_repository_ships_every_migration_this_binary_expects() {
        // The list above is compiled in, so a migration file added to the repository but
        // not to this list would be silently skipped by every deploy.
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("database/sql");
        directory_matches(&directory).expect("every expected migration is present on disk");
    }

    #[test]
    fn the_migration_list_is_in_ascending_order() {
        let mut sorted = MIGRATIONS.to_vec();
        sorted.sort();
        assert_eq!(MIGRATIONS, sorted.as_slice());
    }

    #[test]
    fn a_missing_directory_is_refused_with_a_path() {
        let error = run(Some(PathBuf::from("/nonexistent/migrations"))).unwrap_err();
        assert!(error.contains("/nonexistent/migrations"), "error was: {error}");
    }

    #[test]
    fn there_is_no_migration_file_the_binary_does_not_know_about() {
        // The other direction: a file on disk that is not in the list would never be
        // applied, and nothing else would notice.
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("database/sql");
        let mut on_disk: Vec<String> = std::fs::read_dir(&directory)
            .expect("the sql directory is readable")
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.ends_with(".sql"))
            .collect();
        on_disk.sort();

        let mut known: Vec<String> = MIGRATIONS.iter().map(|name| (*name).to_owned()).collect();
        known.sort();

        assert_eq!(on_disk, known, "database/sql and the compiled-in list disagree");
    }
}
