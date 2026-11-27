// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Constants, strict JSON request types, and result envelopes for `org roam gtd clarify`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use org_tools_core::gtd_roam::ClarifyEdits;

// region Constants

/// Diagnostic code for unreadable or malformed batch input.
pub(super) const CODE_INVALID_INPUT: &str = "INVALID_INPUT";
/// Diagnostic code for an item that requests no edit and no destination.
pub(super) const CODE_EMPTY_ITEM: &str = "EMPTY_ITEM";
/// Diagnostic code for a source locator that does not resolve to a heading.
pub(super) const CODE_UNRESOLVED_LOCATOR: &str = "UNRESOLVED_LOCATOR";
/// Diagnostic code for an invalid state, date, or property edit.
pub(super) const CODE_INVALID_EDIT: &str = "INVALID_EDIT";
/// Diagnostic code for a destination that cannot be resolved.
pub(super) const CODE_INVALID_DESTINATION: &str = "INVALID_DESTINATION";
/// Diagnostic code for a refile that the Org tree rules reject.
pub(super) const CODE_REFILE_FAILED: &str = "REFILE_FAILED";
/// Diagnostic code for a failed atomic write (all earlier writes are rolled back).
pub(super) const CODE_WRITE_FAILED: &str = "WRITE_FAILED";
/// Canonical command identifier emitted in JSON output.
pub(super) const COMMAND_NAME: &str = "gtd-clarify";
/// Standard input marker accepted by `--input`.
pub(super) const STDIN_MARKER: &str = "-";

// endregion

// region Request Types

/// Strict JSON request root for `--input`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ClarifyRequestJson {
    /// Nonempty ordered list of per-item edits.
    pub(super) items: Vec<ClarifyItemJson>,
}

/// Strict JSON item within [`ClarifyRequestJson::items`].
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ClarifyItemJson {
    /// Source entry locator.
    pub(super) locator: String,
    /// Optional new TODO keyword.
    pub(super) state: Option<String>,
    /// Optional `SCHEDULED:` spec.
    pub(super) scheduled: Option<String>,
    /// Optional `DEADLINE:` spec.
    pub(super) deadline: Option<String>,
    /// Optional property assignments applied in key order.
    #[serde(default)]
    pub(super) properties: BTreeMap<String, String>,
    /// Optional refile destination.
    pub(super) to: Option<String>,
    /// Refile as a top-level heading.
    #[serde(default)]
    pub(super) as_root: bool,
}

/// Normalized clarification request for one source entry.
#[derive(Debug, Clone)]
pub(super) struct ClarifyItem {
    /// Source entry locator exactly as supplied.
    pub(super) locator: String,
    /// State, date, and property edits.
    pub(super) edits: ClarifyEdits,
    /// Optional refile destination.
    pub(super) to: Option<String>,
    /// Refile as a top-level heading.
    pub(super) as_root: bool,
}

// endregion

// region Output Types

/// Per-item outcome label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum ItemStatus {
    /// Changes were written to disk.
    Applied,
    /// Changes are planned (`--dry-run`).
    Planned,
    /// The item produced no change.
    Unchanged,
    /// The item failed validation.
    Rejected,
    /// The item was valid but not applied because another item failed.
    Skipped,
}

/// Overall batch outcome label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum BatchStatus {
    /// All items were written.
    Applied,
    /// All items were planned only (`--dry-run`).
    Planned,
    /// No item changed anything.
    Noop,
    /// At least one item failed; nothing was written.
    Rejected,
}

/// Machine-readable diagnostic attached to a rejected batch.
#[derive(Debug, Clone, Serialize)]
pub(super) struct ClarifyDiagnostic {
    /// Stable upper-case diagnostic code.
    pub(super) code: String,
    /// Human-readable explanation.
    pub(super) message: String,
    /// Zero-based index of the offending item, when item-specific.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) item_index: Option<usize>,
}

/// Per-item result in input order.
#[derive(Debug, Clone, Serialize)]
pub(super) struct ItemResult {
    /// Zero-based position in the request.
    pub(super) index: usize,
    /// Source locator as supplied.
    pub(super) locator: String,
    /// Outcome label.
    pub(super) status: ItemStatus,
    /// Edits that changed the entry (`state:NEXT`, `scheduled`, `property:KEY`, `refile`).
    pub(super) actions: Vec<String>,
    /// Stable locator of the entry after the whole batch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) final_locator: Option<String>,
    /// File holding the entry after the batch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) file: Option<String>,
    /// One-based heading line after the batch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) line: Option<usize>,
    /// Refile destination file, when refiled.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) destination: Option<String>,
    /// Failure message for rejected items.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) error: Option<String>,
}

/// Top-level JSON envelope emitted by `org roam gtd clarify --format json`.
#[derive(Debug, Serialize)]
pub(super) struct ClarifyOutput {
    /// Canonical command identifier (`"gtd-clarify"`).
    pub(super) command: &'static str,
    /// Overall batch status.
    pub(super) status: BatchStatus,
    /// Whether `--dry-run` was enabled.
    pub(super) dry_run: bool,
    /// Per-item results in input order.
    pub(super) items: Vec<ItemResult>,
    /// Files written to disk.
    pub(super) files_written: Vec<String>,
    /// Files that would be (or were) replaced.
    pub(super) files_planned: Vec<String>,
    /// Validation and write diagnostics.
    pub(super) diagnostics: Vec<ClarifyDiagnostic>,
}

/// Categorized failure for one item.
pub(super) struct ItemError {
    /// Stable diagnostic code.
    pub(super) code: &'static str,
    /// Human-readable message.
    pub(super) message: String,
}

/// Successfully staged item before batch-level status decisions.
pub(super) struct Processed {
    /// Labels of applied edits.
    pub(super) actions: Vec<String>,
    /// Final file.
    pub(super) file: PathBuf,
    /// Final heading line.
    pub(super) line: usize,
    /// Final stable locator.
    pub(super) final_locator: String,
    /// Destination file when refiled.
    pub(super) destination: Option<String>,
}

/// Immutable run context shared by all items.
pub(super) struct RunCtx {
    /// Optional workspace override.
    pub(super) workspace: Option<PathBuf>,
    /// Bypass the SQLite index for roam destination lookups.
    pub(super) no_cache: bool,
    /// Whether `:agenda:` filetags are synchronized after refiles.
    pub(super) agenda_sync: bool,
}

// endregion

// region Item Errors

/// Creates an [`ItemError`] with `code` and `message`.
pub(super) fn item_error(code: &'static str, message: impl Into<String>) -> ItemError {
    ItemError {
        code,
        message: message.into(),
    }
}

// endregion
