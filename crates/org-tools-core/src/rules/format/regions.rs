// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Shared literal block detection for parsing, formatting and mutations.

/// Lists block types whose contents must be preserved verbatim.
const LITERAL_BLOCKS: &[&str] = &[
    "src", "example", "export", "quote", "verse", "center", "comment",
];

/// Identifies inclusive zero-based literal ranges, including unfinished blocks through EOF.
pub fn protected_regions(content: &str) -> Vec<(usize, usize)> {
    let mut regions = Vec::new();
    let mut open: Option<(usize, &str)> = None;
    let mut last = 0;
    for (i, line) in content.split('\n').enumerate() {
        last = i;
        let marker = line.trim();
        let Some((prefix, rest)) = marker.split_once('_') else {
            continue;
        };
        if let Some((start, kind)) = open {
            if prefix.eq_ignore_ascii_case("#+end") && rest.eq_ignore_ascii_case(kind) {
                regions.push((start, i));
                open = None;
            }
        } else if prefix.eq_ignore_ascii_case("#+begin") {
            let name = rest.split_whitespace().next().unwrap_or_default();
            if LITERAL_BLOCKS
                .iter()
                .any(|kind| kind.eq_ignore_ascii_case(name))
            {
                open = Some((i, name));
            }
        }
    }
    if let Some((start, _)) = open {
        regions.push((start, last));
    }
    regions
}

/// Checks a line against the ordered ranges returned by the scanner.
pub fn is_protected(line: usize, regions: &[(usize, usize)]) -> bool {
    let next = regions.partition_point(|&(_, end)| end < line);
    regions.get(next).is_some_and(|&(start, _)| start <= line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_src_block() {
        let content = "text\n#+BEGIN_SRC python\ncode\n#+END_SRC\ntext";
        let regions = protected_regions(content);
        assert_eq!(regions, vec![(1, 3)]);
        assert!(!is_protected(0, &regions));
        assert!(is_protected(1, &regions));
        assert!(is_protected(2, &regions));
        assert!(is_protected(3, &regions));
        assert!(!is_protected(4, &regions));
    }

    #[test]
    fn detects_lowercase_blocks() {
        let content = "#+begin_example\nstuff\n#+end_example";
        let regions = protected_regions(content);
        assert_eq!(regions, vec![(0, 2)]);
    }

    #[test]
    fn multiple_blocks() {
        let content = "#+BEGIN_SRC\na\n#+END_SRC\ntext\n#+BEGIN_EXAMPLE\nb\n#+END_EXAMPLE";
        let regions = protected_regions(content);
        assert_eq!(regions, vec![(0, 2), (4, 6)]);
    }

    #[test]
    fn no_blocks() {
        let content = "just\nplain\ntext";
        let regions = protected_regions(content);
        assert!(regions.is_empty());
    }

    /// Requires exact case-insensitive block names and protects unterminated bodies through EOF.
    #[test]
    fn exact_matching_and_eof() {
        let text = "#+begin_srcx\n#+BeGiN_SrC rust\n#+end_example\nx\n#+end_SRC\n#+begin_verse\nx";
        assert_eq!(protected_regions(text), vec![(1, 4), (5, 6)]);
    }
}
