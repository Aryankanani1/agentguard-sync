//! Conditional GET (FR-S19, DESIGN.md §16.1): the record's validator and `If-None-Match`.

/// `"<incarnation>.<record_version>"`: within one incarnation every commit bumps the record
/// version, and the incarnation changes whenever versions could be reused (ADR-021).
pub fn etag(incarnation: u64, record_version: u64) -> String {
    format!("\"{incarnation}.{record_version}\"")
}

/// Whether any `If-None-Match` value matches `etag` of an existing record: each value is a
/// comma-separated list; a `W/` prefix is ignored (weak comparison); `*` matches.
pub fn if_none_match<'a>(values: impl IntoIterator<Item = &'a str>, etag: &str) -> bool {
    values
        .into_iter()
        .flat_map(|v| v.split(','))
        .any(|candidate| {
            let candidate = candidate.trim();
            candidate == "*" || candidate.strip_prefix("W/").unwrap_or(candidate) == etag
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn etag_is_quoted_incarnation_dot_version() {
        assert_eq!(etag(3, 17), "\"3.17\"");
    }

    #[test]
    fn matches_exact_list_weak_and_star() {
        let e = etag(3, 17);
        assert!(if_none_match(["\"3.17\""], &e));
        assert!(if_none_match(["\"1.1\" , \"3.17\""], &e));
        assert!(if_none_match(["W/\"3.17\""], &e));
        assert!(if_none_match(["*"], &e));
        assert!(if_none_match(["\"1.1\"", "\"3.17\""], &e));
    }

    #[test]
    fn does_not_match_other_versions_unquoted_or_empty() {
        let e = etag(3, 17);
        assert!(!if_none_match(["\"3.18\""], &e));
        assert!(!if_none_match(["\"2.17\""], &e));
        assert!(!if_none_match(["3.17"], &e));
        assert!(!if_none_match([""], &e));
        assert!(!if_none_match(std::iter::empty(), &e));
    }
}
