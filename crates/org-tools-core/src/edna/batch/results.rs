// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Edge-result and rejected-plan builders shared by batch planning stages.

use std::path::PathBuf;

use super::plan::{EdgeResolution, ResolvedEdge};
use super::{
    BatchDiagnostic, BatchEdgeInput, BatchEdgeResult, BatchEdgeStatus, BatchPlan, BatchStatus,
};

/// Builds a [`BatchEdgeResult`] from a resolved edge and status.
pub(crate) fn edge_result_for(edge: &ResolvedEdge, status: BatchEdgeStatus) -> BatchEdgeResult {
    BatchEdgeResult {
        edge_index: edge.edge_index,
        blocker: edge.blocker_raw.clone(),
        blocked: edge.blocked_raw.clone(),
        trigger_state: edge.trigger_state.clone(),
        blocker_id: Some(edge.blocker_id.clone()),
        blocked_id: Some(edge.blocked_id.clone()),
        status,
    }
}

/// Builds per-edge rejected results preserving resolved IDs where available.
pub(crate) fn build_rejected_edge_results(
    edges: &[BatchEdgeInput],
    resolutions: &[EdgeResolution],
) -> Vec<BatchEdgeResult> {
    edges
        .iter()
        .enumerate()
        .map(|(idx, raw)| match resolutions.get(idx) {
            Some(EdgeResolution::Ready(r)) => edge_result_for(r, BatchEdgeStatus::Rejected),
            Some(EdgeResolution::Failed {
                blocker_id,
                blocked_id,
            }) => BatchEdgeResult {
                edge_index: idx,
                blocker: raw.blocker.clone(),
                blocked: raw.blocked.clone(),
                trigger_state: raw.trigger_state.clone(),
                blocker_id: blocker_id.clone(),
                blocked_id: blocked_id.clone(),
                status: BatchEdgeStatus::Rejected,
            },
            None => BatchEdgeResult {
                edge_index: idx,
                blocker: raw.blocker.clone(),
                blocked: raw.blocked.clone(),
                trigger_state: raw.trigger_state.clone(),
                blocker_id: None,
                blocked_id: None,
                status: BatchEdgeStatus::Rejected,
            },
        })
        .collect()
}

/// Marks every edge result as rejected when a batch-level validation fails.
pub(crate) fn mark_all_rejected(mut results: Vec<BatchEdgeResult>) -> Vec<BatchEdgeResult> {
    for r in &mut results {
        r.status = BatchEdgeStatus::Rejected;
    }
    results
}

/// Constructs a rejected [`BatchPlan`] with zero planned file writes.
pub(crate) fn rejected_plan(
    workspace_root: PathBuf,
    files_scanned: usize,
    edges: Vec<BatchEdgeResult>,
    diagnostics: Vec<BatchDiagnostic>,
) -> BatchPlan {
    BatchPlan {
        workspace_root,
        files_scanned,
        status: BatchStatus::Rejected,
        request_id: None,
        tasks: Vec::new(),
        edges,
        id_allocations: Vec::new(),
        planned_files: Vec::new(),
        diagnostics,
    }
}
