//! The XML bodies the S3 surface returns.
//!
//! Every shape here matches `presentation/s3/xml.ts` byte for byte, because aws-cli, rclone,
//! the AWS SDKs and the Docker registry client parse them. The element order is part of the
//! contract, not a formatting choice.

use chrono::{DateTime, Utc};

/// Escapes the five XML metacharacters. `&` must be replaced first or the others double-escape.
pub fn escape_xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Decodes the character references an XML producer may put around a value.
///
/// Only what this parser can be handed: the five metacharacter entities plus numeric
/// references (`&#38;`, `&#x26;`). Anything unrecognised is copied through verbatim, because
/// inventing a replacement would delete a key the client never asked to delete.
///
/// This is a single left-to-right pass rather than a chain of `replace` calls, and that is
/// load-bearing: chained replacements decode their own output, so a key escaped as
/// `&amp;lt;` (the literal text `&lt;`) came back as `<`.
pub fn unescape_xml(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut cursor = 0usize;

    while let Some(amp) = value[cursor..].find('&') {
        out.push_str(&value[cursor..cursor + amp]);
        let after = cursor + amp;

        // A well-formed entity is short: `&quot;` is the longest named one, and a numeric
        // reference stays well below this bound. The lower bound is what keeps `&;` — where
        // the `;` is adjacent to the `&` — from producing an empty, inverted slice.
        let entity = value[after..]
            .find(';')
            .filter(|offset| (2..=10).contains(offset))
            .map(|offset| &value[after + 1..after + offset]);

        match entity.map(|text| (text, decode_entity(text))) {
            Some((text, Some(decoded))) => {
                out.push(decoded);
                cursor = after + text.len() + 2;
            }
            _ => {
                // Not an entity this parser knows: keep the `&` and carry on.
                out.push('&');
                cursor = after + 1;
            }
        }
    }

    out.push_str(&value[cursor..]);
    out
}

/// One entity body (the text between `&` and `;`) as the character it stands for.
fn decode_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => return Some('&'),
        "lt" => return Some('<'),
        "gt" => return Some('>'),
        "quot" => return Some('"'),
        "apos" => return Some('\''),
        _ => {}
    }

    let digits = entity.strip_prefix('#')?;
    let code = match digits.strip_prefix(['x', 'X']) {
        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
        None => digits.parse::<u32>().ok()?,
    };

    char::from_u32(code)
}

/// An ISO-8601 timestamp with millisecond precision dropped, matching `Date#toISOString`.
pub fn iso_date(date: DateTime<Utc>) -> String {
    date.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// A key or prefix, escaped either as XML or percent-encoded when `encoding_type` is `url`.
pub fn encode_key(value: &str, encoding_type: Option<&str>) -> String {
    match encoding_type {
        Some("url") => percent_encoding::utf8_percent_encode(value, percent_encoding::NON_ALPHANUMERIC).to_string(),
        _ => escape_xml(value),
    }
}

/// One object in a listing.
pub struct ListedObject<'a> {
    pub key: &'a str,
    pub size_bytes: i64,
    pub etag: &'a str,
    pub last_modified: DateTime<Utc>,
    /// Selected by the store but not emitted; kept so the struct mirrors the row.
    pub mime_type: &'a str,
}

fn contents_xml(objects: &[ListedObject<'_>], encoding_type: Option<&str>) -> String {
    objects
        .iter()
        .map(|o| {
            format!(
                "<Contents>\n    <Key>{}</Key>\n    <LastModified>{}</LastModified>\n    <ETag>\"{}\"</ETag>\n    \
                 <Size>{}</Size>\n    <StorageClass>STANDARD</StorageClass>\n  </Contents>",
                encode_key(o.key, encoding_type),
                iso_date(o.last_modified),
                o.etag,
                o.size_bytes
            )
        })
        .collect::<Vec<_>>()
        .join("")
}

fn common_prefixes_xml(prefixes: &[String], encoding_type: Option<&str>) -> String {
    prefixes
        .iter()
        .map(|p| {
            format!(
                "<CommonPrefixes>\n    <Prefix>{}</Prefix>\n  </CommonPrefixes>",
                encode_key(p, encoding_type)
            )
        })
        .collect::<Vec<_>>()
        .join("")
}

/// `GET /` — the buckets the caller owns.
pub fn list_buckets_xml(buckets: &[(String, DateTime<Utc>)]) -> String {
    let entries = buckets
        .iter()
        .map(|(name, created)| {
            format!(
                "<Bucket>\n      <Name>{}</Name>\n      <CreationDate>{}</CreationDate>\n    </Bucket>",
                escape_xml(name),
                iso_date(*created)
            )
        })
        .collect::<Vec<_>>()
        .join("");

    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<ListAllMyBucketsResult \
         xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\n  <Buckets>\n    {entries}\n  </Buckets>\n\
         </ListAllMyBucketsResult>"
    )
}

/// `GET /{bucket}?versioning` — an empty configuration, since versioning is not implemented.
pub fn bucket_versioning_configuration_xml() -> String {
    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<VersioningConfiguration \
     xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"/>"
        .to_owned()
}

/// `GET /{bucket}` — the ListObjects (v1) result.
#[allow(clippy::too_many_arguments)]
pub fn list_bucket_result_xml(
    bucket_name: &str,
    objects: &[ListedObject<'_>],
    prefixes: &[String],
    is_truncated: bool,
    marker: Option<&str>,
    max_keys: i64,
    prefix: &str,
    delimiter: Option<&str>,
    next_marker: Option<&str>,
    encoding_type: Option<&str>,
) -> String {
    let encoding = encoding_type
        .map(|t| format!("<EncodingType>{}</EncodingType>", escape_xml(t)))
        .unwrap_or_default();
    let next = next_marker
        .map(|m| format!("<NextMarker>{}</NextMarker>", encode_key(m, encoding_type)))
        .unwrap_or_default();

    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<ListBucketResult \
         xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\n  <Name>{}</Name>\n  <Prefix>{}</Prefix>\n  \
         <Marker>{}</Marker>\n  <MaxKeys>{max_keys}</MaxKeys>\n  <Delimiter>{}</Delimiter>\n  {encoding}\n  \
         <IsTruncated>{is_truncated}</IsTruncated>\n  {}\n  {}\n  {next}\n</ListBucketResult>",
        escape_xml(bucket_name),
        encode_key(prefix, encoding_type),
        encode_key(marker.unwrap_or(""), encoding_type),
        encode_key(delimiter.unwrap_or(""), encoding_type),
        contents_xml(objects, encoding_type),
        common_prefixes_xml(prefixes, encoding_type),
    )
}

/// `GET /{bucket}?list-type=2` — the ListObjectsV2 result.
#[allow(clippy::too_many_arguments)]
pub fn list_bucket_v2_result_xml(
    bucket_name: &str,
    objects: &[ListedObject<'_>],
    prefixes: &[String],
    is_truncated: bool,
    max_keys: i64,
    prefix: &str,
    delimiter: Option<&str>,
    continuation_token: Option<&str>,
    next_continuation_token: Option<&str>,
    key_count: i64,
    encoding_type: Option<&str>,
) -> String {
    let encoding = encoding_type
        .map(|t| format!("<EncodingType>{}</EncodingType>", escape_xml(t)))
        .unwrap_or_default();
    let delimiter_element = delimiter
        .map(|d| format!("<Delimiter>{}</Delimiter>", encode_key(d, encoding_type)))
        .unwrap_or_default();
    let token_element = continuation_token
        .map(|t| {
            format!(
                "<ContinuationToken>{}</ContinuationToken>",
                encode_key(t, encoding_type)
            )
        })
        .unwrap_or_default();
    let next_token_element = next_continuation_token
        .map(|t| {
            format!(
                "<NextContinuationToken>{}</NextContinuationToken>",
                encode_key(t, encoding_type)
            )
        })
        .unwrap_or_default();

    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<ListBucketResult \
         xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\n  <Name>{}</Name>\n  <Prefix>{}</Prefix>\n  \
         <MaxKeys>{max_keys}</MaxKeys>\n  <KeyCount>{key_count}</KeyCount>\n  {delimiter_element}\n  {encoding}\n  \
         {token_element}\n  <IsTruncated>{is_truncated}</IsTruncated>\n  {}\n  {}\n  {next_token_element}\n\
         </ListBucketResult>",
        escape_xml(bucket_name),
        encode_key(prefix, encoding_type),
        contents_xml(objects, encoding_type),
        common_prefixes_xml(prefixes, encoding_type),
    )
}

/// `POST /{bucket}/{key}?uploads` — the upload id the client must reuse.
pub fn initiate_multipart_upload_xml(bucket_name: &str, key: &str, upload_id: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<InitiateMultipartUploadResult \
         xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\n  <Bucket>{}</Bucket>\n  <Key>{}</Key>\n  \
         <UploadId>{upload_id}</UploadId>\n</InitiateMultipartUploadResult>",
        escape_xml(bucket_name),
        escape_xml(key)
    )
}

/// One uploaded part.
pub struct ListedPart {
    pub part_number: i32,
    pub etag: String,
    pub size_bytes: i64,
    pub created_at: DateTime<Utc>,
}

/// `GET /{bucket}/{key}?uploadId=…` — the parts received so far.
pub fn list_parts_xml(
    bucket_name: &str,
    key: &str,
    upload_id: &str,
    parts: &[ListedPart],
    part_number_marker: i64,
    max_parts: i64,
    is_truncated: bool,
) -> String {
    let body = parts
        .iter()
        .map(|p| {
            format!(
                "<Part>\n    <PartNumber>{}</PartNumber>\n    <LastModified>{}</LastModified>\n    \
                 <ETag>\"{}\"</ETag>\n    <Size>{}</Size>\n  </Part>",
                p.part_number,
                iso_date(p.created_at),
                p.etag,
                p.size_bytes
            )
        })
        .collect::<Vec<_>>()
        .join("");

    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<ListPartsResult \
         xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\n  <Bucket>{}</Bucket>\n  <Key>{}</Key>\n  \
         <UploadId>{upload_id}</UploadId>\n  <PartNumberMarker>{part_number_marker}</PartNumberMarker>\n  \
         <MaxParts>{max_parts}</MaxParts>\n  \
         <IsTruncated>{is_truncated}</IsTruncated>\n  {body}\n</ListPartsResult>",
        escape_xml(bucket_name),
        escape_xml(key)
    )
}

/// One in-progress multipart upload.
pub struct ListedUpload<'a> {
    pub key: &'a str,
    pub upload_id: &'a str,
    pub initiated_at: DateTime<Utc>,
    pub initiated_by: &'a str,
}

/// `GET /{bucket}?uploads` — the multipart uploads still open in a bucket.
///
/// The next markers are the last upload the page carried, in both parts: a key alone cannot
/// say where to resume when several uploads share it, so a client resuming from the key
/// would be handed the same upload again.
pub fn list_multipart_uploads_xml(
    bucket_name: &str,
    uploads: &[ListedUpload<'_>],
    max_uploads: i64,
    is_truncated: bool,
    key_marker: Option<&str>,
    upload_id_marker: Option<&str>,
) -> String {
    let next = match uploads.last() {
        Some(last) if is_truncated => format!(
            "<NextKeyMarker>{}</NextKeyMarker>\n  \
             <NextUploadIdMarker>{}</NextUploadIdMarker>",
            escape_xml(last.key),
            last.upload_id
        ),
        _ => String::new(),
    };
    let body = uploads
        .iter()
        .map(|u| {
            let who = if u.initiated_by.is_empty() {
                "s3"
            } else {
                u.initiated_by
            };
            format!(
                "<Upload>\n    <Key>{}</Key>\n    <UploadId>{}</UploadId>\n    \
                 <Initiator><ID>{}</ID><DisplayName>{}</DisplayName></Initiator>\n    \
                 <Owner><ID>{}</ID><DisplayName>{}</DisplayName></Owner>\n    \
                 <StorageClass>STANDARD</StorageClass>\n    <Initiated>{}</Initiated>\n  </Upload>",
                escape_xml(u.key),
                u.upload_id,
                escape_xml(who),
                escape_xml(who),
                escape_xml(who),
                escape_xml(who),
                iso_date(u.initiated_at)
            )
        })
        .collect::<Vec<_>>()
        .join("");

    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<ListMultipartUploadsResult \
         xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\n  <Bucket>{}</Bucket>\n  \
         <KeyMarker>{}</KeyMarker>\n  <UploadIdMarker>{}</UploadIdMarker>\n  {next}\n  \
         <MaxUploads>{max_uploads}</MaxUploads>\n  <IsTruncated>{is_truncated}</IsTruncated>\n  \
         {body}\n</ListMultipartUploadsResult>",
        escape_xml(bucket_name),
        key_marker.map(escape_xml).unwrap_or_default(),
        upload_id_marker.unwrap_or_default()
    )
}

/// `POST /{bucket}/{key}?uploadId=…` — the assembled object.
pub fn complete_multipart_upload_xml(bucket_name: &str, key: &str, etag: &str, location: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<CompleteMultipartUploadResult \
         xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\n  <Location>{}</Location>\n  <Bucket>{}</Bucket>\n  \
         <Key>{}</Key>\n  <ETag>\"{etag}\"</ETag>\n</CompleteMultipartUploadResult>",
        escape_xml(location),
        escape_xml(bucket_name),
        escape_xml(key)
    )
}

/// `POST /{bucket}?delete` — the per-key outcome of a batch delete.
pub fn delete_result_xml(deleted: &[String], errors: &[(String, String, String)]) -> String {
    let deleted_body = deleted
        .iter()
        .map(|key| format!("<Deleted>\n    <Key>{}</Key>\n  </Deleted>", escape_xml(key)))
        .collect::<Vec<_>>()
        .join("");
    let errors_body = errors
        .iter()
        .map(|(key, code, message)| {
            format!(
                "<Error>\n    <Key>{}</Key>\n    <Code>{code}</Code>\n    <Message>{}</Message>\n  </Error>",
                escape_xml(key),
                escape_xml(message)
            )
        })
        .collect::<Vec<_>>()
        .join("");

    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<DeleteResult \
         xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\n  {deleted_body}\n  {errors_body}\n</DeleteResult>"
    )
}

/// `PUT /{bucket}/{key}` with a copy source — the new object's identity.
pub fn copy_object_result_xml(etag: &str, last_modified: DateTime<Utc>) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<CopyObjectResult \
         xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">\n  <ETag>\"{etag}\"</ETag>\n  \
         <LastModified>{}</LastModified>\n</CopyObjectResult>",
        iso_date(last_modified)
    )
}

/// An S3 error document.
pub fn s3_error_xml(code: &str, message: &str, resource: &str, request_id: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Error>\n  <Code>{code}</Code>\n  \
         <Message>{}</Message>\n  <Resource>{}</Resource>\n  <RequestId>{request_id}</RequestId>\n  \
         <HostId>{request_id}</HostId>\n</Error>",
        escape_xml(message),
        escape_xml(resource)
    )
}

/// The keys and `quiet` flag of a `POST /{bucket}?delete` body.
///
/// The match is non-greedy so a key containing `<` is captured whole, and `quiet` accepts a
/// namespace prefix because some clients send `s3:Quiet`.
pub fn parse_delete_objects_body(body: &str) -> (Vec<String>, bool) {
    let mut keys = Vec::new();
    let mut rest = body;
    while let Some(start) = rest.find("<Key>") {
        let after = &rest[start + 5..];
        let Some(end) = after.find("</Key>") else { break };
        // The body is XML, so a key containing `&`, `<`, `>` or a quote arrives escaped.
        // Storing the escaped text addressed a key that does not exist: the delete reported
        // success and the object stayed, which is the worst of both outcomes.
        keys.push(unescape_xml(&after[..end]));
        rest = &after[end + 6..];
    }

    let quiet = {
        let lowered = body.to_ascii_lowercase();
        // `<Quiet>true</Quiet>` with an optional namespace prefix on either tag.
        let mut found = false;
        let mut cursor = 0usize;
        while let Some(pos) = lowered[cursor..].find("<quiet>").or_else(|| {
            // Look for `<prefix:quiet>`.
            let tail = &lowered[cursor..];
            tail.find(":quiet>").map(|i| i.saturating_sub(64))
        }) {
            let absolute = cursor + pos;
            let Some(close) = lowered[absolute..].find('>') else {
                break;
            };
            let value_start = absolute + close + 1;
            let Some(value_end) = lowered[value_start..].find("</") else {
                break;
            };
            if lowered[value_start..value_start + value_end].trim() == "true" {
                found = true;
                break;
            }
            cursor = value_start + value_end + 2;
        }
        found
    };

    (keys, quiet)
}

/// One part in a `CompleteMultipartUpload` body.
pub struct CompletePart {
    pub part_number: i32,
    pub etag: String,
}

/// Decodes only the quoting entities an etag can carry.
///
/// A general entity decoder would accept input the S3 surface has no reason to accept.
fn decode_xml_quoting(value: &str) -> String {
    value
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#34;", "\"")
        .replace("&#39;", "'")
}

/// The parts of a `CompleteMultipartUpload` body, in document order.
///
/// The etag capture is non-greedy and tolerates `&quot;`, which is how the AWS SDK sends a
/// quoted etag. Excluding the quote character swallowed the whole entity and made every
/// multipart completion fail with `InvalidPart`.
pub fn parse_complete_multipart_body(body: &str) -> Vec<CompletePart> {
    let mut parts = Vec::new();
    let mut rest = body;

    while let Some(start) = rest.find("<Part>") {
        let after = &rest[start + 6..];
        let Some(end) = after.find("</Part>") else { break };
        let part_xml = &after[..end];

        let part_number = part_xml
            .find("<PartNumber>")
            .and_then(|i| {
                let tail = &part_xml[i + 12..];
                tail.find("</PartNumber>").map(|e| &tail[..e])
            })
            .and_then(|n| n.trim().parse::<i32>().ok());

        let etag = part_xml.find("<ETag>").and_then(|i| {
            let tail = &part_xml[i + 6..];
            tail.find("</ETag>").map(|e| &tail[..e])
        });

        if let (Some(part_number), Some(etag)) = (part_number, etag) {
            let decoded = decode_xml_quoting(etag);
            let trimmed = decoded.trim().trim_start_matches('"').trim_end_matches('"');
            parts.push(CompletePart {
                part_number,
                etag: trimmed.to_owned(),
            });
        }

        rest = &after[end + 7..];
    }

    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_every_metacharacter() {
        assert_eq!(escape_xml("a&b<c>d\"e'f"), "a&amp;b&lt;c&gt;d&quot;e&apos;f");
    }

    #[test]
    fn unescapes_every_metacharacter() {
        assert_eq!(unescape_xml("a&amp;b&lt;c&gt;d&quot;e&apos;f"), "a&b<c>d\"e'f");
    }

    #[test]
    fn unescape_is_the_inverse_of_escape() {
        let key = "a&b<c>d\"e'f/nested/";

        assert_eq!(unescape_xml(&escape_xml(key)), key);
    }

    /// `&amp;lt;` is the escaped form of the text `&lt;`, not of `<`.
    ///
    /// Chained `replace` calls decode their own output and turn it into `<`, which would
    /// delete a key nobody named.
    #[test]
    fn a_double_escaped_entity_stays_literal() {
        assert_eq!(unescape_xml("&amp;lt;"), "&lt;");
        assert_eq!(unescape_xml("&amp;amp;"), "&amp;");
    }

    #[test]
    fn numeric_character_references_decode() {
        assert_eq!(unescape_xml("a&#38;b"), "a&b");
        assert_eq!(unescape_xml("a&#x26;b"), "a&b");
        assert_eq!(unescape_xml("&#60;"), "<");
    }

    /// Builds a listed upload for the XML tests.
    fn upload<'a>(key: &'a str, upload_id: &'a str) -> ListedUpload<'a> {
        ListedUpload {
            key,
            upload_id,
            initiated_at: chrono::DateTime::<chrono::Utc>::from_timestamp(0, 0)
                .expect("the epoch is a valid timestamp"),
            initiated_by: "s3",
        }
    }

    /// A truncated upload listing names both parts of the position to resume from.
    ///
    /// It used to name only the key, and echoed empty request markers: two uploads that share
    /// a key could not be told apart, so a resuming client was handed the same upload again.
    #[test]
    fn list_multipart_uploads_carries_both_next_markers() {
        let uploads = [upload("a/1", "u1"), upload("a/1", "u2")];

        let truncated = list_multipart_uploads_xml("b", &uploads, 2, true, Some("a/0"), Some("u0"));

        assert!(truncated.contains("<KeyMarker>a/0</KeyMarker>"));
        assert!(truncated.contains("<UploadIdMarker>u0</UploadIdMarker>"));
        assert!(truncated.contains("<NextKeyMarker>a/1</NextKeyMarker>"));
        assert!(truncated.contains("<NextUploadIdMarker>u2</NextUploadIdMarker>"));

        // A complete page has nowhere to resume to, so it carries no next markers.
        let complete = list_multipart_uploads_xml("b", &uploads, 2, false, None, None);

        assert!(!complete.contains("NextKeyMarker"));
        assert!(!complete.contains("NextUploadIdMarker"));
    }

    #[test]
    fn an_unknown_or_unterminated_entity_is_left_alone() {
        assert_eq!(unescape_xml("a&nbsp;b"), "a&nbsp;b");
        assert_eq!(unescape_xml("100% & more"), "100% & more");
        assert_eq!(unescape_xml("&"), "&");
        assert_eq!(unescape_xml("&#xZZ;"), "&#xZZ;");
        // A `;` adjacent to the `&` has no entity body between them; it must not slice
        // backwards.
        assert_eq!(unescape_xml("&;"), "&;");
        assert_eq!(unescape_xml("&&;"), "&&;");
    }

    /// A delete request may name a key that contains XML metacharacters.
    #[test]
    fn delete_body_decodes_entities_in_keys() {
        let body = "<Delete><Object><Key>a&amp;b.txt</Key></Object>\
                    <Object><Key>&lt;tag&gt;.log</Key></Object></Delete>";

        let (keys, quiet) = parse_delete_objects_body(body);

        assert_eq!(keys, vec!["a&b.txt".to_owned(), "<tag>.log".to_owned()]);
        assert!(!quiet);
    }

    #[test]
    fn list_objects_v2_uses_the_s3_result_root_element() {
        let xml = list_bucket_v2_result_xml("bucket", &[], &[], false, 1000, "", None, None, None, 0, None);
        assert!(xml.contains("<ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">"));
        assert!(xml.ends_with("</ListBucketResult>"));
        assert!(!xml.contains("ListBucketResultV2"));
    }

    #[test]
    fn complete_multipart_decodes_quoted_etag_entity() {
        let body = "<CompleteMultipartUpload><Part><PartNumber>1</PartNumber><ETag>&quot;abc&quot;</ETag></Part>\
                    </CompleteMultipartUpload>";
        let parts = parse_complete_multipart_body(body);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].part_number, 1);
        assert_eq!(parts[0].etag, "abc");
    }

    #[test]
    fn delete_body_reads_keys_and_quiet() {
        let body =
            "<Delete><Object><Key>a/b.txt</Key></Object><Object><Key>c.txt</Key></Object><Quiet>true</Quiet></Delete>";
        let (keys, quiet) = parse_delete_objects_body(body);
        assert_eq!(keys, vec!["a/b.txt", "c.txt"]);
        assert!(quiet);
    }

    #[test]
    fn delete_body_key_may_contain_angle_bracket() {
        let body = "<Delete><Object><Key>a<b.txt</Key></Object></Delete>";
        let (keys, _) = parse_delete_objects_body(body);
        assert_eq!(keys, vec!["a<b.txt"]);
    }
}
