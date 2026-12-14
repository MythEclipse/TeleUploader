//! An S3 error document and the response type the S3 surface uses.
//!
//! The S3 surface does not answer with `Json`: its clients parse XML, and several of them
//! look at the status code before the body. `S3Error` therefore carries the code, the
//! message, and the HTTP status AWS assigns to that code, and renders the document the way
//! `presentation/s3/errors.ts` did.

use laravel::http::{IntoResponse, Response, StatusCode};

use crate::support::xml::s3_error_xml;

/// An S3 protocol error.
#[derive(Debug, Clone)]
pub struct S3Error {
    /// The S3 error code, such as `NoSuchKey`.
    pub code: &'static str,
    pub message: String,
    pub status: StatusCode,
    /// The resource the error concerns, usually the request path.
    pub resource: String,
}

impl S3Error {
    pub fn new(
        code: &'static str,
        message: impl Into<String>,
        status: StatusCode,
        resource: impl Into<String>,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            status,
            resource: resource.into(),
        }
    }

    /// `404 NoSuchKey` — the object does not exist.
    pub fn no_such_key(key: &str, resource: impl Into<String>) -> Self {
        Self::new(
            "NoSuchKey",
            format!("The specified key does not exist: {key}"),
            StatusCode::NOT_FOUND,
            resource,
        )
    }

    /// `404 NoSuchBucket` — the bucket does not exist.
    pub fn no_such_bucket(bucket: &str, resource: impl Into<String>) -> Self {
        Self::new(
            "NoSuchBucket",
            format!("The specified bucket does not exist: {bucket}"),
            StatusCode::NOT_FOUND,
            resource,
        )
    }

    /// `404 NoSuchUpload` — the multipart upload id is unknown or already finished.
    pub fn no_such_upload(upload_id: &str, resource: impl Into<String>) -> Self {
        Self::new(
            "NoSuchUpload",
            format!("The specified multipart upload does not exist: {upload_id}"),
            StatusCode::NOT_FOUND,
            resource,
        )
    }

    /// `409 BucketAlreadyExists`.
    pub fn bucket_already_exists(bucket: &str, resource: impl Into<String>) -> Self {
        Self::new(
            "BucketAlreadyExists",
            format!("The requested bucket name is not available: {bucket}"),
            StatusCode::CONFLICT,
            resource,
        )
    }

    /// `409 BucketNotEmpty` — the bucket still holds objects.
    pub fn bucket_not_empty(bucket: &str, resource: impl Into<String>) -> Self {
        Self::new(
            "BucketNotEmpty",
            format!("The bucket you tried to delete is not empty: {bucket}"),
            StatusCode::CONFLICT,
            resource,
        )
    }

    /// `400 InvalidBucketName`.
    pub fn invalid_bucket_name(bucket: &str, resource: impl Into<String>) -> Self {
        Self::new(
            "InvalidBucketName",
            format!("The specified bucket is not valid: {bucket}"),
            StatusCode::BAD_REQUEST,
            resource,
        )
    }

    /// `400 InvalidArgument` — a query parameter or header is malformed.
    pub fn invalid_argument(message: impl Into<String>, resource: impl Into<String>) -> Self {
        Self::new("InvalidArgument", message, StatusCode::BAD_REQUEST, resource)
    }

    /// `400 InvalidURI` — a path escape cannot be decoded.
    ///
    /// This is a client error and must not be a 500: aws-cli, rclone and the Docker
    /// registry client all retry a 500, so a mistyped key would become a retry storm.
    pub fn invalid_uri(resource: impl Into<String>) -> Self {
        Self::new(
            "InvalidURI",
            "Couldn't parse the specified URI.",
            StatusCode::BAD_REQUEST,
            resource,
        )
    }

    /// `400 MalformedXML` — the request body is not the document the operation expects.
    pub fn malformed_xml(resource: impl Into<String>) -> Self {
        Self::new(
            "MalformedXML",
            "The XML you provided was not well-formed or did not validate against our published schema.",
            StatusCode::BAD_REQUEST,
            resource,
        )
    }

    /// `400 InvalidPart`.
    pub fn invalid_part(message: impl Into<String>, resource: impl Into<String>) -> Self {
        Self::new("InvalidPart", message, StatusCode::BAD_REQUEST, resource)
    }

    /// `403 AccessDenied`.
    pub fn access_denied(resource: impl Into<String>) -> Self {
        Self::new("AccessDenied", "Access Denied", StatusCode::FORBIDDEN, resource)
    }

    /// `403 SignatureDoesNotMatch`.
    pub fn signature_mismatch(resource: impl Into<String>) -> Self {
        Self::new(
            "SignatureDoesNotMatch",
            "The request signature we calculated does not match the signature you provided. \
             Check your key and signing method.",
            StatusCode::FORBIDDEN,
            resource,
        )
    }

    /// `403 RequestExpired`.
    pub fn request_expired(resource: impl Into<String>) -> Self {
        Self::new(
            "RequestExpired",
            "Request has expired.",
            StatusCode::FORBIDDEN,
            resource,
        )
    }

    /// `501 NotImplemented` — a feature the surface does not offer.
    pub fn not_implemented(message: impl Into<String>, resource: impl Into<String>) -> Self {
        Self::new("NotImplemented", message, StatusCode::NOT_IMPLEMENTED, resource)
    }

    /// `400 BadDigest` — the body does not match the hash the client signed.
    pub fn bad_digest(resource: impl Into<String>) -> Self {
        Self::new(
            "BadDigest",
            "The Content-MD5 or x-amz-content-sha256 you specified did not match what we received.",
            StatusCode::BAD_REQUEST,
            resource,
        )
    }

    /// `500 InternalError`.
    pub fn internal(message: impl Into<String>, resource: impl Into<String>) -> Self {
        Self::new("InternalError", message, StatusCode::INTERNAL_SERVER_ERROR, resource)
    }

    /// Renders the error document.
    pub fn to_xml(&self) -> String {
        let request_id = crate::support::crypto::random_token(12);
        s3_error_xml(self.code, &self.message, &self.resource, &request_id)
    }
}

impl IntoResponse for S3Error {
    fn into_response(self) -> Response {
        let request_id = crate::http::s3_headers::request_id();
        let mut headers = crate::http::s3_headers::base_headers(&request_id);
        headers.push(("content-type", "application/xml".to_owned()));

        let mut response = Response::new((
            self.status,
            crate::support::xml::s3_error_xml(self.code, &self.message, &self.resource, &request_id),
        ));
        for (name, value) in headers {
            response = response.with_header(name, value);
        }
        response
    }
}

impl std::fmt::Display for S3Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for S3Error {}

/// An XML response body.
///
/// `content-type: application/xml` and the exact string the caller built: the S3 surface
/// must not re-serialize a document it already rendered.
pub fn xml_response(status: StatusCode, body: String) -> Response {
    Response::new((status, [("content-type", "application/xml")], body))
}

/// An empty response carrying only the headers the caller set.
pub fn empty_response(status: StatusCode, headers: Vec<(&'static str, String)>) -> Response {
    let mut response = Response::new((status, ""));
    for (name, value) in headers {
        response = response.with_header(name, value);
    }
    response
}
