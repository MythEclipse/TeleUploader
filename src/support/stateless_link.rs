//! Self-contained download links, so a small upload needs no database read.
//!
//! A Telegram `file_id` is the only field that cannot be recomputed at request time;
//! the name, MIME type and size are all known when the upload finishes. Putting the
//! `file_id` in a signed, encrypted token therefore makes the URL itself the capability,
//! and the read path skips Postgres entirely.
//!
//! ## Encryption is about metadata, not integrity
//!
//! Versions 1 and 2 were signed but readable, so anyone with a link could decode the
//! `file_id`, the file name and the MIME type. The signature already stopped tampering.
//! Version 3 seals the body with AES-256-GCM for one narrow, real gain: a `file_id` is a
//! stable cross-bot identifier, and leaking it tells an observer which bot owns the file
//! and roughly how big it is.
//!
//! Encryption does **not** make a link safer to share. The URL is still the capability.
//! Anyone holding it can download the file; they can only no longer read what it points at.
//!
//! ## Wire format
//!
//! Compact binary rather than JSON, because this string is pasted into chat windows and
//! every byte is a character the user has to look at.
//!
//! ```text
//! byte    version
//! v3: 12-byte nonce, 16-byte GCM tag, then the sealed body
//! v1/v2: body in the clear, then 12 bytes of truncated HMAC-SHA256
//!
//! body:
//!   varint  part count
//!     v1:  varint len, file_id text, varint size, byte compression
//!     v2+: byte flags, varint len, file_id (binary if flagged, else text), varint size
//!   varint  total size
//!   string  file name
//!   string  MIME type
//!   uint32  created-at, unix seconds
//! ```
//!
//! Version 2 moved the flags byte to the start of each part. In version 1 it came after
//! the size, so a decoder had to read the `file_id` before learning how it was encoded —
//! impossible when the encoding is what the flag describes.
//!
//! ## Why version 2 exists
//!
//! A Telegram `file_id` is already base64url. Version 1 stored that string verbatim and
//! then encoded the whole payload to base64url again, so the largest field was base64url
//! inside base64url. Measured on an 84-character `file_id`: 84 bytes as text versus 63
//! decoded, a 25% cut on the dominant field for zero loss. Measured token size for a
//! two-part 30 MB `laporan-keuangan.pdf`: 319 characters (v1) versus 242 (v2).
//!
//! ## Old links keep working
//!
//! Links are pasted into chats and outlive deploys, so v1 and v2 must still decode. The
//! layouts are identical apart from the meaning of flag bit 1, and v1 never set it, so one
//! parser reads both.

use aes_gcm::aead::{Aead, KeyInit as _};
use aes_gcm::{Aes256Gcm, Nonce};
use hkdf::Hkdf;
use sha2::Sha256;

use crate::support::crypto::timing_safe_eq;
use crate::support::encoding::{base64url_decode, base64url_encode};

/// Current payload version, written by [`encode`].
const VERSION: u8 = 3;
/// Oldest payload version still accepted.
const MIN_VERSION: u8 = 1;
/// Truncated HMAC length for v1/v2: 96 bits.
const MAC_BYTES: usize = 12;
/// AES-GCM nonce length. 12 bytes is what GCM is specified for.
const NONCE_BYTES: usize = 12;
/// AES-GCM tag length: the full 128 bits, never truncated.
const TAG_BYTES: usize = 16;
/// Upper bound on parts. The largest stateless file is two chunks, so this bounds a
/// hostile payload's loop rather than describing normal traffic.
const MAX_PARTS: usize = 64;
/// Upper bound on any length-prefixed string, to bound hostile allocations.
const MAX_STRING_BYTES: usize = 512;
/// Shortest string that could plausibly be a stateless token.
///
/// A real payload is comfortably over 100 characters. 64 is a floor a 21-character
/// nanoid — the only other thing in `public_id` — cannot reach.
const MIN_TOKEN_LENGTH: usize = 64;

/// Flag bit: this part's chunk is gzip-compressed.
const FLAG_GZIP: u8 = 1 << 0;
/// Flag bit: this part's `file_id` is stored as binary rather than text.
const FLAG_FILE_ID_BINARY: u8 = 1 << 1;
/// Any bit outside this set means the payload is not ours.
const KNOWN_FLAGS: u8 = FLAG_GZIP | FLAG_FILE_ID_BINARY;

/// One stored chunk of a stateless file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatelessPart {
    pub telegram_file_id: String,
    /// Original, pre-compression size of this chunk.
    pub size_bytes: u64,
    /// Whether this chunk is gzip-compressed.
    pub gzip: bool,
}

/// Everything needed to serve a file without touching the database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatelessPayload {
    pub parts: Vec<StatelessPart>,
    /// Total size of the reassembled file.
    pub size_bytes: u64,
    pub file_name: String,
    pub mime_type: String,
    /// Creation time, unix seconds; drives `Last-Modified`.
    pub created_at: u64,
}

/// Raised internally when a payload cannot be parsed. Never escapes this module, and
/// the variant string is diagnostic only — every caller collapses it to `None`.
#[derive(Debug)]
struct Malformed(#[allow(dead_code)] &'static str);

type ParseResult<T> = Result<T, Malformed>;

/// A sequential reader with bounds checks on every access.
struct Cursor<'a> {
    buffer: &'a [u8],
    offset: usize,
}

impl<'a> Cursor<'a> {
    fn new(buffer: &'a [u8]) -> Self {
        Self { buffer, offset: 0 }
    }

    fn remaining(&self) -> usize {
        self.buffer.len().saturating_sub(self.offset)
    }

    fn byte(&mut self) -> ParseResult<u8> {
        if self.remaining() < 1 {
            return Err(Malformed("truncated: byte"));
        }
        let value = self.buffer[self.offset];
        self.offset += 1;
        Ok(value)
    }

    /// LEB128 unsigned integer, capped at 8 bytes.
    fn varint(&mut self) -> ParseResult<u64> {
        let mut result: u64 = 0;
        let mut shift = 0u32;

        for _ in 0..8 {
            let byte = self.byte()?;
            result |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(result);
            }
            shift += 7;
        }

        Err(Malformed("varint longer than 8 bytes"))
    }

    fn bytes(&mut self, length: usize) -> ParseResult<&'a [u8]> {
        if length > self.remaining() {
            return Err(Malformed("truncated: bytes"));
        }
        let slice = &self.buffer[self.offset..self.offset + length];
        self.offset += length;
        Ok(slice)
    }

    fn string(&mut self) -> ParseResult<String> {
        let length = self.varint()? as usize;
        if length > MAX_STRING_BYTES {
            return Err(Malformed("string too long"));
        }
        let bytes = self.bytes(length)?;
        String::from_utf8(bytes.to_vec()).map_err(|_| Malformed("string is not UTF-8"))
    }

    fn uint32(&mut self) -> ParseResult<u64> {
        let bytes = self.bytes(4)?;
        Ok(u64::from(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])))
    }

    /// Trailing junk means the body was not produced by this encoder.
    fn is_exhausted(&self) -> bool {
        self.offset == self.buffer.len()
    }
}

fn push_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(((value & 0x7f) as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn push_string(out: &mut Vec<u8>, value: &str) -> Result<(), String> {
    let bytes = value.as_bytes();
    if bytes.len() > MAX_STRING_BYTES {
        return Err(format!("string of {} bytes exceeds {MAX_STRING_BYTES}", bytes.len()));
    }
    push_varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
    Ok(())
}

/// Converts a Telegram `file_id` to its bytes, or `None` when that is not provably lossless.
///
/// A `file_id` is base64url today, but that is Telegram's implementation detail, not a
/// contract. Storing the decoded bytes is only safe if re-encoding reproduces the exact
/// original string; if it does not, the text is stored instead. Guessing would produce a
/// `file_id` that looks fine and fails to resolve at download time — the worst failure,
/// because it is silent until somebody clicks the link.
fn file_id_to_binary(file_id: &str) -> Option<Vec<u8>> {
    if file_id.is_empty() {
        return None;
    }
    if !file_id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }

    let bytes = base64url_decode(file_id)?;
    if bytes.is_empty() {
        return None;
    }
    // The proof: decode then re-encode must reproduce the input byte for byte.
    if base64url_encode(&bytes) != file_id {
        return None;
    }
    Some(bytes)
}

/// Reads one part's `file_id`.
fn read_file_id(cursor: &mut Cursor<'_>, binary: bool) -> ParseResult<String> {
    let length = cursor.varint()? as usize;
    if length == 0 || length > MAX_STRING_BYTES {
        return Err(Malformed("bad file_id length"));
    }
    let bytes = cursor.bytes(length)?;

    if !binary {
        return String::from_utf8(bytes.to_vec()).map_err(|_| Malformed("file_id is not UTF-8"));
    }

    let file_id = base64url_encode(bytes);
    if file_id.is_empty() {
        return Err(Malformed("empty file_id"));
    }
    Ok(file_id)
}

/// Derives the AES-256-GCM key for v3 payloads.
///
/// A separate derivation rather than the raw secret: the MAC key and the cipher key must
/// not be the same value, or a weakness in one construction could be leveraged against the
/// other. HKDF with a fixed, versioned info string gives an independent key from one
/// secret, so operators keep configuring exactly one value.
fn cipher_key(secret: &str) -> [u8; 32] {
    let hkdf = Hkdf::<Sha256>::new(Some(b"teleuploader-stateless-link"), secret.as_bytes());
    let mut key = [0u8; 32];
    hkdf.expand(b"v3-aes-256-gcm", &mut key)
        .expect("32 bytes is within HKDF-SHA256's output limit");
    key
}

/// The truncated HMAC-SHA256 over a payload body, for v1/v2.
fn mac(body: &[u8], secret: &str) -> Vec<u8> {
    use hmac::{Hmac, KeyInit, Mac};
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(body);
    mac.finalize().into_bytes()[..MAC_BYTES].to_vec()
}

/// Opens one AES-256-GCM sealed body, or `None` when the tag does not verify.
///
/// Split out so [`decode`] can try two wire layouts against the same key and nonce without
/// rebuilding the cipher each time. The nonce is already length-checked by the caller, and a
/// `None` here is indistinguishable from any other decode failure by design.
fn decrypt(cipher: &Aes256Gcm, nonce: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
    cipher
        .decrypt(&Nonce::try_from(nonce).expect("12 bytes is a valid GCM nonce"), sealed)
        .ok()
}

/// Encodes the payload body: everything except the version byte and the MAC or seal.
///
/// Shared by v2 (emitted verbatim) and v3 (encrypted). One writer means the two versions
/// cannot drift into different field orders — the kind of bug that only shows up on the
/// old links nobody tests.
fn encode_body(payload: &StatelessPayload) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    push_varint(&mut out, payload.parts.len() as u64);

    for part in &payload.parts {
        let binary = file_id_to_binary(&part.telegram_file_id);
        let mut flags = 0u8;
        if part.gzip {
            flags |= FLAG_GZIP;
        }
        if binary.is_some() {
            flags |= FLAG_FILE_ID_BINARY;
        }

        // Flags come first so the decoder knows how to read the file_id that follows.
        out.push(flags);

        match &binary {
            Some(bytes) => {
                push_varint(&mut out, bytes.len() as u64);
                out.extend_from_slice(bytes);
            }
            None => push_string(&mut out, &part.telegram_file_id)?,
        }

        push_varint(&mut out, part.size_bytes);
    }

    push_varint(&mut out, payload.size_bytes);
    push_string(&mut out, &payload.file_name)?;
    push_string(&mut out, &payload.mime_type)?;
    out.extend_from_slice(&(payload.created_at.min(u64::from(u32::MAX)) as u32).to_be_bytes());

    Ok(out)
}

/// Parses a body produced by [`encode_body`], for any accepted version.
fn decode_body(body: &[u8], version: u8) -> ParseResult<StatelessPayload> {
    let mut cursor = Cursor::new(body);

    let part_count = cursor.varint()? as usize;
    if part_count == 0 || part_count > MAX_PARTS {
        return Err(Malformed("bad part count"));
    }

    let mut parts = Vec::with_capacity(part_count);

    for _ in 0..part_count {
        // v1: length, file_id text, size, flag
        // v2+: flags, length, file_id binary-or-text, size
        // Decoded separately rather than through one clever loop, because "clever" here
        // means a reader that cannot tell where the file_id starts without first reading
        // flags it has not reached.
        let (file_id, size_bytes, gzip) = if version == 1 {
            let file_id = cursor.string()?;
            let size_bytes = cursor.varint()?;
            let flag = cursor.byte()?;
            if flag > 1 {
                return Err(Malformed("bad v1 flag"));
            }
            (file_id, size_bytes, flag == 1)
        } else {
            let flags = cursor.byte()?;
            if flags & !KNOWN_FLAGS != 0 {
                return Err(Malformed("unknown flags"));
            }
            let file_id = read_file_id(&mut cursor, flags & FLAG_FILE_ID_BINARY != 0)?;
            let size_bytes = cursor.varint()?;
            (file_id, size_bytes, flags & FLAG_GZIP != 0)
        };

        // An empty file_id would produce a URL that can never resolve; treat it as
        // malformed rather than letting it reach the Telegram lookup.
        if file_id.is_empty() {
            return Err(Malformed("empty file_id"));
        }

        parts.push(StatelessPart {
            telegram_file_id: file_id,
            size_bytes,
            gzip,
        });
    }

    let size_bytes = cursor.varint()?;
    let file_name = cursor.string()?;
    let mime_type = cursor.string()?;
    let created_at = cursor.uint32()?;

    if !cursor.is_exhausted() {
        return Err(Malformed("trailing bytes"));
    }

    Ok(StatelessPayload {
        parts,
        size_bytes,
        file_name,
        mime_type,
        created_at,
    })
}

/// Encodes a payload into a URL-safe token.
///
/// Emits version 3: an AES-256-GCM sealed body. The nonce is prepended in the clear — it is
/// not secret and the decoder needs it — and the GCM tag authenticates the ciphertext, so
/// no separate MAC is required.
pub fn encode(payload: &StatelessPayload, secret: &str) -> Result<String, String> {
    if payload.parts.is_empty() {
        return Err("cannot encode a stateless link with no parts".to_owned());
    }
    if payload.parts.len() > MAX_PARTS {
        return Err(format!("stateless link supports at most {MAX_PARTS} parts"));
    }

    let body = encode_body(payload)?;

    // A fresh random nonce per token. GCM nonces must never repeat under one key: reuse
    // leaks the XOR of two plaintexts and allows forgery.
    let mut nonce = [0u8; NONCE_BYTES];
    {
        use rand::RngCore as _;
        rand::rng().fill_bytes(&mut nonce);
    }

    let cipher = Aes256Gcm::new_from_slice(&cipher_key(secret)).expect("a 32-byte key is valid for AES-256");
    let sealed = cipher
        .encrypt(
            &Nonce::try_from(&nonce[..]).expect("12 bytes is a valid GCM nonce"),
            body.as_slice(),
        )
        .map_err(|_| "AES-GCM encryption failed".to_owned())?;

    // `sealed` is ciphertext followed by the 16-byte tag.
    let mut out = Vec::with_capacity(1 + NONCE_BYTES + sealed.len());
    out.push(VERSION);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);

    Ok(base64url_encode(&out))
}

/// Decodes and verifies a token, returning `None` for any failure.
///
/// `None` means "this is not a stateless link, look it up in the database", so a legacy
/// `/f/<nanoid>` must not error. Distinguishing "forged" from "not ours" would only give
/// an attacker a probe, and the operator cannot act on the difference.
///
/// v1 and v2 tokens are still accepted: links outlive deploys, so a format change must
/// never break a link already in the wild.
pub fn decode(token: &str, secret: &str) -> Option<StatelessPayload> {
    // Reject characters base64url never contains, so a legacy nanoid costs a scan rather
    // than a decode plus a MAC.
    if token.is_empty()
        || !token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }

    let raw = base64url_decode(token)?;
    if raw.len() < 2 {
        return None;
    }

    let version = raw[0];

    // v3: AEAD. Authenticity comes from the GCM tag, verified during decryption: a wrong
    // key, a flipped ciphertext bit, or a swapped tag all fail, so no tampered payload is
    // ever returned.
    if version == VERSION {
        if raw.len() <= 1 + NONCE_BYTES + TAG_BYTES {
            return None;
        }

        let nonce = &raw[1..1 + NONCE_BYTES];
        let sealed = &raw[1 + NONCE_BYTES..];

        let cipher = Aes256Gcm::new_from_slice(&cipher_key(secret)).ok()?;

        // TWO WIRE LAYOUTS SHARE THE VERSION BYTE, AND BOTH MUST DECODE.
        //
        // The TypeScript service wrote `version | nonce | tag | sealed` — the GCM tag in
        // its own field, between the nonce and the ciphertext. This port wrote
        // `version | nonce | sealed`, where `sealed` is `ciphertext | tag` as the
        // `aes-gcm` crate produces it. Both start `03` and both use the same key and
        // nonce length, so nothing in the header separates them.
        //
        // Measured in production: 2,320 of the 7,316 bucket-less `public_id`s are TS v3
        // tokens, and the port decoded ZERO of them — `InvalidTag` every time, because it
        // fed the 16-byte TS tag to GCM as the first 16 bytes of ciphertext. Those links
        // had all been issued to real users and every one of them was broken.
        //
        // So try the port's own layout first, then the TS one. A tag mismatch is not a
        // distinguishable failure to the caller — `decode` answers `None` for any
        // failure — so the only cost of the second attempt is one extra AES-GCM
        // verification on a token that was going to fail anyway.
        if let Some(plain) = decrypt(&cipher, nonce, sealed) {
            return decode_body(&plain, 3).ok();
        }

        // TS layout: the tag is its own 16-byte field at `[13..29]`, and the ciphertext
        // follows. GCM expects `ciphertext | tag`, so reassemble it in that order.
        let ts_tag = &raw[1 + NONCE_BYTES..1 + NONCE_BYTES + TAG_BYTES];
        let ts_sealed = &raw[1 + NONCE_BYTES + TAG_BYTES..];

        let mut reordered = Vec::with_capacity(ts_sealed.len() + TAG_BYTES);
        reordered.extend_from_slice(ts_sealed);
        reordered.extend_from_slice(ts_tag);

        if let Some(plain) = decrypt(&cipher, nonce, &reordered) {
            return decode_body(&plain, 3).ok();
        }

        return None;
    }

    // v1 / v2: signed, in the clear.
    if !(MIN_VERSION..=VERSION).contains(&version) {
        return None;
    }
    if raw.len() <= MAC_BYTES + 1 {
        return None;
    }

    let split = raw.len() - MAC_BYTES;
    let body = &raw[1..split];
    let provided = &raw[split..];

    // The MAC covers the version byte too, so downgrading v3 to v2 by flipping the first
    // byte cannot produce a body that verifies.
    let expected = mac(&raw[..split], secret);
    if !timing_safe_eq(provided, &expected) {
        return None;
    }

    decode_body(body, version).ok()
}

/// Whether a `public_id` is shaped like a stateless token rather than a nanoid.
///
/// Deliberately shape-only: no secret, no MAC check. It exists for the one place that
/// rebuilds a download URL from a stored row, where the question is "does this need an
/// `.ext` suffix?" and not "is this authentic?".
pub fn is_stateless_token(public_id: &str) -> bool {
    public_id.len() >= MIN_TOKEN_LENGTH
        && public_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Splits a `/f/<token>.<ext>` route parameter into token and extension.
///
/// The token is base64url, which never contains `.`, so the first dot is the separator.
/// Splitting on the first rather than the last keeps `archive.tar.gz` from being read as
/// token `...archive.tar`.
///
/// The extension is cosmetic: `Content-Type` and `Content-Disposition` both come from the
/// payload. It exists so a pasted link reads as a file rather than as a wall of base64.
pub fn split_token(public_id: &str) -> (&str, &str) {
    match public_id.find('.') {
        Some(dot) => (&public_id[..dot], &public_id[dot + 1..]),
        None => (public_id, ""),
    }
}

/// Builds the public download URL for a stateless file.
///
/// The extension is sanitised to `[a-z0-9]{1,16}`: it comes from a user-supplied file name,
/// and an unchecked value could inject `?`, `#` or `/` and change which path the client
/// actually requests.
pub fn build_stateless_download_url(base_url: &str, token: &str, file_name: &str) -> String {
    let origin = base_url.trim_end_matches('/');

    let extension = file_name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_lowercase())
        .unwrap_or_default();

    let safe = extension.len() <= 16
        && !extension.is_empty()
        && extension.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());

    if safe {
        format!("{origin}/f/{token}.{extension}")
    } else {
        format!("{origin}/f/{token}")
    }
}

/// Builds the canonical download URL for any `public_id`, token or legacy nanoid.
///
/// This is the single place that knows the rule, so no caller has to remember it:
/// a stateless token gets `/f/<token>.<ext>`, a legacy nanoid gets `/f/<nanoid>`.
///
/// The rule matters because both kinds share one column, so any code building a link from
/// a row must handle both. It was got wrong once: the public listing and the web API built
/// `/f/<token>` without the extension, so a file whose upload response said `…gif` showed
/// up in the dashboard as a bare token — the same file, two different links, depending on
/// which endpoint you asked.
pub fn build_download_url(base_url: &str, public_id: &str, file_name: &str) -> String {
    if is_stateless_token(public_id) {
        build_stateless_download_url(base_url, public_id, file_name)
    } else {
        format!("{}/f/{public_id}", base_url.trim_end_matches('/'))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> StatelessPayload {
        StatelessPayload {
            parts: vec![
                StatelessPart {
                    // A realistic Telegram file_id: base64url of ~63 bytes.
                    telegram_file_id: "BQACAgIAAxkBAAIBY2V4YW1wbGVmaWxlaWRmb3J0ZXN0aW5ncHVycG9zZXM".to_owned(),
                    size_bytes: 1024,
                    gzip: false,
                },
                StatelessPart {
                    telegram_file_id: "BQACAgIAAxkBAAIBZGV4YW1wbGVmaWxlaWQydGVzdGluZ3B1cnBvc2Vz".to_owned(),
                    size_bytes: 2048,
                    gzip: true,
                },
            ],
            size_bytes: 3072,
            file_name: "laporan-keuangan.pdf".to_owned(),
            mime_type: "application/pdf".to_owned(),
            created_at: 1_700_000_000,
        }
    }

    #[test]
    fn round_trips_a_two_part_payload() {
        let payload = sample();
        let token = encode(&payload, "secret").expect("encodes");
        let decoded = decode(&token, "secret").expect("decodes");
        assert_eq!(decoded, payload);
    }

    /// A v3 token in the TYPESCRIPT wire layout must decode.
    ///
    /// This is the regression that mattered: 2,320 live links were issued by the TS service,
    /// which writes `version | nonce | tag | sealed`, and the port only understood
    /// `version | nonce | sealed`. Every one of those links answered 410. The two layouts
    /// share the version byte, key, and nonce length, so nothing in the header separates
    /// them — the only way to tell is to try.
    #[test]
    fn decodes_the_typescript_wire_layout() {
        let payload = sample();
        let secret = "secret";

        // Encode with this crate, then rewrite the body into the TS order: pull the trailing
        // 16-byte GCM tag out of `sealed` and move it in front of the ciphertext.
        let token = encode(&payload, secret).expect("encodes");
        let mut raw = base64url_decode(&token).expect("token is base64url");
        assert_eq!(raw[0], VERSION);

        let body = &raw[1..];
        let split = body.len() - TAG_BYTES;
        let tag = &body[split..];

        let mut ts_raw = Vec::with_capacity(raw.len());
        ts_raw.push(VERSION);
        ts_raw.extend_from_slice(&body[..NONCE_BYTES]);
        ts_raw.extend_from_slice(tag);
        ts_raw.extend_from_slice(&body[NONCE_BYTES..split]);

        // Guard the test itself: the rewrite must have produced the documented TS order.
        // The ciphertext is `body` minus its nonce prefix and its trailing tag.
        assert_eq!(&ts_raw[1..1 + NONCE_BYTES], &body[..NONCE_BYTES]);
        assert_eq!(&ts_raw[1 + NONCE_BYTES..1 + NONCE_BYTES + TAG_BYTES], tag);
        assert_eq!(&ts_raw[1 + NONCE_BYTES + TAG_BYTES..], &body[NONCE_BYTES..split]);

        let ts_token = base64url_encode(&ts_raw);
        let decoded = decode(&ts_token, secret).expect("a TS v3 token must decode");
        assert_eq!(decoded, payload);

        // The same token must still be rejected under a different secret: trying two layouts
        // must not weaken authenticity.
        assert!(decode(&ts_token, "other-secret").is_none());

        raw.clear();
    }

    /// A body shorter than nonce+tag must not panic on the slice arithmetic.
    #[test]
    fn a_truncated_v3_body_is_refused_without_panicking() {
        let mut raw = vec![VERSION];
        raw.extend(std::iter::repeat_n(0_u8, NONCE_BYTES + TAG_BYTES));
        let token = base64url_encode(&raw);
        assert!(decode(&token, "secret").is_none());
    }

    #[test]
    fn rejects_a_wrong_secret() {
        let token = encode(&sample(), "secret").expect("encodes");
        assert!(decode(&token, "other-secret").is_none());
    }

    #[test]
    fn rejects_a_flipped_ciphertext_bit() {
        let token = encode(&sample(), "secret").expect("encodes");
        let mut raw = base64url_decode(&token).expect("valid base64url");
        // Flip a bit inside the sealed body, past the version byte and nonce.
        let index = 1 + NONCE_BYTES + 4;
        raw[index] ^= 0x01;
        assert!(decode(&base64url_encode(&raw), "secret").is_none());
    }

    #[test]
    fn rejects_a_nanoid() {
        assert!(decode("V1StGXR8_Z5jdHi6B-myT", "secret").is_none());
    }

    #[test]
    fn nanoid_is_not_a_stateless_token() {
        assert!(!is_stateless_token("V1StGXR8_Z5jdHi6B-myT"));
    }

    #[test]
    fn file_id_binary_is_lossless_or_refused() {
        // A clean base64url string round-trips.
        let id = "BQACAgIAAxkBAAIBY2V4YW1wbGU";
        assert!(file_id_to_binary(id).is_some());
        // A string with a non-base64url character is refused, not guessed at.
        assert!(file_id_to_binary("BQAC+AgI").is_none());
        assert!(file_id_to_binary("").is_none());
    }

    #[test]
    fn splits_on_the_first_dot() {
        assert_eq!(split_token("abc.def"), ("abc", "def"));
        assert_eq!(split_token("abc"), ("abc", ""));
        assert_eq!(split_token("abc.tar.gz"), ("abc", "tar.gz"));
    }

    #[test]
    fn extension_is_sanitised() {
        let url = build_stateless_download_url("https://x.test/", "tok", "a.pdf");
        assert_eq!(url, "https://x.test/f/tok.pdf");

        // A name that would inject a query is dropped rather than trusted.
        let url = build_stateless_download_url("https://x.test", "tok", "a.p?df");
        assert_eq!(url, "https://x.test/f/tok");

        let url = build_stateless_download_url("https://x.test", "tok", "noextension");
        assert_eq!(url, "https://x.test/f/tok");
    }

    #[test]
    fn canonical_url_handles_both_id_kinds() {
        let long = "a".repeat(MIN_TOKEN_LENGTH);
        assert_eq!(
            build_download_url("https://x.test", &long, "a.pdf"),
            format!("https://x.test/f/{long}.pdf")
        );
        assert_eq!(
            build_download_url("https://x.test", "nanoid123", "a.pdf"),
            "https://x.test/f/nanoid123"
        );
    }
}
