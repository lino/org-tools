// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests for [`audit_dependency_health`]: finding classes, scope handling,
//! and the opt-in reciprocal-trigger check.

use std::path::Path;

use crate::document::OrgDocument;
use crate::source::SourceFile;

use super::*;

// region Test Fixtures

/// Parses `content` into an [`OrgDocument`] whose path is `path`.
fn doc(path: &str, content: &str) -> OrgDocument {
    OrgDocument::from_source(&SourceFile::new(Path::new(path), content.to_string()))
}

/// Builds a heading with an `:ID:` and optional `:BLOCKER:` and `:TRIGGER:` expressions.
fn task(state: &str, id: &str, blocker: Option<&str>, trigger: Option<&str>) -> String {
    let extra = |key: &str, value: Option<&str>| {
        value.map_or_else(String::new, |v| format!(":{key}: {v}\n"))
    };
    format!(
        "* {state} Task {id}\n:PROPERTIES:\n:ID: {id}\n{}{}:END:\n",
        extra("BLOCKER", blocker),
        extra("TRIGGER", trigger)
    )
}

/// Audits `docs` with every file in scope and the given reciprocal option.
fn audit(docs: &[OrgDocument], reciprocal: bool) -> DependencyHealthReport {
    audit_scoped(docs, reciprocal, &|_| true)
}

/// Audits `docs` reporting only files accepted by `scope`.
fn audit_scoped(
    docs: &[OrgDocument],
    reciprocal: bool,
    scope: &dyn Fn(&OrgDocument) -> bool,
) -> DependencyHealthReport {
    let refs: Vec<&OrgDocument> = docs.iter().collect();
    let options = HealthOptions {
        check_reciprocal: reciprocal,
    };
    audit_dependency_health(&refs, scope, &options)
}

/// Returns the findings of `kind` in `report`.
fn of_kind(report: &DependencyHealthReport, kind: HealthKind) -> Vec<&HealthFinding> {
    report.findings.iter().filter(|f| f.kind == kind).collect()
}

// endregion

// region Finding Classes

/// A reference to an undeclared ID is dangling and carries the holder's locator.
#[test]
fn dangling_reference_is_located() {
    let docs = vec![doc(
        "a.org",
        &task("TODO", "t1", Some("ids(\"ghost\")"), None),
    )];
    let report = audit(&docs, false);
    let hits = of_kind(&report, HealthKind::DanglingReference);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].locator, "id:t1");
    assert_eq!(hits[0].file, "a.org");
    assert_eq!(hits[0].line, 1);
    assert_eq!(hits[0].property, "BLOCKER");
    assert_eq!(hits[0].detail, "ghost");
}

/// Dangling IDs inside `:TRIGGER:` are reported against the TRIGGER property.
#[test]
fn dangling_trigger_reference_is_reported() {
    let docs = vec![doc(
        "a.org",
        &task("TODO", "t1", None, Some("ids(\"ghost\") todo!(\"NEXT\")")),
    )];
    let report = audit(&docs, false);
    let hits = of_kind(&report, HealthKind::DanglingReference);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].property, "TRIGGER");
}

/// Duplicate declarations are reported once per declaration; references to them are ambiguous.
#[test]
fn duplicate_ids_and_ambiguous_references_are_distinguished() {
    let docs = vec![
        doc("a.org", &task("TODO", "t1", Some("ids(\"dup\")"), None)),
        doc("b.org", &task("TODO", "dup", None, None)),
        doc("c.org", &task("TODO", "dup", None, None)),
    ];
    let report = audit(&docs, false);
    let dups = of_kind(&report, HealthKind::DuplicateId);
    assert_eq!(dups.len(), 2);
    assert!(dups[0].detail.contains("b.org:1") && dups[0].detail.contains("c.org:1"));
    assert_eq!(of_kind(&report, HealthKind::AmbiguousReference).len(), 1);
    assert!(of_kind(&report, HealthKind::DanglingReference).is_empty());
}

/// A cycle is reported once with a normalized member path, even among DONE entries.
#[test]
fn cycle_is_reported_once_even_for_completed_entries() {
    let docs = vec![
        doc("a.org", &task("DONE", "a1", Some("ids(\"b1\")"), None)),
        doc("b.org", &task("DONE", "b1", Some("ids(\"a1\")"), None)),
    ];
    let report = audit(&docs, false);
    let cycles = of_kind(&report, HealthKind::Cycle);
    assert_eq!(cycles.len(), 1);
    assert_eq!(cycles[0].locator, "id:a1");
    assert_eq!(cycles[0].detail, "id:a1 -> id:b1 -> id:a1");
}

/// A self-referencing blocker is a one-entry cycle.
#[test]
fn self_reference_is_a_cycle() {
    let docs = vec![doc("a.org", &task("TODO", "a1", Some("ids(\"a1\")"), None))];
    let report = audit(&docs, false);
    assert_eq!(
        of_kind(&report, HealthKind::Cycle)[0].detail,
        "id:a1 -> id:a1"
    );
}

/// Malformed and Emacs-only expressions are unsupported.
#[test]
fn unsupported_expressions_are_reported() {
    let docs = vec![
        doc(
            "a.org",
            &task("TODO", "t1", Some("bogus-finder(\"x\")"), None),
        ),
        doc(
            "b.org",
            &task("TODO", "t2", Some("relatives(from-top)"), None),
        ),
    ];
    let report = audit(&docs, false);
    let hits = of_kind(&report, HealthKind::UnsupportedExpression);
    assert!(hits.iter().any(|f| f.locator == "id:t1"));
    assert!(hits.iter().any(|f| f.locator == "id:t2"));
}

/// A clean chain produces no findings.
#[test]
fn healthy_chain_has_no_findings() {
    let docs = vec![
        doc("a.org", &task("TODO", "a1", Some("ids(\"b1\")"), None)),
        doc("b.org", &task("TODO", "b1", None, None)),
    ];
    assert!(audit(&docs, false).findings.is_empty());
}

// endregion

// region Scope And Reciprocal

/// Scope limits anchors but resolution still spans the workspace.
#[test]
fn scope_limits_findings_without_narrowing_resolution() {
    let docs = vec![
        doc(
            "in/a.org",
            &task("TODO", "a1", Some("ids(\"b1\" \"ghost\")"), None),
        ),
        doc(
            "out/b.org",
            &task("TODO", "b1", Some("ids(\"nope\")"), None),
        ),
    ];
    let report = audit_scoped(&docs, false, &|d| d.file.starts_with("in"));
    assert_eq!(report.workspace_files, 2);
    assert_eq!(report.scoped_files, 1);
    let dangling = of_kind(&report, HealthKind::DanglingReference);
    assert_eq!(
        dangling.len(),
        1,
        "b1 resolves outside the scope: {dangling:?}"
    );
    assert_eq!(dangling[0].detail, "ghost");
}

/// A cycle is reported when any member is in scope, anchored at an in-scope member.
#[test]
fn cycle_with_one_member_in_scope_is_reported_there() {
    let docs = vec![
        doc("in/a.org", &task("TODO", "a1", Some("ids(\"b1\")"), None)),
        doc("out/b.org", &task("TODO", "b1", Some("ids(\"a1\")"), None)),
    ];
    let report = audit_scoped(&docs, false, &|d| d.file.starts_with("out"));
    let cycles = of_kind(&report, HealthKind::Cycle);
    assert_eq!(cycles.len(), 1);
    assert_eq!(cycles[0].locator, "id:b1");
}

/// Missing reciprocal triggers appear only on request.
#[test]
fn missing_reciprocal_is_opt_in() {
    let docs = vec![
        doc("a.org", &task("TODO", "a1", Some("ids(\"b1\")"), None)),
        doc("b.org", &task("TODO", "b1", None, None)),
    ];
    assert!(audit(&docs, false).findings.is_empty());
    let report = audit(&docs, true);
    assert!(report.reciprocal_checked);
    let hits = of_kind(&report, HealthKind::MissingReciprocal);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].locator, "id:a1");
    assert_eq!(hits[0].detail, "id:b1");
}

/// A trigger resolving back to the dependent satisfies the reciprocal check.
#[test]
fn reciprocal_trigger_satisfies_check() {
    let docs = vec![
        doc("a.org", &task("TODO", "a1", Some("ids(\"b1\")"), None)),
        doc(
            "b.org",
            &task("TODO", "b1", None, Some("ids(\"a1\") todo!(\"NEXT\")")),
        ),
    ];
    assert!(audit(&docs, true).findings.is_empty());
}

// endregion
