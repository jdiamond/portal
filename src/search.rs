//! Which way an incremental search looks from the cursor.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SearchDirection {
    #[default]
    Forward,
    Backward,
}

impl SearchDirection {
    #[must_use]
    pub fn opposite(self) -> Self {
        match self {
            Self::Forward => Self::Backward,
            Self::Backward => Self::Forward,
        }
    }

    /// The direction matches move in the list.
    pub fn arrow(self) -> &'static str {
        match self {
            Self::Forward => "↓",
            Self::Backward => "↑",
        }
    }
}

/// Substring search for incremental search: smart case and match positions.
///
/// A query with any uppercase character matches case-sensitively; otherwise it
/// matches case-insensitively. Positions are character indices, half-open.
pub fn match_ranges(text: &str, query: &str) -> Vec<(usize, usize)> {
    if query.is_empty() {
        return Vec::new();
    }
    let case_sensitive = query.chars().any(char::is_uppercase);
    let haystack: Vec<char> = text.chars().collect();
    let needle: Vec<char> = query.chars().collect();
    let equal = |a: char, b: char| {
        if case_sensitive {
            a == b
        } else {
            a.to_lowercase().eq(b.to_lowercase())
        }
    };
    let mut ranges = Vec::new();
    let mut start = 0;
    while start + needle.len() <= haystack.len() {
        if needle
            .iter()
            .zip(&haystack[start..start + needle.len()])
            .all(|(&want, &got)| equal(got, want))
        {
            let end = start + needle.len();
            ranges.push((start, end));
            start = end;
        } else {
            start += 1;
        }
    }
    ranges
}

/// Whether `text` contains `query`, using the same smart-case rule.
pub fn contains(text: &str, query: &str) -> bool {
    !match_ranges(text, query).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_query_matches_nothing() {
        assert!(match_ranges("anything", "").is_empty());
        assert!(!contains("anything", ""));
    }

    #[test]
    fn lowercase_query_is_case_insensitive() {
        assert!(contains("Portal", "rt"));
        assert!(contains("PORTAL", "rt"));
        assert_eq!(match_ranges("aaa", "a"), [(0, 1), (1, 2), (2, 3)]);
    }

    #[test]
    fn uppercase_in_query_switches_to_case_sensitive() {
        assert!(contains("Portal", "Port"));
        assert!(!contains("portal", "Port"));
        assert!(!contains("PORTAL", "Port"));
    }

    #[test]
    fn matches_are_substrings_not_subsequences() {
        assert!(!contains("portal", "prtl"));
        assert!(contains("portal", "ort"));
    }
}
