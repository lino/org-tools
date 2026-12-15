// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Archive done org-mode entries to a separate file or heading.
//!
//! Spec: [§10.1 Archiving](https://orgmode.org/manual/Archiving.html)
//!
//! Entries with done TODO keywords are moved to an archive location, preserving
//! their tree structure and adding metadata properties (`:ARCHIVE_TIME:`,
//! `:ARCHIVE_FILE:`, `:ARCHIVE_OLPATH:`).

use std::path::{Path, PathBuf};

mod placement;

use crate::document::OrgDocument;
use crate::source::SourceFile;
pub use placement::{insert_archive, target_section};

/// Parsed archive target from `#+ARCHIVE:` or `--target`.
#[derive(Debug, Clone)]
pub struct ArchiveTarget {
    /// Archive file path (None = same file).
    pub file: Option<PathBuf>,
    /// Target heading in the archive file (e.g., "* Archived").
    pub heading: Option<String>,
}

/// An entry to be archived with its extracted content.
#[derive(Debug)]
pub struct ArchiveEntry {
    /// Entry title for display.
    pub title: String,
    /// The full text of the entry subtree (heading + body + children).
    pub content: String,
    /// Original file path.
    pub source_file: String,
    /// Original outline path.
    pub outline_path: String,
    /// Line range in source (start_line, end_line) for removal.
    pub start_line: usize,
    /// First line outside the subtree, counting from one.
    pub end_line: usize,
}

/// Result of an archive operation.
pub struct ArchiveResult {
    /// Modified source content (entries removed).
    pub source_content: String,
    /// Content to append to the archive file.
    pub archive_content: String,
    /// Path to the archive file.
    pub archive_path: PathBuf,
    /// Number of entries archived.
    pub archived: usize,
}

/// Parse an archive target string (e.g., `filename.org::* Archived`).
pub fn parse_archive_target(target: &str, source_path: &Path) -> ArchiveTarget {
    if let Some(pos) = target.find("::") {
        let file_part = target[..pos].trim();
        let heading_part = target[pos + 2..].trim();
        ArchiveTarget {
            file: if file_part.is_empty() {
                None
            } else {
                let base = source_path.parent().unwrap_or(Path::new("."));
                Some(base.join(file_part))
            },
            heading: if heading_part.is_empty() {
                None
            } else {
                Some(heading_part.to_string())
            },
        }
    } else if target.trim().is_empty() {
        // Default: {filename}_archive.org
        let stem = source_path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();
        let base = source_path.parent().unwrap_or(Path::new("."));
        ArchiveTarget {
            file: Some(base.join(format!("{stem}_archive.org"))),
            heading: Some("* Archived".to_string()),
        }
    } else {
        // Just a filename.
        let base = source_path.parent().unwrap_or(Path::new("."));
        ArchiveTarget {
            file: Some(base.join(target.trim())),
            heading: None,
        }
    }
}

/// Selects completed subtrees once, excluding entries already moved into an archive.
pub fn find_archivable_entries(
    source: &SourceFile,
    doc: &OrgDocument,
    filter_tags: &[String],
) -> Vec<ArchiveEntry> {
    let lines: Vec<&str> = source.content.split('\n').collect();
    let mut entries = Vec::new();
    let mut skip_until = 0;
    for (idx, entry) in doc.entries.iter().enumerate() {
        if entry.heading_line < skip_until {
            continue;
        }
        if entry
            .properties
            .keys()
            .any(|key| key.eq_ignore_ascii_case("ARCHIVE_TIME"))
        {
            skip_until = entry.subtree_end_line;
            continue;
        }
        if !entry
            .keyword
            .as_ref()
            .is_some_and(|kw| doc.todo_keywords.is_done(kw))
        {
            continue;
        }
        if !filter_tags.is_empty() {
            let inherited = doc.inherited_tags(idx);
            if !filter_tags
                .iter()
                .all(|ft| inherited.iter().any(|t| t.eq_ignore_ascii_case(ft)))
            {
                continue;
            }
        }
        let outline_path = doc.outline_path(idx).join("/");
        let subtree = &lines[entry.heading_line - 1..entry.subtree_end_line - 1];
        entries.push(ArchiveEntry {
            title: entry.title.clone(),
            content: with_metadata(subtree, &doc.file, &outline_path),
            source_file: doc.file.display().to_string(),
            outline_path,
            start_line: entry.heading_line,
            end_line: entry.subtree_end_line,
        });
        skip_until = entry.subtree_end_line;
    }
    entries
}

/// Adds metadata after any planning line, reusing an existing property drawer.
fn with_metadata(lines: &[&str], file: &Path, outline: &str) -> String {
    let mut start = 1 + usize::from(lines.get(1).is_some_and(|line| is_planning(line)));
    let drawer = lines
        .get(start)
        .is_some_and(|line| line.trim().eq_ignore_ascii_case(":PROPERTIES:"));
    start += usize::from(drawer);
    let mut text = lines[..start].join("\n");
    text.push('\n');
    if !drawer {
        text.push_str(":PROPERTIES:\n");
    }
    let now = crate::state::now_timestamp();
    text.push_str(&format!(
        ":ARCHIVE_TIME: {now}\n:ARCHIVE_FILE: {}\n:ARCHIVE_OLPATH: {outline}\n",
        file.display()
    ));
    if !drawer {
        text.push_str(":END:\n");
    }
    for line in &lines[start..] {
        text.push_str(line);
        text.push('\n');
    }
    text
}

/// Build the archive result: remove entries from source, build archive content.
pub fn build_archive(
    source: &SourceFile,
    doc: &OrgDocument,
    archive_entries: &[ArchiveEntry],
    target: &ArchiveTarget,
) -> Option<ArchiveResult> {
    if archive_entries.is_empty() {
        return None;
    }

    let lines: Vec<&str> = source.content.split('\n').collect();

    // Remove archived entries from source (from bottom to top to preserve line numbers).
    let mut source_lines: Vec<&str> = lines.clone();
    for entry in archive_entries.iter().rev() {
        let start = entry.start_line - 1; // 0-based
        let end = entry.end_line - 1; // 0-based, exclusive
        source_lines.drain(start..end);
    }
    let mut source_content = source_lines.join("\n");
    if !source_content.is_empty()
        && source.content.ends_with('\n')
        && !source_content.ends_with('\n')
    {
        source_content.push('\n');
    }

    let archive_content = placement::render_entries(archive_entries, target);

    let archive_path = target.file.clone().unwrap_or_else(|| doc.file.clone());

    Some(ArchiveResult {
        source_content,
        archive_content,
        archive_path,
        archived: archive_entries.len(),
    })
}

/// Recognizes the planning line immediately after a heading.
fn is_planning(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.starts_with("SCHEDULED:")
        || trimmed.starts_with("DEADLINE:")
        || trimmed.starts_with("CLOSED:")
}

// Re-export now_timestamp from state module (avoid duplication).
pub use crate::state::now_timestamp;

#[cfg(test)]
mod tests {
    use super::*;

    fn make_doc(content: &str) -> (SourceFile, OrgDocument) {
        let source = SourceFile::new("test.org", content.to_string());
        let doc = OrgDocument::from_source(&source);
        (source, doc)
    }

    #[test]
    fn parse_target_with_file_and_heading() {
        let target = parse_archive_target("archive.org::* Archived", Path::new("test.org"));
        assert_eq!(target.file.unwrap().file_name().unwrap(), "archive.org");
        assert_eq!(target.heading.unwrap(), "* Archived");
    }

    #[test]
    fn parse_target_same_file() {
        let target = parse_archive_target("::* Archive", Path::new("test.org"));
        assert!(target.file.is_none());
        assert_eq!(target.heading.unwrap(), "* Archive");
    }

    #[test]
    fn parse_target_default() {
        let target = parse_archive_target("", Path::new("/tmp/notes.org"));
        assert!(target.file.unwrap().ends_with("notes_archive.org"));
        assert_eq!(target.heading.unwrap(), "* Archived");
    }

    #[test]
    fn finds_done_entries() {
        let (source, doc) = make_doc("* TODO Open\n* DONE Finished\nSome body.\n* TODO Another\n");
        let entries = find_archivable_entries(&source, &doc, &[]);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].title, "Finished");
        assert!(entries[0].content.contains("ARCHIVE_TIME"));
    }

    #[test]
    fn skips_open_entries() {
        let (source, doc) = make_doc("* TODO Open\n");
        let entries = find_archivable_entries(&source, &doc, &[]);
        assert!(entries.is_empty());
    }

    #[test]
    fn archives_with_children() {
        let (source, doc) =
            make_doc("* DONE Parent\n** DONE Child\n*** DONE Grandchild\n* TODO Other\n");
        let entries = find_archivable_entries(&source, &doc, &[]);
        // Parent is done, so the whole subtree is archived as one unit.
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].title, "Parent");
        assert!(entries[0].content.contains("** DONE Child"));
        assert!(entries[0].content.contains("*** DONE Grandchild"));

        let target = parse_archive_target("archive.org::* Archived", Path::new("test.org"));
        let result = build_archive(&source, &doc, &entries, &target).unwrap();
        assert!(!result.source_content.contains("Parent"));
        assert!(!result.source_content.contains("Child"));
        assert!(!result.source_content.contains("Grandchild"));
        assert!(result.source_content.contains("* TODO Other"));
        assert!(result.archive_content.contains("** DONE Child"));
        assert!(result.archive_content.contains("*** DONE Grandchild"));
    }

    #[test]
    fn build_archive_removes_from_source() {
        let (source, doc) = make_doc("* TODO Keep\n* DONE Remove\nBody.\n* TODO Also keep\n");
        let entries = find_archivable_entries(&source, &doc, &[]);
        let target = parse_archive_target("archive.org::* Archived", Path::new("test.org"));
        let result = build_archive(&source, &doc, &entries, &target).unwrap();

        assert!(result.source_content.contains("* TODO Keep"));
        assert!(result.source_content.contains("* TODO Also keep"));
        assert!(!result.source_content.contains("* DONE Remove"));
        assert!(result.archive_content.contains("* DONE Remove"));
        assert_eq!(result.archived, 1);
    }

    /// Ensures a previously archived parent and its descendants are skipped on a second pass.
    #[test]
    fn already_archived_subtrees_are_inert() {
        let (source, doc) = make_doc(
            "* DONE Archived\n:PROPERTIES:\n:ARCHIVE_TIME: yesterday\n:END:\n** DONE Child\n",
        );
        assert!(find_archivable_entries(&source, &doc, &[]).is_empty());
    }
}
