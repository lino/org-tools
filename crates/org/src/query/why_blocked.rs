// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Workspace loading, locator resolution, and rendering shared by
//! `org query why-blocked` and the `org_query_why_blocked` MCP tool.
//!
//! Resolution always runs against every `.org` file in the workspace, so a task
//! outside any display scope still resolves its prerequisites.

use std::path::{Path, PathBuf};

use org_tools_core::document::OrgDocument;
use org_tools_core::edna::{explain_blocked, BlockedExplanation, ExplainNode};
use org_tools_core::files::{canonicalize_clean, collect_org_files};
use org_tools_core::locator::{resolve_in_document, OrgLocator};

use crate::commands::parse_org_files;

/// Parses every `.org` file under `workspace` into documents.
///
/// Returns an error when `workspace` is not an existing directory.
pub fn load_workspace_docs(workspace: &Path) -> Result<Vec<OrgDocument>, String> {
    if !workspace.is_dir() {
        return Err(format!(
            "workspace directory not found: {}",
            workspace.display()
        ));
    }
    Ok(parse_org_files(&collect_org_files(&[
        workspace.to_path_buf()
    ])))
}

/// Finds the index of the document at `file`, trying `file` as given and under `workspace`.
fn find_doc_index(docs: &[OrgDocument], file: &Path, workspace: &Path) -> Option<usize> {
    let candidates = [file.to_path_buf(), workspace.join(file)];
    for cand in &candidates {
        if let Some(i) = docs.iter().position(|d| d.file == *cand) {
            return Some(i);
        }
        let Ok(canon) = canonicalize_clean(cand) else {
            continue;
        };
        let hit = docs
            .iter()
            .position(|d| canonicalize_clean(&d.file).ok().as_ref() == Some(&canon));
        if hit.is_some() {
            return hit;
        }
    }
    None
}

/// Resolves `locator` to `(document index, entry index)` among `docs`.
///
/// `id:` locators must match exactly one entry or file node in the workspace.
pub fn resolve_entry(
    locator: &OrgLocator,
    docs: &[OrgDocument],
    workspace: &Path,
) -> Result<(usize, usize), String> {
    let OrgLocator::Id(id) = locator else {
        return resolve_file_scoped(locator, docs, workspace);
    };
    let hits: Vec<(usize, usize)> = docs
        .iter()
        .enumerate()
        .filter_map(|(i, d)| {
            resolve_in_document(locator, d)
                .ok()
                .map(|r| (i, r.entry_index))
        })
        .collect();
    match hits.as_slice() {
        [] => Err(format!("entry not found: id:{id}")),
        [one] => Ok(*one),
        many => Err(format!(
            "ambiguous locator: id:{id} matches {} entries",
            many.len()
        )),
    }
}

/// Resolves a `<file>::...` locator against the workspace documents.
fn resolve_file_scoped(
    locator: &OrgLocator,
    docs: &[OrgDocument],
    workspace: &Path,
) -> Result<(usize, usize), String> {
    let (OrgLocator::CustomId { file, .. }
    | OrgLocator::OutlinePath { file, .. }
    | OrgLocator::LineRef { file, .. }) = locator
    else {
        return Err(format!("unsupported locator: {locator}"));
    };
    let Some(doc_idx) = find_doc_index(docs, file, workspace) else {
        return Err(format!("file not found in workspace: {}", file.display()));
    };
    resolve_in_document(locator, &docs[doc_idx])
        .map(|r| (doc_idx, r.entry_index))
        .map_err(|e| e.to_string())
}

/// Explains why the entry at `locator` is blocked, resolving across every workspace file.
pub fn explain_locator(
    docs: &[OrgDocument],
    workspace: &Path,
    locator: &OrgLocator,
) -> Result<BlockedExplanation, String> {
    let (doc_idx, entry_idx) = resolve_entry(locator, docs, workspace)?;
    let refs: Vec<&OrgDocument> = docs.iter().collect();
    Ok(explain_blocked(&refs, &docs[doc_idx], entry_idx))
}

/// Resolves explicit display paths (files or directories) to canonical filters.
///
/// Relative paths that do not exist as given are retried under `workspace`.
pub fn display_filters(paths: &[PathBuf], workspace: &Path) -> Result<Vec<PathBuf>, String> {
    paths
        .iter()
        .map(|p| {
            canonicalize_clean(p)
                .or_else(|_| canonicalize_clean(&workspace.join(p)))
                .map_err(|_| format!("path not found: {}", p.display()))
        })
        .collect()
}

/// Returns `true` when `doc` lives under any of `filters` (or `filters` is empty).
pub fn in_display_scope(doc: &OrgDocument, filters: &[PathBuf]) -> bool {
    if filters.is_empty() {
        return true;
    }
    let Ok(canon) = canonicalize_clean(&doc.file) else {
        return false;
    };
    filters.iter().any(|f| canon.starts_with(f))
}

/// Renders `expl` as pretty JSON conforming to `org-why-blocked-output.schema.json`.
pub fn render_json(expl: &BlockedExplanation) -> String {
    serde_json::to_string_pretty(expl).unwrap_or_default()
}

/// Formats a node as `[KEYWORD ]Title (file:line)`.
fn format_node(node: &ExplainNode) -> String {
    let kw = node
        .keyword
        .as_deref()
        .map(|k| format!("{k} "))
        .unwrap_or_default();
    format!("{kw}{} ({}:{})", node.title, node.file, node.line)
}

/// Renders `expl` as a human-readable report.
pub fn render_human(expl: &BlockedExplanation) -> String {
    let mut out = format!("{}\n", format_node(&expl.entry));
    if !expl.blocked {
        out.push_str("Not blocked.\n");
    } else {
        out.push_str("Blocked by (in order):\n");
        for (n, path) in expl.prerequisite_paths.iter().enumerate() {
            let chain: Vec<String> = path.iter().map(format_node).collect();
            out.push_str(&format!("  {}. {}\n", n + 1, chain.join(" -> ")));
        }
    }
    if !expl.actionable.is_empty() {
        out.push_str("Actionable now:\n");
        for node in &expl.actionable {
            out.push_str(&format!("  - {} [{}]\n", format_node(node), node.locator));
        }
    }
    for d in &expl.diagnostics {
        let kind = serde_json::to_value(d.kind)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        out.push_str(&format!(
            "{kind}: {} ({}:{} {})\n",
            d.message, d.file, d.line, d.locator
        ));
    }
    out
}

/// Renders the actionable leaf locators, one per line.
pub fn render_locators(expl: &BlockedExplanation) -> String {
    expl.actionable
        .iter()
        .map(|n| format!("{}\n", n.locator))
        .collect()
}
