//! The dashboard's read and write operations.
//!
//! These back the `/api/v1` surface. Every function takes the organization as its first
//! argument, because that is the tenant boundary: a query that forgets it reaches another
//! tenant's data, so making it a required parameter is what keeps it from being forgotten.

use laravel::http::{Json, Request, Response, StatusCode};
use laravel::model::{create, update};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::models::bucket::Bucket;
use crate::models::file::File;
use crate::models::file_part::FilePart;
use crate::models::member::Member;
use crate::models::organization::Organization;
use crate::models::s3_credential::S3Credential;
use crate::models::user::User;
use crate::services::telegram::BotPool;

/// Formats a byte count as a human-readable string.
pub fn format_bytes(bytes: i64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];

    if bytes <= 0 {
        return "0 B".to_owned();
    }

    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }

    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.2} {}", UNITS[unit])
    }
}

/// The bootstrap organization's summary, for an auth-disabled deployment.
pub async fn bootstrap_organization_summary() -> Result<Value, String> {
    let organization = Organization::query()
        .filter(Organization::slug.eq("default"))
        .first()
        .await
        .map_err(|e| e.to_string())?;

    match organization {
        Some(organization) => Ok(organization_json(&organization, "owner")),
        None => Err("The bootstrap organization is missing. Run the migrations.".to_owned()),
    }
}

/// The organizations a user is a member of.
pub async fn organizations_for_user(user_id: Uuid) -> Result<Vec<Value>, String> {
    let memberships = Member::query()
        .filter(Member::user_id.eq(user_id.to_string()))
        .get()
        .await
        .map_err(|e| e.to_string())?;

    let mut organizations = Vec::with_capacity(memberships.len());

    for membership in memberships {
        let found = Organization::query()
            .filter(Organization::id.eq(membership.organization_id))
            .first()
            .await
            .map_err(|e| e.to_string())?;

        if let Some(organization) = found {
            organizations.push(organization_json(&organization, &membership.role));
        }
    }

    Ok(organizations)
}

/// The JSON shape of an organization.
fn organization_json(organization: &Organization, role: &str) -> Value {
    json!({
        "id": organization.id.to_string(),
        "name": organization.name,
        "slug": organization.slug,
        "role": role,
        "isPersonal": organization.is_personal(),
    })
}

/// Tenant-wide and per-bucket storage totals.
pub async fn storage_usage(organization_id: Uuid) -> Result<Value, String> {
    let buckets = Bucket::query()
        .filter(Bucket::organization_id.eq(organization_id))
        .get()
        .await
        .map_err(|e| e.to_string())?;

    let mut total_bytes: i64 = 0;
    let mut total_objects: i64 = 0;
    let mut per_bucket = Vec::with_capacity(buckets.len());

    for bucket in &buckets {
        let objects = File::query()
            .filter(File::bucket_id.eq(bucket.id))
            .filter(File::is_deleted.eq(false))
            .get()
            .await
            .map_err(|e| e.to_string())?;

        let bytes: i64 = objects.iter().map(|f| f.size_bytes).sum();
        total_bytes += bytes;
        total_objects += objects.len() as i64;

        per_bucket.push(json!({
            "bucket": bucket.name,
            "objects": objects.len(),
            "bytes": bytes,
            "humanBytes": format_bytes(bytes),
        }));
    }

    Ok(json!({
        "totalBytes": total_bytes,
        "humanTotalBytes": format_bytes(total_bytes),
        "totalObjects": total_objects,
        "bucketCount": buckets.len(),
        "buckets": per_bucket,
    }))
}

/// Totals for one bucket.
pub async fn bucket_usage(organization_id: Uuid, bucket_name: &str) -> Result<Value, String> {
    let bucket = find_bucket(organization_id, bucket_name).await?;

    let objects = File::query()
        .filter(File::bucket_id.eq(bucket.id))
        .filter(File::is_deleted.eq(false))
        .get()
        .await
        .map_err(|e| e.to_string())?;

    let bytes: i64 = objects.iter().map(|f| f.size_bytes).sum();

    Ok(json!({
        "bucket": bucket.name,
        "objects": objects.len(),
        "bytes": bytes,
        "humanBytes": format_bytes(bytes),
    }))
}

/// Cross-bucket object search.
///
/// The query is matched against the key and the file name, case-insensitively. It is scoped
/// to the organization's buckets, so a search never reveals another tenant's keys.
pub async fn search_objects(organization_id: Uuid, query: &str) -> Result<Vec<Value>, String> {
    if query.trim().is_empty() {
        return Ok(Vec::new());
    }

    let needle = query.trim().to_lowercase();

    let buckets = Bucket::query()
        .filter(Bucket::organization_id.eq(organization_id))
        .get()
        .await
        .map_err(|e| e.to_string())?;

    let mut results = Vec::new();

    for bucket in buckets {
        let objects = File::query()
            .filter(File::bucket_id.eq(bucket.id))
            .filter(File::is_deleted.eq(false))
            .limit(200)
            .get()
            .await
            .map_err(|e| e.to_string())?;

        for object in objects {
            let key_matches = object
                .s3_key
                .as_deref()
                .is_some_and(|key| key.to_lowercase().contains(&needle));
            let name_matches = object.file_name.to_lowercase().contains(&needle);

            if key_matches || name_matches {
                results.push(json!({
                    "bucket": bucket.name,
                    "key": object.s3_key,
                    "name": object.file_name,
                    "sizeBytes": object.size_bytes,
                    "humanSize": format_bytes(object.size_bytes),
                    "mimeType": object.mime_type,
                }));
            }
        }
    }

    // A bounded result set: the dashboard shows a list, not a database export.
    results.truncate(50);
    Ok(results)
}

/// The files shared on the public explorer: uploads that belong to no bucket.
///
/// A bucket-less row is a file uploaded through the public surface, which is exactly what
/// the explorer lists. Newest first, and bounded — the page shows a list, not an export.
pub async fn public_files() -> Result<Vec<Value>, String> {
    let files = File::query()
        .filter(File::bucket_id.is_null())
        .filter(File::is_deleted.eq(false))
        .order_by(File::created_at.desc())
        .limit(200)
        .get()
        .await
        .map_err(|e| e.to_string())?;

    Ok(files
        .into_iter()
        .map(|file| {
            json!({
                "publicId": file.public_id,
                "name": file.file_name,
                "mimeType": file.mime_type,
                "sizeBytes": file.size_bytes,
                "createdAt": file.created_at.map(|t| crate::support::time::to_utc(t).to_rfc3339()),
                // The public id IS the address; `/f/<id>` is the download route.
                "downloadUrl": format!("/f/{}", file.public_id),
            })
        })
        .collect())
}

/// The tenant's S3 keys, without their secrets.
pub async fn list_credentials(organization_id: Uuid) -> Result<Vec<Value>, String> {
    let credentials = S3Credential::query()
        .filter(S3Credential::organization_id.eq(organization_id))
        .order_by(S3Credential::created_at.asc())
        .get()
        .await
        .map_err(|e| e.to_string())?;

    Ok(credentials
        .into_iter()
        .map(|credential| {
            json!({
                "id": credential.id.to_string(),
                "accessKey": credential.access_key,
                "label": credential.label,
                "createdAt": credential.created_at.map(|t| crate::support::time::to_utc(t).to_rfc3339()),
                "lastUsedAt": credential.last_used_at.map(|t| crate::support::time::to_utc(t).to_rfc3339()),
            })
        })
        .collect())
}

/// Issues a key pair.
///
/// The secret is in this response only. No later read can reproduce it, which is why it is
/// generated here rather than stored in a recoverable form.
pub async fn create_credential(organization_id: Uuid) -> Result<Value, String> {
    let access_key = format!("AKIA{}", crate::support::crypto::random_token(12).to_uppercase());
    let secret_key = crate::support::crypto::random_token(30);

    let created = create!(S3Credential {
        organization_id: organization_id,
        access_key: &access_key,
        secret_key: &secret_key,
        label: "dashboard",
    })
    .await
    .map_err(|e| e.to_string())?;

    Ok(json!({
        "id": created.id.to_string(),
        "accessKey": access_key,
        "secretKey": secret_key,
        "label": "dashboard",
    }))
}

/// Revokes one key.
pub async fn delete_credential(organization_id: Uuid, id: Uuid) -> Result<(), String> {
    S3Credential::query()
        .filter(S3Credential::id.eq(id))
        .filter(S3Credential::organization_id.eq(organization_id))
        .delete()
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Loads a bucket, refusing one from another organization.
async fn find_bucket(organization_id: Uuid, name: &str) -> Result<Bucket, String> {
    Bucket::query()
        .filter(Bucket::organization_id.eq(organization_id))
        .filter(Bucket::name.eq(name))
        .first()
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("No such bucket: {name}"))
}

/// Lists the organization's buckets with their object counts.
pub async fn list_buckets(organization_id: Uuid) -> Result<Vec<Value>, String> {
    let buckets = Bucket::query()
        .filter(Bucket::organization_id.eq(organization_id))
        .order_by(Bucket::name.asc())
        .get()
        .await
        .map_err(|e| e.to_string())?;

    let mut out = Vec::with_capacity(buckets.len());
    for bucket in buckets {
        let count = File::query()
            .filter(File::bucket_id.eq(bucket.id))
            .filter(File::is_deleted.eq(false))
            .count()
            .await
            .map_err(|e| e.to_string())?;

        out.push(json!({
            "name": bucket.name,
            "objects": count,
            "createdAt": bucket.created_at.map(|t| crate::support::time::to_utc(t).to_rfc3339()),
        }));
    }

    Ok(out)
}

/// Creates a bucket from a JSON body.
pub async fn create_bucket(organization_id: Uuid, body: &[u8]) -> Result<Value, String> {
    let payload: Value = serde_json::from_slice(body).map_err(|_| "The request body is not valid JSON".to_owned())?;

    let name = payload
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "A bucket name is required".to_owned())?
        .trim()
        .to_owned();

    crate::services::s3::validate_bucket_name(&name).map_err(|e| e.message)?;

    if find_bucket(organization_id, &name).await.is_ok() {
        return Err(format!("The bucket \"{name}\" already exists"));
    }

    let created = create!(Bucket {
        name: &name,
        organization_id: organization_id,
    })
    .await
    .map_err(|e| e.to_string())?;

    Ok(json!({
        "name": created.name,
        "objects": 0,
    }))
}

/// Deletes an empty bucket.
pub async fn delete_bucket(organization_id: Uuid, name: &str) -> Result<(), String> {
    let bucket = find_bucket(organization_id, name).await?;

    let count = File::query()
        .filter(File::bucket_id.eq(bucket.id))
        .filter(File::is_deleted.eq(false))
        .count()
        .await
        .map_err(|e| e.to_string())?;

    if count > 0 {
        return Err(format!(
            "The bucket \"{name}\" still holds {count} object(s). Delete them first."
        ));
    }

    Bucket::query()
        .filter(Bucket::id.eq(bucket.id))
        .filter(Bucket::organization_id.eq(organization_id))
        .delete()
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Lists a bucket's objects, with an optional delimiter grouping.
pub async fn list_objects(
    organization_id: Uuid,
    bucket_name: &str,
    prefix: &str,
    delimiter: Option<&str>,
) -> Result<Value, String> {
    let bucket = find_bucket(organization_id, bucket_name).await?;

    let objects = File::query()
        .filter(File::bucket_id.eq(bucket.id))
        .filter(File::is_deleted.eq(false))
        .filter(File::s3_key.like(format!("{prefix}%")))
        .order_by(File::s3_key.asc())
        .limit(1000)
        .get()
        .await
        .map_err(|e| e.to_string())?;

    let mut files = Vec::new();
    let mut folders: Vec<String> = Vec::new();
    let mut seen_folders = std::collections::HashSet::new();

    for object in objects {
        let Some(key) = object.s3_key.clone() else {
            continue;
        };

        // A delimiter groups a key into a folder entry rather than listing it directly.
        if let Some(delimiter) = delimiter.filter(|d| !d.is_empty()) {
            let remainder = key.strip_prefix(prefix).unwrap_or(&key);
            if let Some(position) = remainder.find(delimiter) {
                let folder = format!("{prefix}{}", &remainder[..position + delimiter.len()]);
                if seen_folders.insert(folder.clone()) {
                    folders.push(folder);
                }
                continue;
            }
        }

        files.push(json!({
            "key": key,
            // The download address is `/f/<public_id>`, not `/f/<key>`.
            //
            // `download::serve` resolves its id against `files.public_id`; an S3 key matches
            // no row, so a link built from `key` answered 404 for every object. The page needs
            // this id and the key is not a substitute for it.
            "publicId": object.public_id,
            "name": object.file_name,
            "sizeBytes": object.size_bytes,
            "humanSize": format_bytes(object.size_bytes),
            "mimeType": object.mime_type,
            "etag": object.file_hash,
            "createdAt": object.created_at.map(|t| crate::support::time::to_utc(t).to_rfc3339()),
        }));
    }

    Ok(json!({
        "bucket": bucket_name,
        "prefix": prefix,
        "folders": folders,
        "files": files,
    }))
}

/// Uploads one object from a multipart form.
///
/// The form is read into memory: a dashboard upload is a single file chosen in a browser,
/// and the S3 surface is the path for anything large.
pub async fn upload_object(
    pool: &BotPool,
    organization_id: Uuid,
    bucket_name: &str,
    request: Request,
    uploader_user_id: Option<Uuid>,
) -> Result<Value, String> {
    let bucket = find_bucket(organization_id, bucket_name).await?;

    let body = crate::http::body::read_body(request).await?;
    let content_type = request_content_type_hint(&body);

    // The key comes from a `key` field or, failing that, the file name. Reading a multipart
    // body by hand would duplicate what the framework already parses, so the form is
    // expected as a simple JSON envelope here; the S3 surface is the binary path.
    let payload: Value = serde_json::from_slice(&body).map_err(|_| "The request body is not valid JSON".to_owned())?;

    let key = payload
        .get("key")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "A key is required".to_owned())?
        .trim()
        .to_owned();

    if key.is_empty() || key.starts_with('/') {
        return Err("The key must be a non-empty relative path".to_owned());
    }

    let file = crate::services::object::write_object(
        pool,
        organization_id,
        bucket.id,
        &key,
        &body,
        content_type.as_deref().unwrap_or("application/octet-stream"),
    )
    .await
    .map_err(|e| e.to_string())?;

    // The uploader is recorded separately from Telegram's numeric sender id, so the
    // dashboard can attribute an object to a person.
    if let Some(user_id) = uploader_user_id {
        update!(File::query().filter(File::id.eq(file.id)) {
            uploader_user_id: Some(user_id),
        })
        .await
        .map_err(|e| e.to_string())?;
    }

    Ok(json!({
        "key": key,
        "sizeBytes": file.size_bytes,
        "humanSize": format_bytes(file.size_bytes),
        "etag": file.file_hash,
    }))
}

/// A best-effort content type from the body's first bytes.
fn request_content_type_hint(_body: &[u8]) -> Option<String> {
    None
}

/// Stores bytes into a bucket at `key`, and returns the row the dashboard needs.
///
/// ## Why this exists beside `upload_object`
///
/// `upload_object` reads a JSON `{key}` envelope and takes the body AS the object, which is
/// fine for a scripted client and impossible for a browser: a browser posts
/// `multipart/form-data`, and the framework has already parsed it by the time a handler sees
/// the request. Rather than make the caller base64 a file into JSON — which inflates it by a
/// third and holds it all in memory — the browser path hands the bytes here directly.
///
/// The two share `object::write_object`, so the storage shape is identical: the same chunking,
/// the same Telegram send, the same `file_parts` rows. Only the way the bytes arrive differs.
///
/// ## The returned shape is camelCase
///
/// This is a dashboard response, and the Inertia props the same page consumes are camelCase
/// (`sizeBytes`, `humanSize`). The public uploader answers snake_case because it restores a
/// TypeScript endpoint whose response a client already parses; this one has no such legacy
/// and follows the port's own convention.
pub async fn upload_bytes_into_bucket(
    pool: &BotPool,
    organization_id: Uuid,
    bucket_name: &str,
    key: &str,
    body: &[u8],
    content_type: &str,
    uploader_user_id: Option<Uuid>,
) -> Result<Value, String> {
    let bucket = find_bucket(organization_id, bucket_name).await?;

    let file = crate::services::object::write_object(pool, organization_id, bucket.id, key, body, content_type)
        .await
        .map_err(|error| error.to_string())?;

    // Telegram's numeric sender is the bot, not the person. Recording the person separately
    // is what lets the dashboard attribute an object to a member.
    if let Some(user_id) = uploader_user_id {
        update!(File::query().filter(File::id.eq(file.id)) {
            uploader_user_id: Some(user_id),
        })
        .await
        .map_err(|error| error.to_string())?;
    }

    Ok(json!({
        "key": key,
        "name": key.rsplit('/').next().unwrap_or(key),
        "sizeBytes": file.size_bytes,
        "humanSize": format_bytes(file.size_bytes),
        "mimeType": content_type,
        "etag": file.file_hash,
        "publicId": file.public_id,
    }))
}

/// Copies an object within a bucket.
pub async fn copy_object(organization_id: Uuid, bucket_name: &str, body: &[u8]) -> Result<Value, String> {
    let bucket = find_bucket(organization_id, bucket_name).await?;

    let payload: Value = serde_json::from_slice(body).map_err(|_| "The request body is not valid JSON".to_owned())?;

    let source = payload
        .get("source")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "A source key is required".to_owned())?;
    let destination = payload
        .get("destination")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "A destination key is required".to_owned())?;

    let file = File::query()
        .filter(File::bucket_id.eq(bucket.id))
        .filter(File::s3_key.eq(source))
        .filter(File::is_deleted.eq(false))
        .first()
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("No such object: {source}"))?;

    let pool = BotPool::new(Vec::new(), 1, 0);
    crate::services::object::copy_object(&pool, bucket.id, destination, &file)
        .await
        .map_err(|e| e.to_string())?;

    Ok(json!({ "key": destination }))
}

/// Moves an object or a folder prefix.
///
/// A folder move is a copy-then-delete per object, which is what the S3 protocol requires:
/// there is no rename in S3, so the dashboard's "move" has always been a copy plus a delete.
pub async fn move_object(organization_id: Uuid, bucket_name: &str, body: &[u8]) -> Result<(), String> {
    let bucket = find_bucket(organization_id, bucket_name).await?;

    let payload: Value = serde_json::from_slice(body).map_err(|_| "The request body is not valid JSON".to_owned())?;

    let from = payload
        .get("from")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "A source key is required".to_owned())?;
    let to = payload
        .get("to")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "A destination key is required".to_owned())?;

    if from == to {
        return Ok(());
    }

    let objects = File::query()
        .filter(File::bucket_id.eq(bucket.id))
        .filter(File::is_deleted.eq(false))
        .filter(File::s3_key.like(format!("{from}%")))
        .get()
        .await
        .map_err(|e| e.to_string())?;

    if objects.is_empty() {
        return Err(format!("No object matches {from}"));
    }

    let pool = BotPool::new(Vec::new(), 1, 0);

    for object in objects {
        let Some(key) = object.s3_key.clone() else {
            continue;
        };

        let destination = format!("{to}{}", &key[from.len()..]);
        crate::services::object::copy_object(&pool, bucket.id, &destination, &object)
            .await
            .map_err(|e| e.to_string())?;

        update!(File::query().filter(File::id.eq(object.id)) {
            is_deleted: true,
        })
        .await
        .map_err(|e| e.to_string())?;
    }

    Ok(())
}

/// Deletes one object.
pub async fn delete_object(organization_id: Uuid, bucket_name: &str, key: &str) -> Result<(), String> {
    let bucket = find_bucket(organization_id, bucket_name).await?;

    update!(File::query()
        .filter(File::bucket_id.eq(bucket.id))
        .filter(File::s3_key.eq(key))
        .filter(File::is_deleted.eq(false)) {
        is_deleted: true,
    })
    .await
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// Downloads one object as a browser response.
pub async fn download_object(
    pool: &BotPool,
    organization_id: Uuid,
    bucket_name: &str,
    key: &str,
) -> Result<Response, String> {
    let bucket = find_bucket(organization_id, bucket_name).await?;

    let file = File::query()
        .filter(File::bucket_id.eq(bucket.id))
        .filter(File::s3_key.eq(key))
        .filter(File::is_deleted.eq(false))
        .first()
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("No such object: {key}"))?;

    let parts = crate::services::object::object_parts(&file)
        .await
        .map_err(|e| e.to_string())?;

    let sources: Vec<crate::services::storage::ObjectPartSource> = parts
        .into_iter()
        .map(|part| crate::services::storage::ObjectPartSource {
            telegram_file_id: part.telegram_file_id,
            size_bytes: part.size_bytes,
            stored_size_bytes: part.stored_size_bytes,
            compression_algorithm: part.compression_algorithm,
            part_number: part.part_number,
        })
        .collect();

    let total = file.size_bytes.max(0) as u64;
    let bytes = crate::services::storage::read_range(pool, &sources, 0, total.saturating_sub(1))
        .await
        .map_err(|e| e.to_string())?;

    let disposition = crate::support::disposition::content_disposition("attachment", &file.file_name);

    let mut response = Response::new((StatusCode::OK, bytes));
    response = response
        .with_header("content-type", file.mime_type.clone())
        .with_header("content-disposition", disposition);

    Ok(response)
}

/// The users in an organization, for a member list.
pub async fn organization_members(organization_id: Uuid) -> Result<Vec<Value>, String> {
    let members = Member::query()
        .filter(Member::organization_id.eq(organization_id))
        .get()
        .await
        .map_err(|e| e.to_string())?;

    let mut out = Vec::with_capacity(members.len());

    for member in members {
        let user_id = member.user_id.parse::<Uuid>().ok();
        let user = match user_id {
            Some(id) => User::query().filter(User::id.eq(id)).first().await.ok().flatten(),
            None => None,
        };

        out.push(json!({
            "userId": member.user_id,
            "role": member.role,
            "email": user.as_ref().map(|u| u.email.clone()),
            "name": user.as_ref().map(|u| u.name.clone()),
        }));
    }

    Ok(out)
}

/// An object's metadata, for the info panel.
pub async fn object_info(organization_id: Uuid, bucket_name: &str, key: &str) -> Result<Value, String> {
    let bucket = find_bucket(organization_id, bucket_name).await?;

    let file = File::query()
        .filter(File::bucket_id.eq(bucket.id))
        .filter(File::s3_key.eq(key))
        .filter(File::is_deleted.eq(false))
        .first()
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("No such object: {key}"))?;

    let parts = FilePart::query()
        .filter(FilePart::file_id.eq(file.id))
        .count()
        .await
        .map_err(|e| e.to_string())?;

    Ok(json!({
        "key": key,
        "name": file.file_name,
        "sizeBytes": file.size_bytes,
        "humanSize": format_bytes(file.size_bytes),
        "mimeType": file.mime_type,
        "etag": file.file_hash,
        "parts": parts,
        "createdAt": file.created_at.map(|t| crate::support::time::to_utc(t).to_rfc3339()),
    }))
}

/// A JSON response with a status.
pub fn json_response(status: StatusCode, body: Value) -> Response {
    Response::new((status, Json(body)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_formatting_covers_the_unit_boundaries() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(-1), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1024), "1.00 KB");
        assert_eq!(format_bytes(1536), "1.50 KB");
        assert_eq!(format_bytes(1024 * 1024), "1.00 MB");
        assert_eq!(format_bytes(1024 * 1024 * 1024), "1.00 GB");
    }
}
