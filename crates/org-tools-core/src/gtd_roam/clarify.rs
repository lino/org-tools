// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! In-memory GTD clarification edits (TODO state, planning dates, and properties) applied to a
//! single heading, shared by `org roam gtd clarify` for single-target, stdin, and batch input.
//!
//! Spec: [§5 TODO Items](https://orgmode.org/manual/TODO-Items.html),
//! [§8.1 Dates and Times](https://orgmode.org/manual/Dates-and-Times.html),
//! [§7.1 Property Syntax](https://orgmode.org/manual/Property-Syntax.html).

use std::path::Path;

use crate::document::OrgDocument;
use crate::planning::{set_planning_timestamp, PlanningKind};
use crate::property::set_properties;
use crate::source::SourceFile;
use crate::state::{set_state_with_options, SetStateOptions};

// region Public Types

/// Heterogeneous per-heading clarification edits; every field is optional.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClarifyEdits {
    /// New TODO keyword (for example `NEXT` or `WAITING`).
    pub state: Option<String>,
    /// `SCHEDULED:` spec (`YYYY-MM-DD`, `<...>`, relative shift, or `clear`).
    pub scheduled: Option<String>,
    /// `DEADLINE:` spec (`YYYY-MM-DD`, `<...>`, relative shift, or `clear`).
    pub deadline: Option<String>,
    /// Ordered `(KEY, VALUE)` property assignments for the `:PROPERTIES:` drawer.
    pub properties: Vec<(String, String)>,
}

impl ClarifyEdits {
    /// Returns `true` when no state, date, or property edit is requested.
    pub fn is_empty(&self) -> bool {
        self.state.is_none()
            && self.scheduled.is_none()
            && self.deadline.is_none()
            && self.properties.is_empty()
    }
}

/// Result of applying [`ClarifyEdits`] to one heading of an in-memory document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClarifiedEntry {
    /// Updated full document content.
    pub content: String,
    /// Labels of the edits that changed the document (`state:NEXT`, `scheduled`, `property:KEY`).
    pub actions: Vec<String>,
}

// endregion

// region Edit Application

/// Re-parses `content` at `path` into a fresh [`SourceFile`] and [`OrgDocument`] pair.
fn reparse(path: &Path, content: &str) -> (SourceFile, OrgDocument) {
    let source = SourceFile::new(path, content.to_string());
    let doc = OrgDocument::from_source(&source);
    (source, doc)
}

/// Applies the TODO state edit to `entry_idx`, returning the new content when it changed.
fn apply_state(
    path: &Path,
    content: &str,
    entry_idx: usize,
    state: &str,
) -> Result<Option<String>, String> {
    let (source, doc) = reparse(path, content);
    if !doc.todo_keywords.contains(state) {
        return Err(format!("'{state}' is not a recognized TODO keyword"));
    }
    let result = set_state_with_options(
        &source,
        &doc,
        Some(&[entry_idx]),
        state,
        SetStateOptions::default(),
    );
    Ok(result.filter(|r| r.changed > 0).map(|r| r.content))
}

/// Applies one planning edit (`SCHEDULED:` or `DEADLINE:`) to `entry_idx`.
fn apply_planning(
    path: &Path,
    content: &str,
    entry_idx: usize,
    kind: PlanningKind,
    spec: &str,
) -> Result<Option<String>, String> {
    let (source, doc) = reparse(path, content);
    let today = crate::logbook::current_local_date();
    let mutation = set_planning_timestamp(&source, &doc, entry_idx, kind, Some(spec), today)?;
    Ok(mutation.changed.then_some(mutation.content))
}

/// Applies the property assignments to `entry_idx`, returning the new content when it changed.
fn apply_properties(
    path: &Path,
    content: &str,
    entry_idx: usize,
    pairs: &[(String, String)],
) -> Result<Option<String>, String> {
    let (source, doc) = reparse(path, content);
    let mutation = set_properties(&source, &doc, entry_idx, pairs)?;
    Ok(mutation.changed.then_some(mutation.content))
}

/// Applies `edits` (state, then dates, then properties) to heading `entry_idx` of `content`.
///
/// Heading indices stay stable across the edits, so every step reuses `entry_idx`. The
/// first invalid edit aborts with an error and the input is left untouched.
pub fn apply_clarify_edits(
    path: &Path,
    content: &str,
    entry_idx: usize,
    edits: &ClarifyEdits,
) -> Result<ClarifiedEntry, String> {
    let mut current = content.to_string();
    let mut actions = Vec::new();
    if let Some(state) = &edits.state {
        if let Some(next) = apply_state(path, &current, entry_idx, state)? {
            current = next;
            actions.push(format!("state:{state}"));
        }
    }
    let dates = [
        (PlanningKind::Scheduled, &edits.scheduled, "scheduled"),
        (PlanningKind::Deadline, &edits.deadline, "deadline"),
    ];
    for (kind, spec, label) in dates {
        let Some(spec) = spec else { continue };
        if let Some(next) = apply_planning(path, &current, entry_idx, kind, spec)? {
            current = next;
            actions.push(label.to_string());
        }
    }
    if !edits.properties.is_empty() {
        if let Some(next) = apply_properties(path, &current, entry_idx, &edits.properties)? {
            current = next;
            actions.extend(
                edits
                    .properties
                    .iter()
                    .map(|(k, _)| format!("property:{k}")),
            );
        }
    }
    Ok(ClarifiedEntry {
        content: current,
        actions,
    })
}

// endregion
