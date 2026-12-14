//! Values that end up inside SQL text rather than as a bound parameter.

/// Escapes the characters `LIKE` treats as wildcards.
///
/// PostgreSQL's default escape character is a backslash, so `\%`, `\_` and `\\` match the
/// literal character. A prefix or search term that skipped this matches more rows than the
/// user named: `_` matches any single character and `%` matches everything. In a listing
/// that is a wrong answer; in the dashboard's move it would copy and delete objects the
/// caller never named.
pub fn escape_like(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        if matches!(character, '\\' | '%' | '_') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards_and_backslashes_are_escaped() {
        assert_eq!(escape_like("report"), "report");
        assert_eq!(escape_like("50%_off"), "50\\%\\_off");
        assert_eq!(escape_like("back\\slash"), "back\\\\slash");
    }
}
