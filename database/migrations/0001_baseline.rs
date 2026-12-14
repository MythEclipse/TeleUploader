use laravel::db::Transaction;

/// Every statement the service needs, in the order the TypeScript service applied them.
///
/// The baseline is `apps/api/schema.sql`, which is what production actually ran at
/// boot; the drizzle journal follows. The two snapshot-sync entries (0003 and 0005)
/// are absent because they carried no DDL — they existed only to keep drizzle-kit's
/// snapshots in step with `schema.ts`.
const MIGRATIONS_SQL: &[&str] = &[
    include_str!("../sql/0001_baseline.sql"),
    include_str!("../sql/0002_tenancy_tables.sql"),
    include_str!("../sql/0003_bucket_organization.sql"),
    include_str!("../sql/0004_multi_user_identity.sql"),
    include_str!("../sql/0005_better_auth.sql"),
    include_str!("../sql/0006_oauth_nonce.sql"),
    include_str!("../sql/0007_widen_public_id.sql"),
];

/// Creates the schema.
///
/// Every statement is idempotent (`CREATE TABLE IF NOT EXISTS`, `ADD COLUMN IF NOT
/// EXISTS`, guarded `DO` blocks), so re-running this against an existing database is a
/// no-op rather than an error. That matters because the journal is replayed as one
/// unit: a partial failure leaves the statements before it applied.
pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    for sql in MIGRATIONS_SQL {
        tx.query(*sql).unprepared().await?;
    }
    Ok(())
}
