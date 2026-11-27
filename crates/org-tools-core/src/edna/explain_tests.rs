// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests for [`explain_blocked`]: prerequisite paths, actionable leaves,
//! completed-prerequisite omission, and the four diagnostic classes.

use std::path::Path;

use crate::document::OrgDocument;
use crate::source::SourceFile;

use super::*;

// region Test Fixtures

/// Parses `content` into an [`OrgDocument`] whose path is `path`.
fn doc(path: &str, content: &str) -> OrgDocument {
    OrgDocument::from_source(&SourceFile::new(Path::new(path), content.to_string()))
}

/// Builds a heading with an `:ID:` and an optional `:BLOCKER:` expression.
fn task(state: &str, title: &str, id: &str, blocker: Option<&str>) -> String {
    let blocker_line = blocker.map_or_else(String::new, |b| format!(":BLOCKER: {b}\n"));
    format!("* {state} {title}\n:PROPERTIES:\n:ID: {id}\n{blocker_line}:END:\n")
}

/// Explains the entry with `id` after indexing it across `docs`.
fn explain(docs: &[OrgDocument], id: &str) -> BlockedExplanation {
    let refs: Vec<&OrgDocument> = docs.iter().collect();
    let (d, idx) = refs
        .iter()
        .find_map(|d| d.find_by_id(id).map(|i| (*d, i)))
        .expect("entry with id must exist");
    explain_blocked(&refs, d, idx)
}

/// Returns titles of a node list in order.
fn titles(nodes: &[ExplainNode]) -> Vec<&str> {
    nodes.iter().map(|n| n.title.as_str()).collect()
}

/// Builds the three-directory chain `deploy -> build -> compile`.
fn chain_docs(compile_state: &str) -> Vec<OrgDocument> {
    vec![
        doc(
            "ops/deploy.org",
            &task("TODO", "Deploy", "d1", Some("ids(\"b1\")")),
        ),
        doc(
            "build/build.org",
            &task("TODO", "Build", "b1", Some("ids(\"c1\")")),
        ),
        doc(
            "src/compile.org",
            &task(compile_state, "Compile", "c1", None),
        ),
    ]
}

// endregion

// region Paths & Actionable Leaves

/// A chain crossing directories yields ordered paths and the deepest actionable leaf.
#[test]
fn chain_across_directories_returns_ordered_path_and_leaf() {
    let docs = chain_docs("TODO");
    let out = explain(&docs, "d1");
    assert!(out.blocked);
    assert_eq!(out.prerequisite_paths.len(), 1);
    assert_eq!(titles(&out.prerequisite_paths[0]), ["Build", "Compile"]);
    assert_eq!(titles(&out.actionable), ["Compile"]);
    assert_eq!(out.actionable[0].file, "src/compile.org");
    assert_eq!(out.actionable[0].locator, "id:c1");
    assert!(out.diagnostics.is_empty());
}

/// A completed prerequisite is omitted and its dependent becomes the actionable leaf.
#[test]
fn completed_prerequisite_is_omitted_from_paths_and_actionable() {
    let docs = chain_docs("DONE");
    let out = explain(&docs, "d1");
    assert_eq!(out.prerequisite_paths.len(), 1);
    assert_eq!(titles(&out.prerequisite_paths[0]), ["Build"]);
    assert_eq!(titles(&out.actionable), ["Build"]);
}

/// Done siblings never appear while open siblings keep their own paths.
#[test]
fn done_sibling_is_skipped_while_open_sibling_is_actionable() {
    let docs = vec![
        doc(
            "a.org",
            &task("TODO", "Top", "t1", Some("ids(\"o1\" \"x1\")")),
        ),
        doc("b/o.org", &task("TODO", "Open", "o1", None)),
        doc("c/x.org", &task("DONE", "Closed", "x1", None)),
    ];
    let out = explain(&docs, "t1");
    assert_eq!(out.prerequisite_paths.len(), 1);
    assert_eq!(titles(&out.actionable), ["Open"]);
}

/// An unblocked entry reports `blocked == false` and empty collections.
#[test]
fn unblocked_entry_reports_nothing() {
    let docs = chain_docs("DONE");
    let out = explain(&docs, "c1");
    assert!(!out.blocked);
    assert!(out.prerequisite_paths.is_empty());
    assert!(out.actionable.is_empty());
}

// endregion

// region Diagnostics

/// A missing ID yields a `missing-id` diagnostic anchored at the holder entry.
#[test]
fn missing_id_is_reported_with_source_locator() {
    let docs = vec![doc(
        "a.org",
        &task("TODO", "Top", "t1", Some("ids(\"ghost\")")),
    )];
    let out = explain(&docs, "t1");
    assert!(out.blocked);
    assert!(out.prerequisite_paths.is_empty());
    let diag = &out.diagnostics[0];
    assert_eq!(diag.kind, DiagnosticKind::MissingId);
    assert_eq!(diag.locator, "id:t1");
    assert_eq!(diag.file, "a.org");
    assert_eq!(diag.detail, "ghost");
}

/// An ambiguous ID yields an `ambiguous-id` diagnostic and is not followed.
#[test]
fn ambiguous_id_is_reported_and_not_followed() {
    let docs = vec![
        doc("a.org", &task("TODO", "Top", "t1", Some("ids(\"dup\")"))),
        doc("b/one.org", &task("TODO", "One", "dup", None)),
        doc("c/two.org", &task("TODO", "Two", "dup", None)),
    ];
    let out = explain(&docs, "t1");
    assert_eq!(out.diagnostics.len(), 1);
    let diag = &out.diagnostics[0];
    assert_eq!(diag.kind, DiagnosticKind::AmbiguousId);
    assert!(diag.detail.contains("b/one.org") && diag.detail.contains("c/two.org"));
    assert!(out.prerequisite_paths.is_empty());
}

/// A dependency cycle yields a `cycle` diagnostic naming every member.
#[test]
fn cycle_is_reported_with_member_path() {
    let docs = vec![
        doc("a.org", &task("TODO", "A", "a1", Some("ids(\"b1\")"))),
        doc("b/b.org", &task("TODO", "B", "b1", Some("ids(\"a1\")"))),
    ];
    let out = explain(&docs, "a1");
    let diag = out
        .diagnostics
        .iter()
        .find(|d| d.kind == DiagnosticKind::Cycle)
        .expect("cycle diagnostic");
    assert_eq!(diag.locator, "id:b1");
    assert_eq!(diag.detail, "id:a1 -> id:b1 -> id:a1");
    assert!(out.actionable.is_empty());
}

/// Malformed and Emacs-only expressions yield `unsupported-expression` diagnostics.
#[test]
fn unsupported_expressions_are_reported() {
    let docs = vec![
        doc(
            "a.org",
            &task("TODO", "Bad", "t1", Some("bogus-finder(\"x\")")),
        ),
        doc(
            "b.org",
            &task("TODO", "Rel", "t2", Some("relatives(from-top)")),
        ),
    ];
    let bad = explain(&docs, "t1");
    assert!(bad
        .diagnostics
        .iter()
        .any(|d| d.kind == DiagnosticKind::UnsupportedExpression && d.locator == "id:t1"));
    let rel = explain(&docs, "t2");
    assert!(rel
        .diagnostics
        .iter()
        .any(|d| d.kind == DiagnosticKind::UnsupportedExpression && d.locator == "id:t2"));
}

// endregion
