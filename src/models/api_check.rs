//! A compile-time check that the model API is used the way the framework documents it.
//!
//! These functions are never called; they exist so `cargo check` fails loudly if the
//! query-builder surface changes shape, rather than the failure appearing as a runtime
//! error inside a handler.

#![allow(dead_code)]

use laravel::model::{create, update};
use uuid::Uuid;

use crate::models::bucket::Bucket;
use crate::models::file::File;

/// Filtering, ordering, limiting, and collecting.
async fn list(organization_id: Uuid) -> laravel::Result<Vec<Bucket>> {
    Bucket::query()
        .filter(Bucket::organization_id.eq(organization_id))
        .order_by(Bucket::name.asc())
        .limit(100)
        .get()
        .await
}

/// A single row.
async fn find_one(organization_id: Uuid, name: &str) -> laravel::Result<Option<Bucket>> {
    Bucket::query()
        .filter(Bucket::organization_id.eq(organization_id))
        .filter(Bucket::name.eq(name))
        .first()
        .await
}

/// A prefix match and a keyset cursor, which the S3 listing needs.
async fn list_by_prefix(bucket_id: Uuid, prefix: &str) -> laravel::Result<Vec<File>> {
    File::query()
        .filter(File::bucket_id.eq(bucket_id))
        .filter(File::is_deleted.eq(false))
        .filter(File::s3_key.like(format!("{prefix}%")))
        .filter(File::s3_key.gt(prefix))
        .order_by(File::s3_key.asc())
        .limit(1001)
        .get()
        .await
}

/// A count. `count` returns `u64`.
async fn count_objects(bucket_id: Uuid) -> laravel::Result<u64> {
    File::query()
        .filter(File::bucket_id.eq(bucket_id))
        .filter(File::is_deleted.eq(false))
        .count()
        .await
}

/// An insert.
async fn insert_bucket(organization_id: Uuid, name: &str) -> laravel::Result<Bucket> {
    create!(Bucket {
        name: name,
        organization_id: organization_id,
    })
    .await
}

/// A single-row update. `update!` needs the model by mutable reference.
async fn rename_bucket(bucket: &mut Bucket, name: &str) -> laravel::Result<()> {
    update!(bucket { name: name }).await
}

/// A bulk update.
async fn soft_delete(bucket_id: Uuid, key: &str) -> laravel::Result<u64> {
    update!(File::query()
        .filter(File::bucket_id.eq(bucket_id))
        .filter(File::s3_key.eq(key)) {
        is_deleted: true,
    })
    .await
}

/// A bulk delete.
async fn delete_bucket_row(bucket_id: Uuid) -> laravel::Result<u64> {
    Bucket::query().filter(Bucket::id.eq(bucket_id)).delete().await
}
