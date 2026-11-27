// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Read-only workspace dependency-health audit for `:BLOCKER:` and `:TRIGGER:`.
//!
//! The audit reuses the expression helpers behind blocked-task explanations
//! ([`explain_blocked`](super::explain_blocked)) and the finder resolver, then reports
//! dangling references, ambiguous references, duplicate IDs, dependency cycles,
//! unsupported expressions, and (on request) missing reciprocal triggers. Every
//! finding carries a source locator. Resolution always spans the whole document set;
//! the report scope only decides where findings are anchored.
//!
//! Spec: <https://www.nongnu.org/org-edna-el/>

use std::collections::BTreeMap;

use serde::Serialize;

use crate::document::OrgDocument;
use crate::locator::{locator_for_entry, FILE_NODE_ENTRY_INDEX};

use super::explain::{flatten_exprs, is_unsupported_expr};
use super::health_graph::{cycle_findings, reciprocal_findings, Graph};
use super::parser::{format_edna_exprs, parse_edna, EdnaExpr, Finder};

/// Property holding the blocking prerequisites of an entry.
pub(super) const BLOCKER_PROPERTY: &str = "BLOCKER";
/// Property holding the cascade performed when an entry completes.
pub(super) const TRIGGER_PROPERTY: &str = "TRIGGER";
/// Property identifying an entry or file node.
const ID_PROPERTY: &str = "ID";
/// Prefix that may precede an ID inside `ids(...)`.
const ID_URI_PREFIX: &str = "id:";

// region Public Types

/// Distinct classes of problems found by the dependency-health audit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HealthKind {
    /// A referenced `ids(...)` value matches no entry or file node in the workspace.
    DanglingReference,
    /// A referenced `ids(...)` value matches more than one entry or file node.
    AmbiguousReference,
    /// An `:ID:` is declared by more than one entry or file node.
    DuplicateId,
    /// `:BLOCKER:` edges form a loop.
    Cycle,
    /// An expression is malformed or needs a feature this tool cannot evaluate.
    UnsupportedExpression,
    /// A blocker target has no `:TRIGGER:` pointing back at the blocked entry.
    MissingReciprocal,
}

impl HealthKind {
    /// Returns the stable kebab-case name used in JSON and human output.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DanglingReference => "dangling-reference",
            Self::AmbiguousReference => "ambiguous-reference",
            Self::DuplicateId => "duplicate-id",
            Self::Cycle => "cycle",
            Self::UnsupportedExpression => "unsupported-expression",
            Self::MissingReciprocal => "missing-reciprocal",
        }
    }
}

/// One dependency-health finding anchored at a source location.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HealthFinding {
    /// Class of the problem.
    pub kind: HealthKind,
    /// Property the finding concerns (`BLOCKER`, `TRIGGER`, or `ID`).
    pub property: String,
    /// Human-readable description.
    pub message: String,
    /// Display path of the file holding the offending property.
    pub file: String,
    /// One-based heading (or drawer) line of the anchoring entry.
    pub line: usize,
    /// Locator of the anchoring entry.
    pub locator: String,
    /// Offending ID, expression text, cycle path, or related locator.
    pub detail: String,
}

/// Options selecting optional audit checks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HealthOptions {
    /// Also report blockers whose target lacks a reciprocal `:TRIGGER:`.
    pub check_reciprocal: bool,
}

/// Result of a dependency-health audit.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DependencyHealthReport {
    /// Number of Org files used for resolution.
    pub workspace_files: usize,
    /// Number of Org files whose findings are reported.
    pub scoped_files: usize,
    /// Whether the optional reciprocal-trigger check ran.
    pub reciprocal_checked: bool,
    /// Findings sorted by file, line, kind, property, and detail.
    pub findings: Vec<HealthFinding>,
}

// endregion

// region Anchors

/// Source position of an entry or file node, shared by every finding kind.
pub(super) struct Anchor {
    /// Display path of the file.
    file: String,
    /// One-based line of the heading or file-level drawer.
    line: usize,
    /// Canonical locator string.
    locator: String,
}

/// Builds the [`Anchor`] for `(doc, entry_idx)`.
pub(super) fn anchor_for(doc: &OrgDocument, entry_idx: usize) -> Anchor {
    let line = doc.entries.get(entry_idx).map_or_else(
        || doc.file_properties_line.unwrap_or(1),
        |entry| entry.heading_line,
    );
    Anchor {
        file: doc.file.display().to_string(),
        line,
        locator: locator_for_entry(doc, entry_idx).to_string(),
    }
}

impl HealthFinding {
    /// Builds a finding of `kind` for `property` anchored at `at`.
    pub(super) fn at(
        kind: HealthKind,
        property: &str,
        at: &Anchor,
        message: String,
        detail: String,
    ) -> Self {
        Self {
            kind,
            property: property.to_string(),
            message,
            file: at.file.clone(),
            line: at.line,
            locator: at.locator.clone(),
            detail,
        }
    }
}

// endregion

// region ID Index

/// Maps every declared `:ID:` to the `(document, entry)` sites declaring it.
type IdIndex = BTreeMap<String, Vec<(usize, usize)>>;

/// Indexes entry and file-node `:ID:` declarations across `docs`.
fn build_id_index(docs: &[&OrgDocument]) -> IdIndex {
    let mut index = IdIndex::new();
    for (doc_idx, doc) in docs.iter().enumerate() {
        if let Some(id) = doc.file_id() {
            index
                .entry(id.to_string())
                .or_default()
                .push((doc_idx, FILE_NODE_ENTRY_INDEX));
        }
        for (entry_idx, entry) in doc.entries.iter().enumerate() {
            let declared = entry
                .properties
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(ID_PROPERTY));
            if let Some((_, id)) = declared {
                index
                    .entry(id.clone())
                    .or_default()
                    .push((doc_idx, entry_idx));
            }
        }
    }
    index
}

/// Formats `sites` as `file:line` positions joined by commas.
fn site_positions(docs: &[&OrgDocument], sites: &[(usize, usize)]) -> String {
    let positions: Vec<String> = sites
        .iter()
        .map(|&(d, e)| {
            let at = anchor_for(docs[d], e);
            format!("{}:{}", at.file, at.line)
        })
        .collect();
    positions.join(", ")
}

/// Reports every in-scope declaration of an `:ID:` that is declared more than once.
fn duplicate_findings(
    docs: &[&OrgDocument],
    index: &IdIndex,
    scope: &[bool],
) -> Vec<HealthFinding> {
    let mut out = Vec::new();
    for (id, sites) in index.iter().filter(|(_, sites)| sites.len() > 1) {
        let detail = format!("{id} ({})", site_positions(docs, sites));
        for &(doc_idx, entry_idx) in sites.iter().filter(|(d, _)| scope[*d]) {
            let at = anchor_for(docs[doc_idx], entry_idx);
            let message = format!("ID declared {} times: {id}", sites.len());
            out.push(HealthFinding::at(
                HealthKind::DuplicateId,
                ID_PROPERTY,
                &at,
                message,
                detail.clone(),
            ));
        }
    }
    out
}

// endregion

// region Expression Checks

/// Everything an expression check needs besides the expression itself.
struct Checker<'a> {
    /// Every document available for resolution.
    docs: &'a [&'a OrgDocument],
    /// Declared IDs across the workspace.
    index: &'a IdIndex,
}

impl Checker<'_> {
    /// Checks the `property` expression `raw` held by the entry anchored at `at`.
    fn check_expression(
        &self,
        property: &str,
        raw: &str,
        at: &Anchor,
        out: &mut Vec<HealthFinding>,
    ) {
        let (exprs, errors) = parse_edna(raw);
        for err in errors {
            let message = format!("unsupported :{property}: expression: {}", err.message);
            let detail = format!("{raw} (offset {})", err.offset);
            let kind = HealthKind::UnsupportedExpression;
            out.push(HealthFinding::at(kind, property, at, message, detail));
        }
        let mut flat = Vec::new();
        flatten_exprs(&exprs, &mut flat);
        for expr in flat {
            self.check_node(property, expr, at, out);
        }
    }

    /// Checks one flattened expression for unsupported features and ID references.
    fn check_node(
        &self,
        property: &str,
        expr: &EdnaExpr,
        at: &Anchor,
        out: &mut Vec<HealthFinding>,
    ) {
        if is_unsupported_expr(expr) {
            let text = format_edna_exprs(std::slice::from_ref(expr));
            let message = format!("expression cannot be evaluated without Emacs: {text}");
            let kind = HealthKind::UnsupportedExpression;
            out.push(HealthFinding::at(kind, property, at, message, text));
        }
        if let EdnaExpr::Finder(Finder::Ids(ids)) = expr {
            for raw_id in ids {
                let id = raw_id.strip_prefix(ID_URI_PREFIX).unwrap_or(raw_id);
                self.check_id(property, id, at, out);
            }
        }
    }

    /// Reports a dangling or ambiguous reference to `id`.
    fn check_id(&self, property: &str, id: &str, at: &Anchor, out: &mut Vec<HealthFinding>) {
        let sites = self.index.get(id).map_or(&[][..], Vec::as_slice);
        let (kind, message, detail) = match sites.len() {
            0 => (
                HealthKind::DanglingReference,
                format!(":{property}: ID not found in workspace: {id}"),
                id.to_string(),
            ),
            1 => return,
            n => (
                HealthKind::AmbiguousReference,
                format!(":{property}: ID matches {n} entries: {id}"),
                format!("{id} ({})", site_positions(self.docs, sites)),
            ),
        };
        out.push(HealthFinding::at(kind, property, at, message, detail));
    }
}

/// Checks the `:BLOCKER:` and `:TRIGGER:` expressions of every in-scope entry.
fn expression_findings(
    docs: &[&OrgDocument],
    index: &IdIndex,
    scope: &[bool],
) -> Vec<HealthFinding> {
    let checker = Checker { docs, index };
    let mut out = Vec::new();
    for (doc_idx, doc) in docs.iter().enumerate().filter(|(i, _)| scope[*i]) {
        for entry_idx in 0..doc.entries.len() {
            for property in [BLOCKER_PROPERTY, TRIGGER_PROPERTY] {
                if let Some(raw) = doc.property(entry_idx, property) {
                    let at = anchor_for(docs[doc_idx], entry_idx);
                    checker.check_expression(property, raw, &at, &mut out);
                }
            }
        }
    }
    out
}

// endregion

// region Entrypoint

/// Audits `:BLOCKER:` and `:TRIGGER:` health across `docs`.
///
/// Resolution spans every document; `in_scope` only selects the documents whose
/// findings are reported (a cycle is reported when any member is in scope).
/// Nothing is written: the audit only reads the parsed documents.
pub fn audit_dependency_health(
    docs: &[&OrgDocument],
    in_scope: &dyn Fn(&OrgDocument) -> bool,
    options: &HealthOptions,
) -> DependencyHealthReport {
    let scope: Vec<bool> = docs.iter().map(|doc| in_scope(doc)).collect();
    let index = build_id_index(docs);
    let graph = Graph::build(docs);
    let mut findings = duplicate_findings(docs, &index, &scope);
    findings.extend(expression_findings(docs, &index, &scope));
    findings.extend(cycle_findings(&graph, &scope));
    if options.check_reciprocal {
        findings.extend(reciprocal_findings(&graph, &scope));
    }
    findings.sort_by(|a, b| {
        (&a.file, a.line, a.kind, &a.property, &a.detail).cmp(&(
            &b.file,
            b.line,
            b.kind,
            &b.property,
            &b.detail,
        ))
    });
    DependencyHealthReport {
        workspace_files: docs.len(),
        scoped_files: scope.iter().filter(|&&s| s).count(),
        reciprocal_checked: options.check_reciprocal,
        findings,
    }
}

// endregion
