//! Building a `Content-Disposition` header that survives a non-ASCII file name.
//!
//! ## Why this is not just `filename="<name>"`
//!
//! An HTTP header value is a byte string, so a name the user typed — `文件.txt`,
//! `файл.txt`, `cat😀.png` — cannot be placed in it raw. In the TypeScript service this was
//! a live 500: `new Response(..., { headers })` threw `TypeError: Cannot convert argument
//! to a ByteString`, so the file was undownloadable purely because of what it was named.
//!
//! The fix is RFC 6266 §4.3: send an ASCII-only `filename="…"` for clients that understand
//! only that form, plus `filename*=UTF-8''<percent-encoded>` carrying the real name. Every
//! current browser and curl prefer `filename*`; the rest still get an honest approximation
//! rather than an error.
//!
//! ## Why one function owns the whole value
//!
//! The previous code returned a sanitised name and four call sites each wrapped it in their
//! own `inline; filename="…"` template. That is how the crash survived: the sanitiser looked
//! like the safety net but only removed quotes and newlines — it never made the value ASCII,
//! and could not, because the quoting belonged to the caller. Owning the whole header value
//! here makes the ASCII guarantee where it is actually emitted.

/// Used when a name sanitises away to nothing.
const FALLBACK_NAME: &str = "download";

/// Removes characters that would terminate or corrupt a quoted header parameter.
pub fn sanitize_filename_header(file_name: &str) -> String {
    file_name
        // Quotes and backslashes would terminate or escape the quoted string.
        .chars()
        .filter(|c| *c != '"' && *c != '\\' && !c.is_control())
        .collect()
}

/// Reduces a name to printable ASCII, for clients that ignore `filename*`.
///
/// Only reached for a non-ASCII name, where no faithful ASCII form exists. A non-ASCII run
/// collapses to a single `_`, so `文件.txt` becomes `_.txt` — the extension survives, which
/// is the point of the fallback: such a client should still save a file it can open.
fn ascii_fallback(file_name: &str) -> String {
    let mut out = String::with_capacity(file_name.len());
    let mut in_run = false;

    for character in file_name.chars() {
        let printable = ('\u{20}'..='\u{7e}').contains(&character);
        if !printable {
            if !in_run {
                out.push('_');
                in_run = true;
            }
            continue;
        }
        in_run = false;
        // A bare `%` in a fallback invites a client to percent-decode it, and `;` ends the
        // parameter in some parsers.
        if character == '%' || character == ';' {
            out.push('_');
        } else {
            out.push(character);
        }
    }

    // Collapse repeated underscores, then trim.
    while out.contains("__") {
        out = out.replace("__", "_");
    }
    out.trim().to_owned()
}

/// Percent-encodes per RFC 5987, using UTF-8 bytes so an emoji is encoded correctly.
///
/// Deliberately encodes more than `attr-char` requires: leaving `&`, `'` or `*` raw makes
/// the value fragile to copy-paste and to any intermediary that re-parses it. Everything
/// outside `A-Za-z0-9._-` is encoded, which is valid, unambiguous and survives transport.
fn encode_rfc5987(file_name: &str) -> String {
    let mut out = String::with_capacity(file_name.len() * 3);
    for byte in file_name.as_bytes() {
        let character = *byte as char;
        if character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-') {
            out.push(character);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Builds a complete, transport-safe `Content-Disposition` value.
pub fn content_disposition(disposition: &str, file_name: &str) -> String {
    let sanitized = sanitize_filename_header(file_name).trim().to_owned();
    let name = if sanitized.is_empty() {
        FALLBACK_NAME.to_owned()
    } else {
        sanitized
    };

    // The common case: a name that is already printable ASCII. Emitting only `filename=`
    // keeps the header identical to what every client has always received, and keeps
    // `filename*` out of the logs where it is just noise.
    if name.chars().all(|c| ('\u{20}'..='\u{7e}').contains(&c)) {
        return format!("{disposition}; filename=\"{name}\"");
    }

    // Non-ASCII: BOTH parameters. The fallback is what a client without `filename*` uses,
    // and it must never be empty.
    let fallback = ascii_fallback(&name);
    let fallback = if fallback.is_empty() { FALLBACK_NAME } else { &fallback };

    format!(
        "{disposition}; filename=\"{fallback}\"; filename*=UTF-8''{}",
        encode_rfc5987(&name)
    )
}

/// Whether a file should be shown in the browser rather than downloaded.
///
/// Images, video, audio and PDF render inline; everything else is an attachment. A file
/// that cannot render would show a blank tab, which reads as a broken link.
pub fn should_render_inline(mime_type: &str) -> bool {
    let essence = mime_type.split(';').next().unwrap_or_default().trim();

    essence.starts_with("image/")
        || essence.starts_with("video/")
        || essence.starts_with("audio/")
        || essence == "application/pdf"
        || essence == "text/plain"
}

/// The MIME type of a container Telegram may have re-encoded.
///
/// Telegram's CDN serves a re-encoded file with the opaque type `application/octet-stream`
/// and reveals the real container only in the `file_path` it returns from `getFile` — for
/// example `animations/file_1.mp4` for an uploaded GIF. The table is deliberately small: it
/// covers only the formats Telegram produces, and anything else keeps the caller's own type.
pub fn mime_from_path(file_path: &str) -> Option<&'static str> {
    let extension = file_path.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase())?;

    match extension.as_str() {
        "mp4" => Some("video/mp4"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "png" => Some("image/png"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        "mp3" => Some("audio/mpeg"),
        "m4a" => Some("audio/mp4"),
        "ogg" | "oga" => Some("audio/ogg"),
        "webm" => Some("video/webm"),
        "pdf" => Some("application/pdf"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_names_keep_the_simple_form() {
        assert_eq!(
            content_disposition("attachment", "laporan.pdf"),
            "attachment; filename=\"laporan.pdf\""
        );
    }

    #[test]
    fn a_non_ascii_name_gets_both_parameters() {
        let header = content_disposition("inline", "文件.txt");
        assert!(header.starts_with("inline; filename=\""));
        assert!(header.contains("filename*=UTF-8''"));
        // Every byte of the header must be a valid header value.
        assert!(header.is_ascii(), "header was not ASCII: {header}");
        // The real name survives percent-encoded.
        assert!(header.contains("%E6%96%87%E4%BB%B6.txt"));
    }

    #[test]
    fn an_emoji_is_encoded_as_utf8_bytes() {
        let header = content_disposition("attachment", "cat😀.png");
        assert!(header.is_ascii());
        // U+1F600 is F0 9F 98 80 in UTF-8.
        assert!(header.contains("%F0%9F%98%80"));
    }

    #[test]
    fn quotes_and_control_characters_are_removed() {
        assert_eq!(sanitize_filename_header("a\"b\\c"), "abc");
        assert_eq!(sanitize_filename_header("a\r\nb"), "ab");
    }

    #[test]
    fn an_empty_name_falls_back() {
        assert_eq!(
            content_disposition("attachment", ""),
            "attachment; filename=\"download\""
        );
        assert_eq!(
            content_disposition("attachment", "  "),
            "attachment; filename=\"download\""
        );
    }

    #[test]
    fn inline_rendering_covers_the_renderable_types() {
        assert!(should_render_inline("image/png"));
        assert!(should_render_inline("video/mp4"));
        assert!(should_render_inline("application/pdf"));
        assert!(!should_render_inline("application/zip"));
        assert!(!should_render_inline("application/octet-stream"));
    }

    #[test]
    fn telegram_container_types_are_translated() {
        assert_eq!(mime_from_path("animations/file_1.mp4"), Some("video/mp4"));
        assert_eq!(mime_from_path("documents/file_1.PNG"), Some("image/png"));
        assert_eq!(mime_from_path("documents/file_1.xyz"), None);
        assert_eq!(mime_from_path("noextension"), None);
    }
}
