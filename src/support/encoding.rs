//! Encoding helpers shared by the S3 surface and the share links.

use base64::Engine as _;

/// Base64url without padding — the form share tokens and signed payloads use.
pub fn base64url_encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// Decodes base64url, tolerating padded input.
///
/// Clients that paste a token may re-pad it; accepting both keeps a working link working.
pub fn base64url_decode(value: &str) -> Option<Vec<u8>> {
    let trimmed = value.trim_end_matches('=');
    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(trimmed).ok()
}

/// Percent-encodes a path segment the way SigV4 requires: everything except the unreserved
/// characters `A-Z a-z 0-9 - _ . ~`, with `/` preserved when the value is a key path.
pub fn uri_encode(value: &str, encode_slash: bool) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        let unreserved = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if unreserved || (!encode_slash && byte == b'/') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Trims a value that may have arrived quoted in `.env`.
pub fn unquote(value: &str) -> &str {
    let trimmed = value.trim();
    trimmed.trim_matches('"').trim_matches('\'')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64url_round_trips() {
        let encoded = base64url_encode(b"hello world");
        assert_eq!(encoded, "aGVsbG8gd29ybGQ");
        assert_eq!(base64url_decode(&encoded).unwrap(), b"hello world");
        assert_eq!(base64url_decode("aGVsbG8gd29ybGQ=").unwrap(), b"hello world");
    }

    #[test]
    fn uri_encode_keeps_unreserved_and_slash() {
        assert_eq!(uri_encode("/a b/c~d.txt", false), "/a%20b/c~d.txt");
        assert_eq!(uri_encode("/a b/c", true), "%2Fa%20b%2Fc");
    }
}
