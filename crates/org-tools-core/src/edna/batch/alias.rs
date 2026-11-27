// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Request-local alias references for `org update dep batch`: validation,
//! rewriting to `id:` locators, and restoring the caller's original endpoints.

use std::collections::{HashMap, HashSet};

use super::{
    BatchDiagnostic, BatchEdgeInput, BatchPlan, BatchTaskInput, EndpointRole, ALIAS_REF_PREFIX,
    ERR_UNKNOWN_ALIAS,
};

/// Returns the alias name when `raw` is an `alias:<name>` endpoint reference.
pub(crate) fn alias_of(raw: &str) -> Option<&str> {
    raw.trim().strip_prefix(ALIAS_REF_PREFIX).map(str::trim)
}

/// Rewrites alias endpoints to `id:<uuid>` locators for the edge pipeline.
pub(crate) fn rewrite_alias_refs(
    edges: &[BatchEdgeInput],
    alias_ids: &HashMap<String, String>,
) -> Vec<BatchEdgeInput> {
    let rewrite = |raw: &str| match alias_of(raw).and_then(|name| alias_ids.get(name)) {
        Some(id) => format!("id:{id}"),
        None => raw.to_string(),
    };
    edges
        .iter()
        .map(|edge| BatchEdgeInput {
            blocker: rewrite(&edge.blocker),
            blocked: rewrite(&edge.blocked),
            trigger_state: edge.trigger_state.clone(),
        })
        .collect()
}

/// Restores the caller's original endpoint strings in edge results and diagnostics.
pub(crate) fn restore_raw_locators(
    plan: &mut BatchPlan,
    original: &[BatchEdgeInput],
    rewritten: &[BatchEdgeInput],
) {
    for result in &mut plan.edges {
        if let Some(raw) = original.get(result.edge_index) {
            result.blocker = raw.blocker.clone();
            result.blocked = raw.blocked.clone();
        }
    }
    for diag in &mut plan.diagnostics {
        let (Some(idx), Some(locator)) = (diag.edge_index, diag.locator.as_deref()) else {
            continue;
        };
        let (Some(raw), Some(rew)) = (original.get(idx), rewritten.get(idx)) else {
            continue;
        };
        if locator == rew.blocker {
            diag.locator = Some(raw.blocker.clone());
        } else if locator == rew.blocked {
            diag.locator = Some(raw.blocked.clone());
        }
    }
}

/// Rejects edge endpoints that reference an alias no task declares.
pub(crate) fn check_alias_refs(
    edges: &[BatchEdgeInput],
    tasks: &[BatchTaskInput],
) -> Vec<BatchDiagnostic> {
    let declared: HashSet<&str> = tasks.iter().map(|t| t.alias.as_str()).collect();
    let mut diagnostics = Vec::new();
    for (idx, edge) in edges.iter().enumerate() {
        for (role, raw) in [
            (EndpointRole::Blocker, &edge.blocker),
            (EndpointRole::Blocked, &edge.blocked),
        ] {
            let Some(name) = alias_of(raw) else { continue };
            if declared.contains(name) {
                continue;
            }
            diagnostics.push(BatchDiagnostic {
                code: ERR_UNKNOWN_ALIAS.to_string(),
                message: format!(
                    "edges[{idx}].{} references unknown alias '{name}'",
                    role.field_name()
                ),
                edge_index: Some(idx),
                endpoint_role: Some(role),
                locator: Some(raw.clone()),
                workspace: None,
                cycle_path: None,
            });
        }
    }
    diagnostics
}
