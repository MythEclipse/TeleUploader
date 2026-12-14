//! Filesystem questions about the served directories.
//!
//! There is exactly one caller: the S3 catch-all, which has to tell a static asset from an
//! object. Keeping the resolution here rather than inline means it cannot drift from the
//! framework's own: `public/` is joined onto `config.app.base_path`, which is
//! `APP_BASE_PATH`, and the framework's static file server uses that same `public_path`.

use std::path::Path;

use laravel::config;

/// Whether `relative` names a regular file under `public/`.
///
/// ## Why this is checked instead of assumed
///
/// The S3 catch-all route matches every path, so it shadows the framework's static file
/// serving — which only runs for a request no route matched. A dashboard asset request
/// therefore reaches the S3 handler and, without this check, is answered as an object and
/// refused. Asking whether the file actually exists is what separates the two: a path that
/// resolves to a real file under `public/` is an asset, and anything else is the data plane.
///
/// ## The guards
///
/// `..` is rejected before the join, so a crafted path cannot walk out of `public/` and
/// make an arbitrary file look servable. The join is on the DECODED path for the same
/// reason the framework decodes: an encoded `%2e%2e` must be caught, not passed through.
///
/// A directory is not a file: the static server answers a directory with its `index.html`
/// or a redirect, and neither is this handler's business.
pub fn public_file_exists(relative: &str) -> bool {
    if relative.is_empty() || relative.contains("..") {
        return false;
    }

    let decoded = percent_decode(relative);
    if decoded.contains("..") {
        return false;
    }

    let candidate = config().app.public_path(decoded.trim_start_matches('/'));

    // `is_file` follows a symlink, which is what the static server does too, and returns
    // false for a directory without a second `metadata` call.
    candidate.is_file()
}

/// Percent-decodes a path, leaving it as-is when it is not valid UTF-8.
///
/// Mirrors the framework's own decode of the incoming path, so the file this function looks
/// for is the same file the static server would serve.
fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let high = (bytes[index + 1] as char).to_digit(16);
            let low = (bytes[index + 2] as char).to_digit(16);

            if let (Some(high), Some(low)) = (high, low) {
                out.push((high * 16 + low) as u8);
                index += 3;
                continue;
            }
        }

        out.push(bytes[index]);
        index += 1;
    }

    String::from_utf8(out).unwrap_or_else(|_| value.to_owned())
}

/// The extension of a path, lowercased, or `None`.
///
/// Unused today; kept beside `public_file_exists` because a caller that wants to restrict
/// which assets may fall through will want it, and it belongs with the path rules rather
/// than in a handler.
#[allow(dead_code)]
pub fn extension_of(path: &str) -> Option<String> {
    Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_lowercase)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_a_parent_traversal_before_touching_the_filesystem() {
        assert!(!public_file_exists("../Cargo.toml"));
        assert!(!public_file_exists("build/../../etc/passwd"));
    }

    #[test]
    fn rejects_a_percent_encoded_traversal() {
        // The encoded form must be caught too, or the guard is bypassable.
        assert!(!public_file_exists("%2e%2e/Cargo.toml"));
    }

    #[test]
    fn rejects_an_empty_path() {
        assert!(!public_file_exists(""));
    }

    #[test]
    fn decodes_a_percent_escaped_character() {
        assert_eq!(percent_decode("build/assets/app%2D1.js"), "build/assets/app-1.js");
    }

    #[test]
    fn leaves_a_plain_path_alone() {
        assert_eq!(percent_decode("build/assets/app-1.js"), "build/assets/app-1.js");
    }

    #[test]
    fn reports_a_lowercased_extension() {
        assert_eq!(extension_of("a/B.PNG").as_deref(), Some("png"));
        assert_eq!(extension_of("no-extension"), None);
    }
}
