//! Constant-time comparison, HMAC helpers, and the session-token digest.
//!
//! These are the primitives the auth middleware, the S3 verifier, and the stateless-link
//! signer all need. They live here so there is exactly one implementation of each, the
//! way `application/shared/utils/crypto.ts` was the single canonical copy.

use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

/// Compares two byte strings without leaking their contents through timing.
///
/// A length mismatch returns `false` immediately, which the TypeScript version also did;
/// the lengths are not secret, only the contents are.
pub fn timing_safe_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.ct_eq(right).into()
}

/// Compares two strings in constant time, for tokens and shared secrets.
pub fn timing_safe_compare(left: &str, right: &str) -> bool {
    timing_safe_eq(left.as_bytes(), right.as_bytes())
}

/// The SHA-256 of a session token, hex-encoded.
///
/// Sessions store only this digest, so a database read cannot mint a working cookie.
pub fn hash_session_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// An HMAC-SHA256 signature, base64url-encoded without padding.
///
/// This is the shape the legacy cookie signer and the stateless-link signer both produce.
pub fn sign_hmac_sha256_base64url(secret: &[u8], payload: &[u8]) -> String {
    use base64::Engine as _;

    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(secret).expect("HMAC accepts any key length");
    mac.update(payload);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
}

/// An HMAC-SHA256 signature, lowercase hex.
///
/// The S3 SigV4 signer needs the hex form for string-to-sign comparisons.
pub fn sign_hmac_sha256_hex(secret: &[u8], payload: &[u8]) -> String {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(secret).expect("HMAC accepts any key length");
    mac.update(payload);
    hex::encode(mac.finalize().into_bytes())
}

/// The SHA-256 of a byte slice, lowercase hex.
pub fn sha256_hex(payload: &[u8]) -> String {
    hex::encode(Sha256::digest(payload))
}

/// The SHA-256 of a byte slice, as raw bytes.
///
/// The PKCE challenge is the base64url of these bytes, not of their hex form.
pub fn sha256_bytes(payload: &[u8]) -> Vec<u8> {
    Sha256::digest(payload).to_vec()
}

/// The SHA-1 of a byte slice, lowercase hex.
///
/// S3 needs SHA-1 for `x-amz-content-sha256: STREAMING-AWS4-HMAC-SHA256-PAYLOAD` chunk
/// signatures, and for the `ETag` of a multipart part.
pub fn sha1_hex(payload: &[u8]) -> String {
    use sha1::Digest as _;
    hex::encode(sha1::Sha1::digest(payload))
}

/// A random URL-safe token, `bytes` bytes of entropy.
pub fn random_token(bytes: usize) -> String {
    use base64::Engine as _;
    use rand::RngCore as _;

    let mut buffer = vec![0u8; bytes];
    rand::rng().fill_bytes(&mut buffer);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(buffer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_time_comparison_matches_equality() {
        assert!(timing_safe_compare("abc", "abc"));
        assert!(!timing_safe_compare("abc", "abd"));
        assert!(!timing_safe_compare("abc", "abcd"));
        assert!(timing_safe_compare("", ""));
    }

    #[test]
    fn session_digest_is_stable_hex() {
        // Verified with `printf 'token' | sha256sum`.
        assert_eq!(
            hash_session_token("token"),
            "3c469e9d6c5875d37a43f353d4f88e61fcf812c66eee3457465a40b0da4153e0"
        );
    }

    #[test]
    fn hmac_matches_the_known_vector() {
        // RFC 4231 test case 2.
        assert_eq!(
            sign_hmac_sha256_hex(b"Jefe", b"what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn random_tokens_differ() {
        assert_ne!(random_token(32), random_token(32));
    }
}
