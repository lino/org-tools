// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Byte-safe helpers for matching ASCII keyword prefixes in arbitrary UTF-8 lines.

/// Returns `true` when `s` starts with ASCII `kw` (case-insensitive) without slicing `&str`
/// at an unverified byte offset that could fall inside a multibyte UTF-8 character.
pub(crate) fn starts_with_ascii_ci(s: &str, kw: &str) -> bool {
    s.len() >= kw.len() && s.as_bytes()[..kw.len()].eq_ignore_ascii_case(kw.as_bytes())
}

/// Returns the suffix of `s` starting at byte offset `n`, or `""` if `n` is out of bounds
/// or not a UTF-8 character boundary.
pub(crate) fn after_ascii(s: &str, n: usize) -> &str {
    s.get(n..).unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::include::parse_include_directive;
    use crate::runner::Runner;
    use crate::source::SourceFile;

    /// Verifies multibyte UTF-8 characters straddling keyword byte offsets never panic in lint or include parsing.
    #[test]
    fn multibyte_at_keyword_boundaries_never_panics() {
        let corpus = [
            "#+NA‘ME: a\n#+NA‘ME: a\n",
            "#+CAL‘x: f\n",
            "#+ATTR_OR‘: :align left\n",
            "#+TBLF‘: $2=$1\n",
            "#+BEGIN_EXPOR‘\n",
            "#+begin_sr‘ foobar\n",
            "#+SETUPFIL‘: foo.org\n",
            "#+INCLUD‘: \"file.org\" HTML\n",
            "#+OPTION‘ foobar:t\n",
            "#+filetag‘: :work:\n",
            "#+titl‘: Demo\n",
        ]
        .join("");

        let source = SourceFile::new("utf8_cut.org", corpus);
        let runner = Runner::new(Config::default());
        let _ = runner.check(&source);
        assert!(parse_include_directive("#+INCLUD‘: \"file.org\"").is_none());
        assert!(!starts_with_ascii_ci("#+NA‘ME:", "#+NAME:"));
        assert_eq!(after_ascii("#+NA‘ME:", 5), "");
    }
}
