// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Snapshot-verified per-file atomic commit and partial-write reporting for
//! `org update dep batch`.

use std::path::{Path, PathBuf};

use crate::files::write_file_atomic;

use super::{
    BatchDiagnostic, BatchPlan, BatchStatus, PlannedFileWrite, ERR_CONCURRENT_MODIFICATION,
    ERR_WRITE_FAILED,
};

/// Result of committing a validated [`BatchPlan`] to disk.
#[derive(Debug, Clone)]
pub struct BatchCommitReport {
    /// Final commit status (`Applied`, `Noop`, `Rejected`, or `Partial`).
    pub status: BatchStatus,
    /// Files successfully written atomically to disk.
    pub written_paths: Vec<PathBuf>,
    /// Files still pending replacement after a mid-write failure.
    pub pending_paths: Vec<PathBuf>,
    /// Diagnostics emitted during pre-write snapshot verification or replacement.
    pub diagnostics: Vec<BatchDiagnostic>,
}

/// Verifies disk snapshots and atomically commits every changed file in `plan`.
pub fn commit_dep_batch(plan: &BatchPlan) -> BatchCommitReport {
    commit_dep_batch_with_writer(plan, write_file_atomic)
}

/// Verifies disk snapshots and commits every changed file using a custom `writer`.
pub fn commit_dep_batch_with_writer<W>(plan: &BatchPlan, mut writer: W) -> BatchCommitReport
where
    W: FnMut(&Path, &str) -> std::io::Result<()>,
{
    if plan.status == BatchStatus::Rejected {
        return BatchCommitReport {
            status: BatchStatus::Rejected,
            written_paths: Vec::new(),
            pending_paths: Vec::new(),
            diagnostics: plan.diagnostics.clone(),
        };
    }
    if plan.planned_files.is_empty() {
        return BatchCommitReport {
            status: BatchStatus::Noop,
            written_paths: Vec::new(),
            pending_paths: Vec::new(),
            diagnostics: Vec::new(),
        };
    }

    let conflict_diags = verify_disk_snapshots(&plan.workspace_root, &plan.planned_files);
    if !conflict_diags.is_empty() {
        return BatchCommitReport {
            status: BatchStatus::Rejected,
            written_paths: Vec::new(),
            pending_paths: plan.planned_files.iter().map(|f| f.path.clone()).collect(),
            diagnostics: conflict_diags,
        };
    }

    let mut written_paths = Vec::with_capacity(plan.planned_files.len());
    for (idx, file) in plan.planned_files.iter().enumerate() {
        if let Err(err) = writer(&file.path, &file.new_content) {
            let pending_paths: Vec<PathBuf> = plan.planned_files[idx..]
                .iter()
                .map(|f| f.path.clone())
                .collect();
            let diag = BatchDiagnostic {
                code: ERR_WRITE_FAILED.to_string(),
                message: format!(
                    "failed to replace {}: {err} ({} written, {} pending)",
                    file.rel_path,
                    written_paths.len(),
                    pending_paths.len()
                ),
                edge_index: None,
                endpoint_role: None,
                locator: Some(file.rel_path.clone()),
                workspace: Some(plan.workspace_root.display().to_string()),
                cycle_path: None,
            };
            return BatchCommitReport {
                status: BatchStatus::Partial,
                written_paths,
                pending_paths,
                diagnostics: vec![diag],
            };
        }
        written_paths.push(file.path.clone());
    }

    BatchCommitReport {
        status: BatchStatus::Applied,
        written_paths,
        pending_paths: Vec::new(),
        diagnostics: Vec::new(),
    }
}

/// Checks that every target file on disk still matches its original snapshot text.
fn verify_disk_snapshots(
    workspace_root: &Path,
    planned: &[PlannedFileWrite],
) -> Vec<BatchDiagnostic> {
    let mut diags = Vec::new();
    for file in planned {
        match std::fs::read_to_string(&file.path) {
            Ok(current) if current == file.initial_content => {}
            Ok(_) => diags.push(BatchDiagnostic {
                code: ERR_CONCURRENT_MODIFICATION.to_string(),
                message: format!(
                    "file '{}' changed on disk after snapshot load; aborting batch before any write",
                    file.rel_path
                ),
                edge_index: None,
                endpoint_role: None,
                locator: Some(file.rel_path.clone()),
                workspace: Some(workspace_root.display().to_string()),
                cycle_path: None,
            }),
            Err(err) => diags.push(BatchDiagnostic {
                code: ERR_CONCURRENT_MODIFICATION.to_string(),
                message: format!(
                    "unable to re-read '{}' before commit ({err}); aborting batch before any write",
                    file.rel_path
                ),
                edge_index: None,
                endpoint_role: None,
                locator: Some(file.rel_path.clone()),
                workspace: Some(workspace_root.display().to_string()),
                cycle_path: None,
            }),
        }
    }
    diags
}
