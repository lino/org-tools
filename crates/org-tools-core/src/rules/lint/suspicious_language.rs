// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

use super::ascii::{after_ascii, starts_with_ascii_ci};
use crate::diagnostic::{Diagnostic, Severity};
use crate::rules::{LintContext, LintRule};

/// Detects source blocks with unrecognized language identifiers.
///
/// Warns when a `#+BEGIN_SRC` block specifies a language that is not in the
/// known Babel language list. This is an info-level diagnostic since custom
/// or less common languages may be valid in specific configurations. The
/// comparison is case-insensitive.
///
/// **Spec:** [Languages](https://orgmode.org/manual/Languages.html),
/// [Working with Source Code](https://orgmode.org/manual/Working-with-Source-Code.html)
///
/// **org-lint:** `suspicious-language-in-src-block`
///
/// # Divergence from Emacs
///
/// Emacs validates against its runtime Babel language list, which depends on
/// loaded packages. org-tools checks against a static list of commonly known
/// languages.
pub struct SuspiciousLanguage;

/// Known Babel/org-mode source block languages.
const KNOWN_LANGUAGES: &[&str] = &[
    "asymptote",
    "awk",
    "bash",
    "c",
    "calc",
    "clojure",
    "clojurescript",
    "comint",
    "cpp",
    "css",
    "d",
    "ditaa",
    "dot",
    "elisp",
    "elixir",
    "emacs-lisp",
    "eshell",
    "f90",
    "forth",
    "fortran",
    "gnuplot",
    "go",
    "groovy",
    "haskell",
    "html",
    "java",
    "javascript",
    "js",
    "json",
    "julia",
    "kotlin",
    "latex",
    "ledger",
    "lilypond",
    "lisp",
    "lua",
    "makefile",
    "matlab",
    "maxima",
    "mermaid",
    "mscgen",
    "nix",
    "objc",
    "objective-c",
    "ocaml",
    "octave",
    "org",
    "perl",
    "php",
    "plantuml",
    "powershell",
    "python",
    "r",
    "racket",
    "ruby",
    "rust",
    "sass",
    "scala",
    "scheme",
    "screen",
    "sed",
    "sh",
    "shell",
    "sql",
    "sqlite",
    "swift",
    "tcl",
    "tex",
    "toml",
    "ts",
    "typescript",
    "vala",
    "xml",
    "yaml",
    "zsh",
];

impl LintRule for SuspiciousLanguage {
    fn id(&self) -> &'static str {
        "I001"
    }

    fn name(&self) -> &'static str {
        "suspicious-language"
    }

    fn description(&self) -> &'static str {
        "Detect unrecognized source block languages"
    }

    fn check(&self, ctx: &LintContext) -> Vec<Diagnostic> {
        let mut diagnostics = Vec::new();
        let mut offset = 0;

        for line in ctx.source.content.split('\n') {
            let raw = line.strip_suffix('\r').unwrap_or(line);
            let trimmed = raw.trim_start();
            let is_src_begin = starts_with_ascii_ci(trimmed, "#+begin_src")
                && matches!(trimmed.as_bytes().get(11), Some(b' ') | Some(b'\t'));

            if is_src_begin {
                let lang = after_ascii(trimmed, 11)
                    .split_whitespace()
                    .next()
                    .unwrap_or("");
                if !lang.is_empty() {
                    let lower = lang.to_lowercase();
                    if !KNOWN_LANGUAGES.contains(&lower.as_str()) {
                        let (line_num, col) = ctx.source.line_col(offset);
                        diagnostics.push(Diagnostic {
                            file: ctx.source.path.clone(),
                            line: line_num,
                            column: col,
                            severity: Severity::Info,
                            rule_id: self.id(),
                            rule: self.name(),
                            message: format!("unrecognized source block language '{}'", lang),
                            fix: None,
                        });
                    }
                }
            }

            offset += line.len() + 1;
        }

        diagnostics
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::source::SourceFile;

    fn check_it(input: &str) -> Vec<Diagnostic> {
        let source = SourceFile::new("test.org", input.to_string());
        let config = Config::default();
        let ctx = LintContext::new(&source, &config);
        SuspiciousLanguage.check(&ctx)
    }

    #[test]
    fn known_language() {
        assert!(check_it("#+BEGIN_SRC python\ncode\n#+END_SRC\n").is_empty());
    }

    #[test]
    fn known_language_rust() {
        assert!(check_it("#+BEGIN_SRC rust\ncode\n#+END_SRC\n").is_empty());
    }

    #[test]
    fn unknown_language() {
        let diags = check_it("#+BEGIN_SRC foobar\ncode\n#+END_SRC\n");
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].severity, Severity::Info);
        assert!(diags[0].message.contains("foobar"));
    }

    #[test]
    fn no_language_not_flagged() {
        // missing-src-language handles this case.
        assert!(check_it("#+BEGIN_SRC\ncode\n#+END_SRC\n").is_empty());
    }

    #[test]
    fn case_insensitive() {
        assert!(check_it("#+BEGIN_SRC Python\ncode\n#+END_SRC\n").is_empty());
    }
}
