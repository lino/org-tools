// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! In-memory property staging and trigger-state conflict detection for `org update dep batch`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::document::OrgDocument;
use crate::edna::graph::{existing_trigger_states_for_target, merge_blocker_id, merge_trigger_id};
use crate::property::set_property;
use crate::source::SourceFile;

use super::plan::ResolvedEdge;
use super::resolve::{EndpointKey, WorkspaceSnapshot};
use super::results::edge_result_for;
use super::{
    workspace_rel_path, BatchDiagnostic, BatchEdgeResult, BatchEdgeStatus, BatchIdAllocation,
    EndpointRole, PlannedFileWrite, ERR_TRIGGER_STATE_CONFLICT,
};

/// Working mutable copy of a single Org file staged during batch planning.
pub(crate) struct StagedFile {
    /// Original snapshot content.
    pub(crate) initial_content: String,
    /// Latest mutated content.
    pub(crate) current_content: String,
}

/// Stages ID insertions and symmetric `:BLOCKER:` / `:TRIGGER:` updates in memory.
pub(crate) fn apply_staged_mutations(
    snapshot: &WorkspaceSnapshot,
    resolved_edges: &[ResolvedEdge],
    allocations: &[BatchIdAllocation],
    diagnostics: &mut Vec<BatchDiagnostic>,
) -> Result<(BTreeMap<PathBuf, StagedFile>, Vec<BatchEdgeResult>), String> {
    let mut staged = init_staged_files(snapshot);
    stage_allocated_ids(&mut staged, resolved_edges, allocations)?;

    let mut seen_pairs: HashMap<(EndpointKey, EndpointKey), (String, usize)> = HashMap::new();
    let mut results = Vec::with_capacity(resolved_edges.len());
    for edge in resolved_edges {
        let res = stage_single_edge(&mut staged, edge, &mut seen_pairs, diagnostics)?;
        results.push(res);
    }
    Ok((staged, results))
}

/// Extracts only files whose staged content differs from their original snapshot.
pub(crate) fn collect_planned_writes(
    workspace_root: &Path,
    staged: &mut BTreeMap<PathBuf, StagedFile>,
) -> Vec<PlannedFileWrite> {
    let mut writes = Vec::new();
    for (path, sf) in std::mem::take(staged) {
        if sf.current_content != sf.initial_content {
            writes.push(PlannedFileWrite {
                rel_path: workspace_rel_path(workspace_root, &path),
                path,
                initial_content: sf.initial_content,
                new_content: sf.current_content,
            });
        }
    }
    writes
}

/// Creates a mutable working copy of every file in `snapshot`.
fn init_staged_files(snapshot: &WorkspaceSnapshot) -> BTreeMap<PathBuf, StagedFile> {
    snapshot
        .files
        .iter()
        .map(|(p, sf)| {
            (
                p.clone(),
                StagedFile {
                    initial_content: sf.origin.clone(),
                    current_content: sf.content.clone(),
                },
            )
        })
        .collect()
}

/// Writes newly allocated `:ID:` properties into `staged` in deterministic endpoint order.
fn stage_allocated_ids(
    staged: &mut BTreeMap<PathBuf, StagedFile>,
    resolved_edges: &[ResolvedEdge],
    allocations: &[BatchIdAllocation],
) -> Result<(), String> {
    let allocated_set: HashSet<&str> = allocations.iter().map(|a| a.id.as_str()).collect();
    let mut id_targets: BTreeMap<&EndpointKey, &str> = BTreeMap::new();
    for edge in resolved_edges {
        if allocated_set.contains(edge.blocker_id.as_str()) {
            id_targets.insert(&edge.blocker_key, &edge.blocker_id);
        }
        if allocated_set.contains(edge.blocked_id.as_str()) {
            id_targets.insert(&edge.blocked_key, &edge.blocked_id);
        }
    }
    for (key, id) in id_targets {
        stage_property_by_index(staged, key, "ID", id)?;
    }
    Ok(())
}

/// Validates trigger-state consistency and stages `:BLOCKER:` / `:TRIGGER:` for one edge.
fn stage_single_edge(
    staged: &mut BTreeMap<PathBuf, StagedFile>,
    edge: &ResolvedEdge,
    seen_pairs: &mut HashMap<(EndpointKey, EndpointKey), (String, usize)>,
    diagnostics: &mut Vec<BatchDiagnostic>,
) -> Result<BatchEdgeResult, String> {
    let pair = (edge.blocker_key.clone(), edge.blocked_key.clone());
    if let Some((prev_state, prev_idx)) = seen_pairs.get(&pair) {
        if !prev_state.eq_ignore_ascii_case(&edge.trigger_state) {
            diagnostics.push(trigger_conflict_diag(
                edge,
                format!(
                    "edges[{}] trigger_state '{}' conflicts with edges[{prev_idx}] trigger_state '{prev_state}' for the same pair",
                    edge.edge_index, edge.trigger_state
                ),
                None,
            ));
            return Ok(edge_result_for(edge, BatchEdgeStatus::Rejected));
        }
        return Ok(edge_result_for(edge, BatchEdgeStatus::AlreadyPresent));
    }

    if let Some(existing_state) = find_existing_trigger_conflict(
        staged,
        &edge.blocker_key,
        &edge.blocked_id,
        &edge.trigger_state,
    ) {
        diagnostics.push(trigger_conflict_diag(
            edge,
            format!(
                "edges[{}] trigger_state '{}' conflicts with existing :TRIGGER: state '{existing_state}' on '{}'",
                edge.edge_index, edge.trigger_state, edge.blocker_raw
            ),
            Some(EndpointRole::Blocker),
        ));
        return Ok(edge_result_for(edge, BatchEdgeStatus::Rejected));
    }

    seen_pairs.insert(pair, (edge.trigger_state.clone(), edge.edge_index));
    let cur_blk = current_prop(staged, &edge.blocked_key, "BLOCKER");
    let next_blk = merge_blocker_id(cur_blk.as_deref(), &edge.blocker_id);
    let blk_changed = stage_property_by_index(staged, &edge.blocked_key, "BLOCKER", &next_blk)?;

    let cur_trg = current_prop(staged, &edge.blocker_key, "TRIGGER");
    let next_trg = merge_trigger_id(cur_trg.as_deref(), &edge.blocked_id, &edge.trigger_state);
    let trg_changed = stage_property_by_index(staged, &edge.blocker_key, "TRIGGER", &next_trg)?;

    let status = if blk_changed || trg_changed {
        BatchEdgeStatus::Added
    } else {
        BatchEdgeStatus::AlreadyPresent
    };
    Ok(edge_result_for(edge, status))
}

/// Builds a [`BatchDiagnostic`] for a trigger-state conflict.
fn trigger_conflict_diag(
    edge: &ResolvedEdge,
    message: String,
    role: Option<EndpointRole>,
) -> BatchDiagnostic {
    BatchDiagnostic {
        code: ERR_TRIGGER_STATE_CONFLICT.to_string(),
        message,
        edge_index: Some(edge.edge_index),
        endpoint_role: role,
        locator: Some(edge.blocker_raw.clone()),
        workspace: None,
        cycle_path: None,
    }
}

/// Checks whether `blocker_key` already has an explicit `:TRIGGER:` state for `blocked_id` differing from `requested`.
fn find_existing_trigger_conflict(
    staged: &BTreeMap<PathBuf, StagedFile>,
    blocker_key: &EndpointKey,
    blocked_id: &str,
    requested: &str,
) -> Option<String> {
    let cur = current_prop(staged, blocker_key, "TRIGGER");
    existing_trigger_states_for_target(cur.as_deref(), blocked_id)
        .into_iter()
        .find(|st| !st.eq_ignore_ascii_case(requested))
}

/// Reads `prop_key` for `key` from `staged`.
fn current_prop(
    staged: &BTreeMap<PathBuf, StagedFile>,
    key: &EndpointKey,
    prop_key: &str,
) -> Option<String> {
    let raw = &staged.get(&key.file)?.current_content;
    let doc = OrgDocument::from_source(&SourceFile::new(key.file.clone(), raw.clone()));
    doc.property(key.entry_idx, prop_key).map(str::to_string)
}

/// Sets `prop_key = value` on `key` inside `staged`, returning whether the file changed.
fn stage_property_by_index(
    staged: &mut BTreeMap<PathBuf, StagedFile>,
    key: &EndpointKey,
    prop_key: &str,
    value: &str,
) -> Result<bool, String> {
    let entry = staged
        .get_mut(&key.file)
        .ok_or_else(|| format!("missing staged file {}", key.file.display()))?;
    let src = SourceFile::new(key.file.clone(), entry.current_content.clone());
    let doc = OrgDocument::from_source(&src);
    let res = set_property(&src, &doc, key.entry_idx, prop_key, value)?;
    if res.changed {
        entry.current_content = res.content;
    }
    Ok(res.changed)
}
