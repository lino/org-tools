// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Places archived subtrees under the requested heading without altering literal blocks.

use super::{ArchiveEntry, ArchiveTarget};
use crate::document::OrgDocument;
use crate::rules::format::regions::{is_protected, protected_regions};
use crate::rules::heading::heading_level;
use crate::source::SourceFile;

/// Returns the one-based half-open line range of an existing destination heading.
pub fn target_section(
    source: &SourceFile,
    doc: &OrgDocument,
    heading: &str,
) -> Option<std::ops::Range<usize>> {
    let lines: Vec<_> = source.content.split('\n').collect();
    let entry = doc
        .entries
        .iter()
        .find(|entry| lines[entry.heading_line - 1].trim_end() == heading)?;
    Some(entry.heading_line..entry.subtree_end_line)
}

/// Renders the destination heading once and adjusts each subtree relative to that heading.
pub(super) fn render_entries(entries: &[ArchiveEntry], target: &ArchiveTarget) -> String {
    let mut output = String::new();
    if let Some(heading) = &target.heading {
        output.push_str(heading);
        output.push('\n');
    }
    let depth = target
        .heading
        .as_deref()
        .and_then(heading_level)
        .unwrap_or_default();
    for entry in entries {
        let protected = protected_regions(&entry.content);
        let root = entry
            .content
            .lines()
            .next()
            .and_then(heading_level)
            .unwrap_or(1);
        for (index, line) in entry.content.lines().enumerate() {
            if let Some(level) = heading_level(line).filter(|_| !is_protected(index, &protected)) {
                output.push_str(&"*".repeat(depth + 1 + level.saturating_sub(root)));
                output.push_str(&line[level..]);
            } else {
                output.push_str(line);
            }
            output.push('\n');
        }
    }
    output
}

/// Inserts a rendered archive before the next sibling, creating the destination heading if absent.
pub fn insert_archive(source: &SourceFile, target: &ArchiveTarget, rendered: &str) -> String {
    let mut offset = source.content.len();
    let mut payload = rendered;
    if let Some(heading) = &target.heading {
        let doc = OrgDocument::from_source(source);
        if let Some(range) = target_section(source, &doc, heading) {
            if range.end <= source.line_count() {
                offset = source.line_start(range.end - 1);
            }
            payload = rendered
                .strip_prefix(heading)
                .and_then(|text| text.strip_prefix('\n'))
                .unwrap_or(rendered);
        }
    }
    let (before, after) = source.content.split_at(offset);
    let mut output = before.to_owned();
    if !before.is_empty() && !before.ends_with('\n') {
        output.push('\n');
    }
    output.push_str(payload);
    output.push_str(after);
    output
}
