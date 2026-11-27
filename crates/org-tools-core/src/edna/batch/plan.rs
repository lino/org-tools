// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Batch request planning orchestration and in-memory UUIDv4 allocation.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::id::mint_random_uuid_v4;

use super::cycle::validate_combined_cycles;
use super::resolve::{EndpointCtx, EndpointKey, WorkspaceSnapshot};
use super::stage::{apply_staged_mutations, collect_planned_writes};
use super::tasks;
use super::{
    workspace_rel_path, BatchDiagnostic, BatchEdgeInput, BatchEdgeResult, BatchEdgeStatus,
    BatchIdAllocation, BatchPlan, BatchRequestInput, BatchStatus, EndpointRole, ERR_EMPTY_EDGES,
    ERR_INVALID_TRIGGER_STATE, ERR_SELF_DEPENDENCY,
};

// region Internal Types

/// Resolved edge pairing canonical endpoints with their assigned IDs and trigger state.
pub(crate) struct ResolvedEdge {
    /// Zero-based input index.
    pub(crate) edge_index: usize,
    /// Original blocker locator string.
    pub(crate) blocker_raw: String,
    /// Original blocked locator string.
    pub(crate) blocked_raw: String,
    /// Effective trigger state keyword.
    pub(crate) trigger_state: String,
    /// Canonical blocker endpoint key.
    pub(crate) blocker_key: EndpointKey,
    /// Canonical blocked endpoint key.
    pub(crate) blocked_key: EndpointKey,
    /// Resolved or newly minted blocker `:ID:`.
    pub(crate) blocker_id: String,
    /// Resolved or newly minted blocked `:ID:`.
    pub(crate) blocked_id: String,
}

/// Resolution outcome for one edge (complete or partial when an endpoint failed).
enum EdgeResolution {
    /// Both endpoints resolved cleanly and received IDs.
    Ready(ResolvedEdge),
    /// One or both endpoints failed, preserving any resolved existing IDs.
    Failed {
        /// Existing blocker `:ID:` when the blocker resolved.
        blocker_id: Option<String>,
        /// Existing blocked `:ID:` when the blocked heading resolved.
        blocked_id: Option<String>,
    },
}

/// Mutable state threaded through endpoint resolution and ID allocation.
struct AllocationState<'a, F> {
    /// Immutable workspace snapshot.
    snapshot: &'a WorkspaceSnapshot,
    /// Whether minted IDs are provisional dry-run previews.
    dry_run: bool,
    /// Assigned IDs keyed by canonical endpoint.
    assigned_ids: HashMap<EndpointKey, String>,
    /// Newly minted ID allocations in first-seen order.
    allocations: Vec<BatchIdAllocation>,
    /// Accumulated validation diagnostics.
    diagnostics: Vec<BatchDiagnostic>,
    /// UUID generator callback.
    mint_id: F,
}

// endregion

// region Planning Entrypoint

/// Plans an edge-only batch using default RFC 9562 UUIDv4 minting.
pub fn plan_dep_batch(
    workspace: &Path,
    edges: &[BatchEdgeInput],
    dry_run: bool,
) -> Result<BatchPlan, String> {
    plan_dep_batch_with_id_gen(workspace, edges, dry_run, mint_random_uuid_v4)
}

/// Plans an edge-only batch using a caller-supplied ID generator `mint_id`.
pub fn plan_dep_batch_with_id_gen<F>(
    workspace: &Path,
    edges: &[BatchEdgeInput],
    dry_run: bool,
    mint_id: F,
) -> Result<BatchPlan, String>
where
    F: FnMut() -> String,
{
    plan_batch_request_with_id_gen(
        workspace,
        &BatchRequestInput::edges_only(edges),
        dry_run,
        mint_id,
    )
}

/// Plans a full request (tasks plus edges) using default RFC 9562 UUIDv4 minting.
pub fn plan_batch_request(
    workspace: &Path,
    request: &BatchRequestInput,
    dry_run: bool,
) -> Result<BatchPlan, String> {
    plan_batch_request_with_id_gen(workspace, request, dry_run, mint_random_uuid_v4)
}

/// Plans a full request using a caller-supplied ID generator `mint_id`.
///
/// Tasks are staged into the snapshot first so every edge, including those
/// referencing `alias:<name>`, is validated against one combined snapshot.
pub fn plan_batch_request_with_id_gen<F>(
    workspace: &Path,
    request: &BatchRequestInput,
    dry_run: bool,
    mut mint_id: F,
) -> Result<BatchPlan, String>
where
    F: FnMut() -> String,
{
    let snapshot = WorkspaceSnapshot::load(workspace)?;
    let files_scanned = snapshot.files.len();
    if request.edges.is_empty() && request.tasks.is_empty() {
        return Ok(empty_edges_plan(snapshot.root, files_scanned));
    }
    let prepared = match tasks::prepare_tasks(&snapshot, request, dry_run, &mut mint_id) {
        Ok(prepared) => prepared,
        Err(diagnostics) => {
            let results = build_rejected_edge_results(&request.edges, &[]);
            return Ok(rejected_plan(
                snapshot.root,
                files_scanned,
                results,
                diagnostics,
            ));
        }
    };
    let edges = tasks::rewrite_alias_refs(&request.edges, &prepared.alias_ids);
    let working = prepared.snapshot.unwrap_or(snapshot);
    let mut plan = plan_edges(working, &edges, dry_run, mint_id)?;
    tasks::restore_raw_locators(&mut plan, &request.edges, &edges);
    if plan.status != BatchStatus::Rejected && !prepared.results.is_empty() {
        plan.request_id = Some(request.effective_request_id());
        plan.tasks = prepared.results;
    }
    Ok(plan)
}

/// Resolves, stages, and cycle-checks `edges` against `snapshot`.
fn plan_edges<F>(
    snapshot: WorkspaceSnapshot,
    edges: &[BatchEdgeInput],
    dry_run: bool,
    mint_id: F,
) -> Result<BatchPlan, String>
where
    F: FnMut() -> String,
{
    let files_scanned = snapshot.files.len();
    let (resolutions, allocations, mut diagnostics) =
        resolve_all_edges(&snapshot, edges, dry_run, mint_id);
    if !diagnostics.is_empty() {
        let results = build_rejected_edge_results(edges, &resolutions);
        return Ok(rejected_plan(
            snapshot.root,
            files_scanned,
            results,
            diagnostics,
        ));
    }

    let ready: Vec<ResolvedEdge> = resolutions
        .into_iter()
        .filter_map(|r| match r {
            EdgeResolution::Ready(e) => Some(e),
            EdgeResolution::Failed { .. } => None,
        })
        .collect();
    let (mut staged, edge_results) =
        apply_staged_mutations(&snapshot, &ready, &allocations, &mut diagnostics)?;
    if diagnostics.is_empty() {
        validate_combined_cycles(&snapshot, &staged, &ready, &mut diagnostics);
    }
    if !diagnostics.is_empty() {
        return Ok(rejected_plan(
            snapshot.root,
            files_scanned,
            mark_all_rejected(edge_results),
            diagnostics,
        ));
    }

    let planned_files = collect_planned_writes(&snapshot.root, &mut staged);
    let status = if planned_files.is_empty() {
        BatchStatus::Noop
    } else {
        BatchStatus::Planned
    };
    Ok(BatchPlan {
        workspace_root: snapshot.root,
        files_scanned,
        status,
        request_id: None,
        tasks: Vec::new(),
        edges: edge_results,
        id_allocations: allocations,
        planned_files,
        diagnostics,
    })
}

/// Builds the rejected plan returned when `edges` is empty.
fn empty_edges_plan(root: PathBuf, files_scanned: usize) -> BatchPlan {
    rejected_plan(
        root,
        files_scanned,
        Vec::new(),
        vec![BatchDiagnostic {
            code: ERR_EMPTY_EDGES.to_string(),
            message: "batch request requires a nonempty 'edges' or 'tasks' array".to_string(),
            edge_index: None,
            endpoint_role: None,
            locator: None,
            workspace: None,
            cycle_path: None,
        }],
    )
}

// endregion

// region Endpoint Resolution & ID Allocation

/// Resolves every edge endpoint against `snapshot` and mints one UUID per ID-less heading.
fn resolve_all_edges<F>(
    snapshot: &WorkspaceSnapshot,
    edges: &[BatchEdgeInput],
    dry_run: bool,
    mint_id: F,
) -> (
    Vec<EdgeResolution>,
    Vec<BatchIdAllocation>,
    Vec<BatchDiagnostic>,
)
where
    F: FnMut() -> String,
{
    let mut state = AllocationState {
        snapshot,
        dry_run,
        assigned_ids: HashMap::new(),
        allocations: Vec::new(),
        diagnostics: Vec::new(),
        mint_id,
    };
    let resolutions = edges
        .iter()
        .enumerate()
        .map(|(idx, edge)| resolve_single_edge(&mut state, idx, edge))
        .collect();
    (resolutions, state.allocations, state.diagnostics)
}

/// Resolves and validates one input edge against `state.snapshot`.
fn resolve_single_edge<F: FnMut() -> String>(
    state: &mut AllocationState<'_, F>,
    idx: usize,
    edge: &BatchEdgeInput,
) -> EdgeResolution {
    let trigger = edge.trigger_state.trim();
    if trigger.is_empty() || trigger.chars().any(char::is_whitespace) {
        state.diagnostics.push(BatchDiagnostic {
            code: ERR_INVALID_TRIGGER_STATE.to_string(),
            message: format!("edges[{idx}].trigger_state must be a single non-empty keyword"),
            edge_index: Some(idx),
            endpoint_role: None,
            locator: None,
            workspace: None,
            cycle_path: None,
        });
        return EdgeResolution::Failed {
            blocker_id: None,
            blocked_id: None,
        };
    }

    let bkr_res = state.snapshot.resolve_endpoint(&EndpointCtx::edge(
        idx,
        EndpointRole::Blocker,
        &edge.blocker,
    ));
    let bkd_res = state.snapshot.resolve_endpoint(&EndpointCtx::edge(
        idx,
        EndpointRole::Blocked,
        &edge.blocked,
    ));
    if let Err(d) = &bkr_res {
        state.diagnostics.push((**d).clone());
    }
    if let Err(d) = &bkd_res {
        state.diagnostics.push((**d).clone());
    }
    let (blocker_key, blocked_key) = match (bkr_res, bkd_res) {
        (Ok(bkr), Ok(bkd)) => (bkr, bkd),
        (bkr_opt, bkd_opt) => {
            return EdgeResolution::Failed {
                blocker_id: bkr_opt.ok().and_then(|k| state.snapshot.existing_id(&k)),
                blocked_id: bkd_opt.ok().and_then(|k| state.snapshot.existing_id(&k)),
            };
        }
    };

    if blocker_key == blocked_key {
        let loc = state.snapshot.actionable_locator(&blocker_key);
        let existing = state.snapshot.existing_id(&blocker_key);
        state.diagnostics.push(BatchDiagnostic {
            code: ERR_SELF_DEPENDENCY.to_string(),
            message: format!("edges[{idx}] cannot depend on itself ({loc})"),
            edge_index: Some(idx),
            endpoint_role: None,
            locator: Some(edge.blocked.clone()),
            workspace: Some(state.snapshot.root.display().to_string()),
            cycle_path: Some(vec![loc.clone(), loc]),
        });
        return EdgeResolution::Failed {
            blocker_id: existing.clone(),
            blocked_id: existing,
        };
    }

    let blocker_id = ensure_endpoint_id(state, &blocker_key);
    let blocked_id = ensure_endpoint_id(state, &blocked_key);
    EdgeResolution::Ready(ResolvedEdge {
        edge_index: idx,
        blocker_raw: edge.blocker.clone(),
        blocked_raw: edge.blocked.clone(),
        trigger_state: trigger.to_string(),
        blocker_key,
        blocked_key,
        blocker_id,
        blocked_id,
    })
}

/// Returns the existing or newly minted `:ID:` for `key`, recording allocations once per endpoint.
fn ensure_endpoint_id<F: FnMut() -> String>(
    state: &mut AllocationState<'_, F>,
    key: &EndpointKey,
) -> String {
    if let Some(id) = state.assigned_ids.get(key) {
        return id.clone();
    }
    if let Some(existing) = state.snapshot.existing_id(key) {
        state.assigned_ids.insert(key.clone(), existing.clone());
        return existing;
    }
    let minted = (state.mint_id)();
    state.assigned_ids.insert(key.clone(), minted.clone());
    state.allocations.push(BatchIdAllocation {
        locator: state.snapshot.actionable_locator(key),
        file: workspace_rel_path(&state.snapshot.root, &key.file),
        line: state.snapshot.original_line(key),
        id: minted.clone(),
        provisional: state.dry_run,
    });
    minted
}

// endregion

// region Result Builders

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
fn build_rejected_edge_results(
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
fn mark_all_rejected(mut results: Vec<BatchEdgeResult>) -> Vec<BatchEdgeResult> {
    for r in &mut results {
        r.status = BatchEdgeStatus::Rejected;
    }
    results
}

/// Constructs a rejected [`BatchPlan`] with zero planned file writes.
fn rejected_plan(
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

// endregion
