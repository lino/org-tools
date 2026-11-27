// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Batch `org-edna` dependency planning, combined-graph cycle validation, and
//! snapshot-verified per-file atomic commits.
//!
//! Loads the target workspace once, resolves all locator forms against the
//! initial snapshot, mints missing heading `:ID:` values in memory, validates
//! trigger-state consistency and combined `:BLOCKER:` acyclicity, and replaces
//! each changed file atomically at most once.

mod commit;
mod cycle;
mod plan;
mod resolve;
mod stage;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use serde::Serialize;

pub use commit::{commit_dep_batch, commit_dep_batch_with_writer, BatchCommitReport};
pub use plan::{plan_dep_batch, plan_dep_batch_with_id_gen};

// region Constants & Error Codes

/// Default downstream TODO state triggered when a blocker completes.
pub const DEFAULT_BATCH_TRIGGER_STATE: &str = "NEXT";

/// Error code emitted when `edges` is empty.
pub const ERR_EMPTY_EDGES: &str = "EMPTY_EDGES";

/// Error code emitted when `trigger_state` is empty or contains invalid whitespace.
pub const ERR_INVALID_TRIGGER_STATE: &str = "INVALID_TRIGGER_STATE";

/// Error code emitted when a locator string fails syntax parsing.
pub const ERR_INVALID_LOCATOR: &str = "INVALID_LOCATOR";

/// Error code emitted when a file-scoped locator resolves outside `--workspace`.
pub const ERR_OUTSIDE_WORKSPACE: &str = "OUTSIDE_WORKSPACE";

/// Error code emitted when an endpoint cannot be located in `--workspace`.
pub const ERR_UNRESOLVED_ENDPOINT: &str = "UNRESOLVED_ENDPOINT";

/// Error code emitted when a locator matches more than one heading.
pub const ERR_AMBIGUOUS_ENDPOINT: &str = "AMBIGUOUS_ENDPOINT";

/// Error code emitted when a locator resolves to a level-0 file node instead of a heading.
pub const ERR_FILE_NODE_NOT_ALLOWED: &str = "FILE_NODE_NOT_ALLOWED";

/// Error code emitted when a resolved heading `:ID:` is duplicated in the workspace.
pub const ERR_DUPLICATE_ID: &str = "DUPLICATE_ID";

/// Error code emitted when two edges or an existing `:TRIGGER:` disagree on `trigger_state`.
pub const ERR_TRIGGER_STATE_CONFLICT: &str = "TRIGGER_STATE_CONFLICT";

/// Error code emitted when `blocker` and `blocked` resolve to the same heading.
pub const ERR_SELF_DEPENDENCY: &str = "SELF_DEPENDENCY";

/// Error code emitted when proposed edges introduce a `:BLOCKER:` dependency cycle.
pub const ERR_DEPENDENCY_CYCLE: &str = "DEPENDENCY_CYCLE";

/// Error code emitted when a target file changes on disk between snapshot and commit.
pub const ERR_CONCURRENT_MODIFICATION: &str = "CONCURRENT_MODIFICATION";

/// Error code emitted when atomic replacement of a target file fails.
pub const ERR_WRITE_FAILED: &str = "WRITE_FAILED";

// endregion

// region Public Types

/// Overall outcome status of a batch dependency invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchStatus {
    /// Changes were validated and all modified files were written cleanly.
    Applied,
    /// Batch validated cleanly and required zero file writes.
    Noop,
    /// Dry-run preview validated cleanly with planned file writes.
    Planned,
    /// Validation or pre-write snapshot verification rejected the batch with zero writes.
    Rejected,
    /// File replacement failed midway after writing one or more files.
    Partial,
}

impl BatchStatus {
    /// Returns the bounded lowercase label string used in telemetry and CLI summaries.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::Noop => "noop",
            Self::Planned => "planned",
            Self::Rejected => "rejected",
            Self::Partial => "partial",
        }
    }
}

/// Role of an endpoint within a batch dependency edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EndpointRole {
    /// Upstream prerequisite heading (`edges[i].blocker`).
    Blocker,
    /// Downstream dependent heading (`edges[i].blocked`).
    Blocked,
}

impl EndpointRole {
    /// Returns the JSON field name for this endpoint role.
    pub fn field_name(self) -> &'static str {
        match self {
            Self::Blocker => "blocker",
            Self::Blocked => "blocked",
        }
    }
}

/// Single requested dependency edge in a batch request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchEdgeInput {
    /// Raw locator string for the upstream prerequisite heading.
    pub blocker: String,
    /// Raw locator string for the downstream dependent heading.
    pub blocked: String,
    /// Downstream TODO keyword triggered on completion (defaults to `"NEXT"`).
    pub trigger_state: String,
}

/// Outcome of a single edge within a batch result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchEdgeStatus {
    /// Edge was newly wired (or planned to be wired).
    Added,
    /// Edge was already present on disk or collapsed onto an earlier identical edge.
    AlreadyPresent,
    /// Edge or batch was rejected during validation.
    Rejected,
}

/// Per-edge result emitted in input order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BatchEdgeResult {
    /// Zero-based index into the input `edges` array.
    pub edge_index: usize,
    /// Original blocker locator string from the request.
    pub blocker: String,
    /// Original blocked locator string from the request.
    pub blocked: String,
    /// Effective trigger state applied or checked for this edge.
    pub trigger_state: String,
    /// Resolved or minted `:ID:` for the blocker heading, if resolved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocker_id: Option<String>,
    /// Resolved or minted `:ID:` for the blocked heading, if resolved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked_id: Option<String>,
    /// Edge outcome (`added`, `already_present`, or `rejected`).
    pub status: BatchEdgeStatus,
}

/// Newly minted heading `:ID:` allocation recorded during batch planning.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BatchIdAllocation {
    /// Actionable heading locator relative to the workspace root.
    pub locator: String,
    /// Workspace-relative file path using `/` separators.
    pub file: String,
    /// Original 1-based heading line number in the snapshot.
    pub line: usize,
    /// Newly assigned RFC 9562 UUIDv4 string.
    pub id: String,
    /// Whether the allocated ID is provisional (`--dry-run` preview only).
    pub provisional: bool,
}

/// Structured diagnostic describing a validation, cycle, conflict, or write failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BatchDiagnostic {
    /// Stable machine-readable diagnostic error code.
    pub code: String,
    /// Actionable human-readable diagnostic message.
    pub message: String,
    /// Zero-based edge index when the failure pertains to a specific edge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edge_index: Option<usize>,
    /// Endpoint role (`blocker` or `blocked`) when applicable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint_role: Option<EndpointRole>,
    /// Original locator string from the input edge when applicable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locator: Option<String>,
    /// Workspace root path searched when applicable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// Ordered heading locator chain describing a detected dependency cycle.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cycle_path: Option<Vec<String>>,
}

/// Staged file replacement produced by batch planning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedFileWrite {
    /// Canonical filesystem path to the Org file to replace.
    pub path: PathBuf,
    /// Workspace-relative path formatted with `/` separators.
    pub rel_path: String,
    /// Exact original snapshot content verified before replacement.
    pub initial_content: String,
    /// Validated replacement file content to write atomically.
    pub new_content: String,
}

/// Complete validated (or rejected) in-memory batch plan.
#[derive(Debug, Clone)]
pub struct BatchPlan {
    /// Canonical workspace root boundary used for planning.
    pub workspace_root: PathBuf,
    /// Number of `.org` files scanned in the workspace snapshot.
    pub files_scanned: usize,
    /// Overall plan status (`Planned`, `Noop`, or `Rejected`).
    pub status: BatchStatus,
    /// Per-edge results in input order.
    pub edges: Vec<BatchEdgeResult>,
    /// Heading `:ID:` allocations minted in memory.
    pub id_allocations: Vec<BatchIdAllocation>,
    /// Staged file replacements (empty on `Noop` or `Rejected`).
    pub planned_files: Vec<PlannedFileWrite>,
    /// Validation diagnostics collected during planning.
    pub diagnostics: Vec<BatchDiagnostic>,
}

/// Helper converting an absolute path inside `workspace_root` to a `/`-separated relative string.
pub(crate) fn workspace_rel_path(workspace_root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(workspace_root).unwrap_or(path);
    rel.to_string_lossy().replace('\\', "/")
}

// endregion
