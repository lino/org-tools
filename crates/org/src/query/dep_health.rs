// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Workspace audit entrypoint and renderers for `org query dep-health`.
//!
//! The audit resolves dependencies across every `.org` file of the workspace and
//! only filters which findings are reported by the optional display paths.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use org_tools_core::document::OrgDocument;
use org_tools_core::edna::{audit_dependency_health, DependencyHealthReport, HealthOptions};

use super::why_blocked::{display_filters, in_display_scope, load_workspace_docs};

/// Audits the workspace at `workspace`, reporting only findings under `paths` (all when empty).
///
/// Returns an error when the workspace or a display path does not exist.
pub fn audit_workspace(
    workspace: &Path,
    paths: &[PathBuf],
    options: &HealthOptions,
) -> Result<DependencyHealthReport, String> {
    let docs = load_workspace_docs(workspace)?;
    let filters = display_filters(paths, workspace)?;
    let refs: Vec<&OrgDocument> = docs.iter().collect();
    let in_scope = |doc: &OrgDocument| in_display_scope(doc, &filters);
    Ok(audit_dependency_health(&refs, &in_scope, options))
}

/// Renders `report` as pretty JSON conforming to `org-dep-health-output.schema.json`.
pub fn render_json(report: &DependencyHealthReport) -> String {
    serde_json::to_string_pretty(report).unwrap_or_default()
}

/// Renders `report` as a human-readable list followed by a one-line summary.
pub fn render_human(report: &DependencyHealthReport) -> String {
    let mut out = String::new();
    for f in &report.findings {
        out.push_str(&format!(
            "{}:{}: {}: {} [{}] ({})\n",
            f.file,
            f.line,
            f.kind.as_str(),
            f.message,
            f.locator,
            f.detail
        ));
    }
    if report.findings.is_empty() {
        out.push_str("No dependency problems found.\n");
    }
    out.push_str(&format!(
        "{} finding(s) in {} of {} workspace file(s).\n",
        report.findings.len(),
        report.scoped_files,
        report.workspace_files
    ));
    out
}

/// Renders the distinct locators of the findings, one per line.
pub fn render_locators(report: &DependencyHealthReport) -> String {
    let unique: BTreeSet<&str> = report.findings.iter().map(|f| f.locator.as_str()).collect();
    unique.into_iter().map(|l| format!("{l}\n")).collect()
}
