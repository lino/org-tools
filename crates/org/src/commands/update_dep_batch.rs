// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! `org update dep batch` subcommand handler, task-creating request planning,
//! write-through cache refresh, and bounded-label OTLP metrics telemetry.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use clap::{Args, ValueHint};
use serde::Serialize;

use org_tools_core::cache::WorkspaceCache;
use org_tools_core::edna::batch::{
    commit_dep_batch, plan_batch_request, BatchDiagnostic, BatchEdgeResult, BatchIdAllocation,
    BatchStatus, BatchTaskResult,
};
use org_tools_core::files::canonicalize_clean;

use self::metrics::{export_batch_metrics, BatchMetrics};
use self::request::read_batch_request;
use crate::commands::MutationOutputFormat;
use crate::{EXIT_ERROR, EXIT_OK};

#[path = "update_dep_batch/metrics.rs"]
mod metrics;
#[path = "update_dep_batch/request.rs"]
mod request;

// region Constants & CLI Types

/// Error code emitted when the `--input` JSON payload cannot be read or parsed.
const ERR_INVALID_INPUT: &str = "INVALID_INPUT";

/// CLI arguments for `org update dep batch`.
#[derive(Args)]
pub(crate) struct DepBatchArgs {
    /// Required workspace root directory bounding endpoint lookup and cycle checks.
    #[arg(long, value_hint = ValueHint::DirPath)]
    pub(crate) workspace: PathBuf,

    /// JSON request file path, or `-` to read the request from stdin.
    #[arg(long, value_hint = ValueHint::FilePath)]
    pub(crate) input: String,

    /// Preview validated edges, provisional IDs, and planned files without writing.
    #[arg(long)]
    pub(crate) dry_run: bool,

    /// Output format (`human` or `json`).
    #[arg(long, value_enum, default_value = "human")]
    pub(crate) format: MutationOutputFormat,
}

/// Cache synchronization outcome reported separately from Org file mutations.
#[derive(Debug, Serialize)]
struct BatchCacheStatus {
    /// One of `"synced"`, `"skipped"`, or `"failed"`.
    status: &'static str,
    /// Error detail when cache refresh fails after file writes.
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// Bounded-label telemetry summary included in JSON output and OTLP metrics.
#[derive(Debug, Serialize)]
struct BatchTelemetry {
    /// Wall-clock duration of the batch invocation in microseconds.
    duration_us: u64,
    /// Number of `.org` files scanned in the workspace snapshot.
    files_scanned: usize,
    /// Number of edges in the request.
    edges_count: usize,
    /// Number of new heading `:ID:` values minted.
    ids_minted: usize,
    /// Number of files replaced on disk (or planned in `--dry-run`).
    files_changed: usize,
    /// Bounded outcome label (`applied`, `noop`, `planned`, `rejected`, `partial`).
    outcome: &'static str,
}

/// Top-level JSON output envelope emitted by `org update dep batch --format json`.
#[derive(Debug, Serialize)]
struct BatchCommandOutput {
    /// Canonical subcommand identifier (`"dep-batch"`).
    command: &'static str,
    /// Overall batch status.
    status: BatchStatus,
    /// Whether `--dry-run` was enabled.
    dry_run: bool,
    /// Canonical workspace root path searched.
    workspace: String,
    /// Workspace-relative paths written on disk.
    written_paths: Vec<String>,
    /// Workspace-relative paths planned for replacement.
    planned_paths: Vec<String>,
    /// Workspace-relative paths still pending after a partial write or abort.
    pending_paths: Vec<String>,
    /// Request identity persisted on created tasks (present only with tasks).
    #[serde(skip_serializing_if = "Option::is_none")]
    request_id: Option<String>,
    /// Alias-to-heading results for requested tasks.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tasks: Vec<BatchTaskResult>,
    /// Request-local alias -> `:ID:` mapping of created or reused tasks.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    aliases: BTreeMap<String, String>,
    /// Heading `:ID:` allocations minted in memory.
    id_allocations: Vec<BatchIdAllocation>,
    /// Per-edge results in input order.
    edges: Vec<BatchEdgeResult>,
    /// Validation, cycle, conflict, or write diagnostics.
    diagnostics: Vec<BatchDiagnostic>,
    /// Write-through cache refresh status.
    cache: BatchCacheStatus,
    /// Execution duration and bounded-label counters.
    telemetry: BatchTelemetry,
}

// endregion

// region Input Parsing & Cache Sync

/// Refreshes `WorkspaceCache` via the write-through path after successful Org file writes.
fn refresh_workspace_cache(
    workspace_root: &Path,
    written_paths: &[PathBuf],
    dry_run: bool,
    no_cache: bool,
) -> BatchCacheStatus {
    if dry_run || no_cache || written_paths.is_empty() {
        return BatchCacheStatus {
            status: "skipped",
            error: None,
        };
    }
    let db_path = WorkspaceCache::resolve_db_path(workspace_root);
    if !db_path.exists() {
        return BatchCacheStatus {
            status: "skipped",
            error: None,
        };
    }
    if !db_path.is_file() {
        return BatchCacheStatus {
            status: "failed",
            error: Some(format!(
                "workspace cache path is not a regular file: {}",
                db_path.display()
            )),
        };
    }
    match WorkspaceCache::sync_written_files(workspace_root, written_paths) {
        Ok(true) => BatchCacheStatus {
            status: "synced",
            error: None,
        },
        Ok(false) => BatchCacheStatus {
            status: "skipped",
            error: None,
        },
        Err(err) => BatchCacheStatus {
            status: "failed",
            error: Some(err.to_string()),
        },
    }
}

/// Converts absolute paths under `workspace_root` to `/`-separated relative display strings.
fn to_rel_strings(workspace_root: &Path, paths: &[PathBuf]) -> Vec<String> {
    paths
        .iter()
        .map(|p| {
            p.strip_prefix(workspace_root)
                .unwrap_or(p)
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect()
}

// endregion

// region Telemetry & Output Rendering

/// Exports bounded-label OTLP batch metrics without heading text, file paths, or UUIDs.
fn flush_batch_telemetry(telemetry: &BatchTelemetry) {
    export_batch_metrics(&BatchMetrics {
        outcome: telemetry.outcome,
        duration_secs: telemetry.duration_us as f64 / 1_000_000.0,
        edges: telemetry.edges_count as u64,
        ids_minted: telemetry.ids_minted as u64,
        files_changed: telemetry.files_changed as u64,
    });
}

/// Renders [`BatchCommandOutput`] in JSON or human-readable format.
fn emit_batch_output(output: &BatchCommandOutput, format: MutationOutputFormat) {
    match format {
        MutationOutputFormat::Json => {
            println!(
                "{}",
                serde_json::to_string_pretty(output).unwrap_or_default()
            );
        }
        MutationOutputFormat::Human => {
            emit_human_output(output);
        }
    }
}

/// Prints a concise human-readable summary and diagnostics for a batch run.
fn emit_human_output(output: &BatchCommandOutput) {
    for diag in &output.diagnostics {
        eprintln!("org: [{}] {}", diag.code, diag.message);
    }
    if let Some(ref err) = output.cache.error {
        eprintln!("org: cache refresh failed (files already written): {err}");
    }
    let status = output.status.as_str();
    println!(
        "dep-batch {status}: {} edges, {} tasks, {} IDs minted, {} files written, {} pending",
        output.edges.len(),
        output.tasks.len(),
        output.id_allocations.len(),
        output.written_paths.len(),
        output.pending_paths.len()
    );
}

/// Emits a rejected [`BatchCommandOutput`] for an input or workspace-load failure.
fn emit_early_rejection(args: &DepBatchArgs, started: Instant, code: &str, message: String) -> i32 {
    let ws = canonicalize_clean(&args.workspace).unwrap_or_else(|_| args.workspace.clone());
    let telemetry = BatchTelemetry {
        duration_us: started.elapsed().as_micros() as u64,
        files_scanned: 0,
        edges_count: 0,
        ids_minted: 0,
        files_changed: 0,
        outcome: BatchStatus::Rejected.as_str(),
    };
    flush_batch_telemetry(&telemetry);
    let output = BatchCommandOutput {
        command: "dep-batch",
        status: BatchStatus::Rejected,
        dry_run: args.dry_run,
        workspace: ws.display().to_string(),
        written_paths: Vec::new(),
        planned_paths: Vec::new(),
        pending_paths: Vec::new(),
        request_id: None,
        tasks: Vec::new(),
        aliases: BTreeMap::new(),
        id_allocations: Vec::new(),
        edges: Vec::new(),
        diagnostics: vec![BatchDiagnostic {
            code: code.to_string(),
            message,
            edge_index: None,
            endpoint_role: None,
            locator: None,
            workspace: Some(ws.display().to_string()),
            cycle_path: None,
        }],
        cache: BatchCacheStatus {
            status: "skipped",
            error: None,
        },
        telemetry,
    };
    emit_batch_output(&output, args.format);
    EXIT_ERROR
}

// endregion

// region Command Entrypoint

/// Executes `org update dep batch`.
pub(crate) fn run_dep_batch(args: DepBatchArgs, no_cache: bool) -> i32 {
    let started = Instant::now();
    let request = match read_batch_request(&args.input) {
        Ok(e) => e,
        Err(msg) => return emit_early_rejection(&args, started, ERR_INVALID_INPUT, msg),
    };
    let plan = match plan_batch_request(&args.workspace, &request, args.dry_run) {
        Ok(p) => p,
        Err(msg) => return emit_early_rejection(&args, started, ERR_INVALID_INPUT, msg),
    };

    let planned_paths: Vec<String> = plan
        .planned_files
        .iter()
        .map(|f| f.rel_path.clone())
        .collect();
    let (status, written_abs, pending_abs, diagnostics) =
        if args.dry_run || plan.status == BatchStatus::Rejected {
            (
                plan.status,
                Vec::new(),
                Vec::new(),
                plan.diagnostics.clone(),
            )
        } else {
            let report = commit_dep_batch(&plan);
            (
                report.status,
                report.written_paths,
                report.pending_paths,
                report.diagnostics,
            )
        };

    let cache = refresh_workspace_cache(&plan.workspace_root, &written_abs, args.dry_run, no_cache);
    let written_paths = to_rel_strings(&plan.workspace_root, &written_abs);
    let pending_paths = to_rel_strings(&plan.workspace_root, &pending_abs);
    let files_changed = if args.dry_run {
        planned_paths.len()
    } else {
        written_paths.len()
    };
    let telemetry = BatchTelemetry {
        duration_us: started.elapsed().as_micros() as u64,
        files_scanned: plan.files_scanned,
        edges_count: request.edges.len(),
        ids_minted: plan.id_allocations.len(),
        files_changed,
        outcome: status.as_str(),
    };
    flush_batch_telemetry(&telemetry);

    let output = BatchCommandOutput {
        command: "dep-batch",
        status,
        dry_run: args.dry_run,
        workspace: plan.workspace_root.display().to_string(),
        written_paths,
        planned_paths,
        pending_paths,
        request_id: plan.request_id,
        aliases: plan
            .tasks
            .iter()
            .map(|t| (t.alias.clone(), t.id.clone()))
            .collect(),
        tasks: plan.tasks,
        id_allocations: plan.id_allocations,
        edges: plan.edges,
        diagnostics,
        cache,
        telemetry,
    };
    emit_batch_output(&output, args.format);

    match status {
        BatchStatus::Applied | BatchStatus::Noop | BatchStatus::Planned => EXIT_OK,
        BatchStatus::Rejected | BatchStatus::Partial => EXIT_ERROR,
    }
}

// endregion
