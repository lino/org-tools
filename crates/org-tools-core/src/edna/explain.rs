// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Blocked-task explanation: ordered prerequisite paths, first actionable leaves,
//! and source-located diagnostics for `:BLOCKER:` chains that cross files and directories.
//!
//! The walk reuses [`blocking_outcomes`] so `org query blocked` and
//! `org query why-blocked` always agree on which prerequisites are unsatisfied.
//! Trigger evaluation and TODO transitions are intentionally not touched here.
//!
//! Spec: <https://www.nongnu.org/org-edna-el/>

use std::collections::HashSet;

use serde::Serialize;

use crate::document::OrgDocument;
use crate::locator::locator_for_entry;

use super::eval::{blocking_outcomes, BlockerOutcome, EdnaContext, EdnaTarget};
use super::graph::GraphNode;
use super::parser::{format_edna_exprs, parse_edna, Condition, EdnaExpr, Finder};

/// Separator joining cycle member locators in a cycle diagnostic.
pub(super) const CYCLE_ARROW: &str = " -> ";

// region Public Types

/// One entry in an explanation: the blocked entry itself or a prerequisite on a path.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ExplainNode {
    /// Heading title (or file title/stem for level-0 file nodes).
    pub title: String,
    /// Current TODO keyword, if any.
    pub keyword: Option<String>,
    /// Display path of the file containing the entry.
    pub file: String,
    /// One-based heading (or drawer) line number.
    pub line: usize,
    /// Canonical locator string for the entry.
    pub locator: String,
    /// Requirement the entry fails to meet; absent for the explained entry itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
}

/// Distinct classes of problems found while explaining a blocked entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum DiagnosticKind {
    /// A referenced `ids(...)` value matches no entry or file node in the workspace.
    MissingId,
    /// A referenced `ids(...)` value matches more than one entry or file node.
    AmbiguousId,
    /// A prerequisite chain loops back onto an entry that is already being expanded.
    Cycle,
    /// The expression is malformed or needs a feature this tool cannot evaluate.
    UnsupportedExpression,
}

/// A problem found in a `:BLOCKER:` expression, anchored at the entry that holds it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ExplainDiagnostic {
    /// Class of the problem.
    pub kind: DiagnosticKind,
    /// Human-readable description.
    pub message: String,
    /// Display path of the file holding the offending `:BLOCKER:` property.
    pub file: String,
    /// One-based heading line of the entry holding the offending property.
    pub line: usize,
    /// Locator of the entry holding the offending property.
    pub locator: String,
    /// Offending ID, expression text, or cycle path.
    pub detail: String,
}

/// Result of explaining why an entry is blocked.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BlockedExplanation {
    /// The explained entry.
    pub entry: ExplainNode,
    /// Whether the entry currently has unsatisfied `:BLOCKER:` requirements.
    pub blocked: bool,
    /// Ordered prerequisite chains, each running from a direct blocker to its deepest cause.
    pub prerequisite_paths: Vec<Vec<ExplainNode>>,
    /// Unfinished prerequisites that have no unsatisfied blockers of their own.
    pub actionable: Vec<ExplainNode>,
    /// Missing, ambiguous, cyclic, or unsupported expressions found during the walk.
    pub diagnostics: Vec<ExplainDiagnostic>,
}

// endregion

// region Node Builders

/// Builds an [`ExplainNode`] for `(doc, entry_idx)` with an optional unmet `condition`.
fn node_for(doc: &OrgDocument, entry_idx: usize, condition: Option<String>) -> ExplainNode {
    let entry = doc.entries.get(entry_idx);
    ExplainNode {
        title: entry.map_or_else(|| doc.file_title_or_stem(), |e| e.title.clone()),
        keyword: entry.and_then(|e| e.keyword.clone()),
        file: doc.file.display().to_string(),
        line: entry.map_or_else(|| doc.file_properties_line.unwrap_or(1), |e| e.heading_line),
        locator: locator_for_entry(doc, entry_idx).to_string(),
        condition,
    }
}

/// Converts an unsatisfied [`BlockerOutcome`] into a path node.
fn node_from_outcome(outcome: &BlockerOutcome) -> ExplainNode {
    let d = &outcome.detail;
    ExplainNode {
        title: d.title.clone(),
        keyword: d.keyword.clone(),
        file: d.file.clone(),
        line: d.line,
        locator: d.locator.clone(),
        condition: Some(d.condition_desc.clone()),
    }
}

/// Lists `file:line` positions of every entry or file node whose `:ID:` equals `id`.
fn id_locations(docs: &[&OrgDocument], id: &str) -> Vec<String> {
    let mut found = Vec::new();
    for doc in docs {
        if doc.has_file_id(id) {
            let line = doc.file_properties_line.unwrap_or(1);
            found.push(format!("{}:{line}", doc.file.display()));
        }
        for entry in &doc.entries {
            let hit = entry
                .properties
                .iter()
                .any(|(k, v)| k.eq_ignore_ascii_case("ID") && v == id);
            if hit {
                found.push(format!("{}:{}", doc.file.display(), entry.heading_line));
            }
        }
    }
    found
}

/// Flattens `exprs` (including `if` branches) into a list of references.
pub(super) fn flatten_exprs<'e>(exprs: &'e [EdnaExpr], out: &mut Vec<&'e EdnaExpr>) {
    for expr in exprs {
        out.push(expr);
        if let EdnaExpr::If { cond, then, else_ } = expr {
            flatten_exprs(std::slice::from_ref(cond.as_ref()), out);
            flatten_exprs(then, out);
            flatten_exprs(else_, out);
        }
    }
}

/// Returns `true` when `cond` needs an Emacs runtime to evaluate faithfully.
fn condition_needs_emacs(cond: &Condition) -> bool {
    match cond {
        Condition::VariableSet(_, _) => true,
        Condition::Negated(inner) => condition_needs_emacs(inner),
        _ => false,
    }
}

/// Returns `true` when `expr` is accepted by the parser but not evaluated by this tool.
pub(super) fn is_unsupported_expr(expr: &EdnaExpr) -> bool {
    match expr {
        EdnaExpr::Finder(Finder::Relatives(_)) => true,
        EdnaExpr::Condition(cond) => condition_needs_emacs(cond),
        _ => false,
    }
}

// endregion

// region Walker

/// One entry currently being expanded on the depth-first walk.
struct Frame {
    /// Graph identity of the entry.
    node: GraphNode,
    /// Canonical locator of the entry, used when reporting cycles.
    locator: String,
}

/// Depth-first prerequisite walker accumulating paths, leaves, and diagnostics.
struct Walker<'a> {
    /// Every document available for cross-file resolution.
    docs: &'a [&'a OrgDocument],
    /// Entries currently being expanded, outermost first.
    stack: Vec<Frame>,
    /// Prerequisite chain from the explained entry down to the current entry.
    trail: Vec<ExplainNode>,
    /// Entries whose `:BLOCKER:` expression has already been diagnosed.
    seen: HashSet<GraphNode>,
    /// Clean IDs that resolve to more than one entry and are therefore not followed.
    ambiguous: HashSet<String>,
    /// Completed prerequisite chains.
    paths: Vec<Vec<ExplainNode>>,
    /// Deduplicated first actionable leaves.
    actionable: Vec<ExplainNode>,
    /// Diagnostics in discovery order.
    diagnostics: Vec<ExplainDiagnostic>,
}

impl<'a> Walker<'a> {
    /// Creates an empty walker over `docs`.
    fn new(docs: &'a [&'a OrgDocument]) -> Self {
        Self {
            docs,
            stack: Vec::new(),
            trail: Vec::new(),
            seen: HashSet::new(),
            ambiguous: HashSet::new(),
            paths: Vec::new(),
            actionable: Vec::new(),
            diagnostics: Vec::new(),
        }
    }

    /// Appends a diagnostic anchored at `here`.
    fn report(
        &mut self,
        kind: DiagnosticKind,
        here: &ExplainNode,
        message: String,
        detail: String,
    ) {
        self.diagnostics.push(ExplainDiagnostic {
            kind,
            message,
            file: here.file.clone(),
            line: here.line,
            locator: here.locator.clone(),
            detail,
        });
    }

    /// Expands `(doc, entry_idx)` and returns whether it has unsatisfied blockers.
    fn visit(&mut self, doc: &OrgDocument, entry_idx: usize) -> bool {
        let node = GraphNode::from_doc(doc, entry_idx);
        let locator = locator_for_entry(doc, entry_idx).to_string();
        self.stack.push(Frame {
            node: node.clone(),
            locator,
        });
        let docs = self.docs;
        let ctx = EdnaContext {
            all_docs: docs,
            doc,
            entry_idx,
        };
        if self.seen.insert(node) {
            self.diagnose(&ctx);
        }
        let outcomes = blocking_outcomes(&ctx);
        let before = self.paths.len();
        for outcome in &outcomes {
            self.follow(outcome, doc, entry_idx);
        }
        if !self.trail.is_empty() && self.paths.len() == before {
            self.finish_path(outcomes.is_empty());
        }
        self.stack.pop();
        !outcomes.is_empty()
    }

    /// Records the current trail as a completed path, optionally marking its end actionable.
    fn finish_path(&mut self, actionable: bool) {
        self.paths.push(self.trail.clone());
        if let (true, Some(last)) = (actionable, self.trail.last()) {
            if !self.actionable.iter().any(|n| n.locator == last.locator) {
                self.actionable.push(last.clone());
            }
        }
    }

    /// Follows one unsatisfied requirement of `(doc, entry_idx)` to its target.
    fn follow(&mut self, outcome: &BlockerOutcome, doc: &OrgDocument, entry_idx: usize) {
        let Some(target) = &outcome.target else {
            return;
        };
        let docs = self.docs;
        let Some(child) = find_doc(docs, target) else {
            self.trail.push(node_from_outcome(outcome));
            self.finish_path(true);
            self.trail.pop();
            return;
        };
        if self.is_ambiguous(child, target.entry_idx) {
            return;
        }
        let child_node = GraphNode::from_doc(child, target.entry_idx);
        if self.stack.iter().any(|f| f.node == child_node) {
            self.report_cycle(doc, entry_idx, &child_node, outcome);
            return;
        }
        self.trail.push(node_from_outcome(outcome));
        self.visit(child, target.entry_idx);
        self.trail.pop();
    }

    /// Returns `true` when the target's `:ID:` was flagged as ambiguous.
    fn is_ambiguous(&self, doc: &OrgDocument, entry_idx: usize) -> bool {
        let id = doc.property(entry_idx, "ID").or_else(|| doc.file_id());
        id.is_some_and(|id| self.ambiguous.contains(id))
    }

    /// Reports that `(doc, entry_idx)` closes a dependency cycle onto `repeated`.
    fn report_cycle(
        &mut self,
        doc: &OrgDocument,
        entry_idx: usize,
        repeated: &GraphNode,
        outcome: &BlockerOutcome,
    ) {
        let start = self
            .stack
            .iter()
            .position(|f| &f.node == repeated)
            .unwrap_or(0);
        let mut members: Vec<&str> = self.stack[start..]
            .iter()
            .map(|f| f.locator.as_str())
            .collect();
        members.push(outcome.detail.locator.as_str());
        let detail = members.join(CYCLE_ARROW);
        let here = node_for(doc, entry_idx, None);
        let message = format!("dependency cycle through {}", outcome.detail.title);
        self.report(DiagnosticKind::Cycle, &here, message, detail);
    }

    /// Diagnoses the `:BLOCKER:` expression of the entry in `ctx`.
    fn diagnose(&mut self, ctx: &EdnaContext<'_>) {
        let Some(raw) = ctx.doc.property(ctx.entry_idx, "BLOCKER") else {
            return;
        };
        let here = node_for(ctx.doc, ctx.entry_idx, None);
        let (exprs, errors) = parse_edna(raw);
        for err in errors {
            let message = format!("unsupported :BLOCKER: expression: {}", err.message);
            let detail = format!("{raw} (offset {})", err.offset);
            self.report(
                DiagnosticKind::UnsupportedExpression,
                &here,
                message,
                detail,
            );
        }
        let mut flat = Vec::new();
        flatten_exprs(&exprs, &mut flat);
        for expr in flat {
            self.diagnose_expr(expr, &here);
        }
    }

    /// Diagnoses a single flattened expression found in the entry anchored at `here`.
    fn diagnose_expr(&mut self, expr: &EdnaExpr, here: &ExplainNode) {
        if is_unsupported_expr(expr) {
            let text = format_edna_exprs(std::slice::from_ref(expr));
            let message = format!("expression cannot be evaluated without Emacs: {text}");
            self.report(DiagnosticKind::UnsupportedExpression, here, message, text);
        }
        if let EdnaExpr::Finder(Finder::Ids(ids)) = expr {
            for raw_id in ids {
                self.diagnose_id(raw_id.strip_prefix("id:").unwrap_or(raw_id), here);
            }
        }
    }

    /// Reports a missing or ambiguous `id`, remembering ambiguous ones.
    fn diagnose_id(&mut self, id: &str, here: &ExplainNode) {
        let locations = id_locations(self.docs, id);
        match locations.len() {
            0 => {
                let message = format!("blocker ID not found in workspace: {id}");
                self.report(DiagnosticKind::MissingId, here, message, id.to_string());
            }
            1 => {}
            n => {
                self.ambiguous.insert(id.to_string());
                let message = format!("blocker ID matches {n} entries: {id}");
                let detail = format!("{id} ({})", locations.join(", "));
                self.report(DiagnosticKind::AmbiguousId, here, message, detail);
            }
        }
    }
}

/// Finds the loaded document backing `target`, if it is part of `docs`.
fn find_doc<'a>(docs: &'a [&'a OrgDocument], target: &EdnaTarget) -> Option<&'a OrgDocument> {
    docs.iter().copied().find(|d| d.file == target.file)
}

// endregion

// region Entrypoint

/// Explains why `(doc, entry_idx)` is blocked, resolving prerequisites across `all_docs`.
///
/// Returns ordered prerequisite paths (direct blocker first, deepest cause last), the
/// first actionable leaves (unfinished prerequisites with nothing left blocking them),
/// and diagnostics for missing IDs, ambiguous IDs, cycles, and unsupported expressions.
/// Completed prerequisites are omitted from both paths and the actionable set.
pub fn explain_blocked(
    all_docs: &[&OrgDocument],
    doc: &OrgDocument,
    entry_idx: usize,
) -> BlockedExplanation {
    let mut walker = Walker::new(all_docs);
    let blocked = walker.visit(doc, entry_idx);
    BlockedExplanation {
        entry: node_for(doc, entry_idx, None),
        blocked,
        prerequisite_paths: walker.paths,
        actionable: walker.actionable,
        diagnostics: walker.diagnostics,
    }
}

// endregion
