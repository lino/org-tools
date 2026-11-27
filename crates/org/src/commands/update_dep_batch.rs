// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! `org update dep batch` subcommand handler, strict JSON request parser,
//! write-through cache refresh, and bounded-label Prometheus telemetry.

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use clap::{Args, ValueHint};
use serde::{Deserialize, Serialize};

use org_tools_core::cache::WorkspaceCache;
use org_tools_core::edna::batch::{
    commit_dep_batch, plan_dep_batch, BatchDiagnostic, BatchEdgeInput, BatchEdgeResult,
    BatchIdAllocation, BatchStatus, DEFAULT_BATCH_TRIGGER_STATE,
};
use org_tools_core::files::canonicalize_clean;

use crate::commands::MutationOutputFormat;
use crate::{EXIT_ERROR, EXIT_OK};

// region Constants & CLI Types

/// Environment variable overriding the Prometheus textfile output directory for batch telemetry.
const ENV_TELEMETRY_DIR: &str = "ORG_TELEMETRY_DIR";

/// Prometheus textfile name emitted for batch dependency runs.
const BATCH_PROM_FILENAME: &str = "orgfmt_dep_batch.prom";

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

/// Strict JSON request root payload for `org update dep batch`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchRequestJson {
    /// Nonempty list of dependency edges to validate and wire.
    edges: Vec<BatchEdgeJson>,
}

/// Strict JSON edge object within [`BatchRequestJson::edges`].
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchEdgeJson {
    /// Heading locator for the upstream prerequisite.
    blocker: String,
    /// Heading locator for the downstream dependent.
    blocked: String,
    /// Optional downstream TODO state triggered on completion (defaults to `"NEXT"`).
    #[serde(default = "default_trigger_state")]
    trigger_state: String,
}

/// Returns the default trigger state (`"NEXT"`) for deserialized batch edges.
fn default_trigger_state() -> String {
    DEFAULT_BATCH_TRIGGER_STATE.to_string()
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

/// Bounded-label telemetry summary included in JSON output and Prometheus exposition.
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

/// Reads and strictly parses the JSON request from `--input <file|->`.
fn read_batch_request(input: &str) -> Result<Vec<BatchEdgeInput>, String> {
    let raw = if input == "-" {
        let mut buf = String::new();
        std::io::stdin()
            .lock()
            .read_to_string(&mut buf)
            .map_err(|e| format!("unable to read stdin: {e}"))?;
        buf
    } else {
        fs::read_to_string(input)
            .map_err(|e| format!("unable to read input file '{input}': {e}"))?
    };

    let parsed: BatchRequestJson =
        serde_json::from_str(&raw).map_err(|e| format!("invalid batch JSON input: {e}"))?;
    Ok(parsed
        .edges
        .into_iter()
        .map(|e| BatchEdgeInput {
            blocker: e.blocker,
            blocked: e.blocked,
            trigger_state: e.trigger_state,
        })
        .collect())
}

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

/// Flushes bounded-label Prometheus batch metrics without heading text, file paths, or UUIDs.
fn flush_batch_telemetry(workspace_root: &Path, dry_run: bool, telemetry: &BatchTelemetry) {
    let dir = match std::env::var_os(ENV_TELEMETRY_DIR) {
        Some(custom) => PathBuf::from(custom),
        None if !dry_run && telemetry.outcome == BatchStatus::Applied.as_str() => {
            workspace_root.join(".cache").join("telemetry")
        }
        None => return,
    };
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let dur_secs = telemetry.duration_us as f64 / 1_000_000.0;
    let outcome = telemetry.outcome;
    let body = format!(
        "# HELP orgfmt_dep_batch_runs_total Total batch dependency runs by bounded outcome.\n\
         # TYPE orgfmt_dep_batch_runs_total counter\n\
         orgfmt_dep_batch_runs_total{{outcome=\"{outcome}\"}} 1\n\
         # HELP orgfmt_dep_batch_duration_seconds Batch dependency execution duration in seconds.\n\
         # TYPE orgfmt_dep_batch_duration_seconds gauge\n\
         orgfmt_dep_batch_duration_seconds{{outcome=\"{outcome}\"}} {dur_secs:.6}\n\
         # HELP orgfmt_dep_batch_edges_total Edges processed in the batch dependency run.\n\
         # TYPE orgfmt_dep_batch_edges_total gauge\n\
         orgfmt_dep_batch_edges_total{{outcome=\"{outcome}\"}} {}\n\
         # HELP orgfmt_dep_batch_ids_minted_total Heading IDs minted in the batch dependency run.\n\
         # TYPE orgfmt_dep_batch_ids_minted_total gauge\n\
         orgfmt_dep_batch_ids_minted_total{{outcome=\"{outcome}\"}} {}\n\
         # HELP orgfmt_dep_batch_files_changed_total Org files changed in the batch dependency run.\n\
         # TYPE orgfmt_dep_batch_files_changed_total gauge\n\
         orgfmt_dep_batch_files_changed_total{{outcome=\"{outcome}\"}} {}\n",
        telemetry.edges_count, telemetry.ids_minted, telemetry.files_changed
    );
    let _ = fs::write(dir.join(BATCH_PROM_FILENAME), body);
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
        "dep-batch {status}: {} edges, {} IDs minted, {} files written, {} pending",
        output.edges.len(),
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
    flush_batch_telemetry(&ws, args.dry_run, &telemetry);
    let output = BatchCommandOutput {
        command: "dep-batch",
        status: BatchStatus::Rejected,
        dry_run: args.dry_run,
        workspace: ws.display().to_string(),
        written_paths: Vec::new(),
        planned_paths: Vec::new(),
        pending_paths: Vec::new(),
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
    let edges = match read_batch_request(&args.input) {
        Ok(e) => e,
        Err(msg) => return emit_early_rejection(&args, started, ERR_INVALID_INPUT, msg),
    };
    let plan = match plan_dep_batch(&args.workspace, &edges, args.dry_run) {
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
        edges_count: edges.len(),
        ids_minted: plan.id_allocations.len(),
        files_changed,
        outcome: status.as_str(),
    };
    flush_batch_telemetry(&plan.workspace_root, args.dry_run, &telemetry);

    let output = BatchCommandOutput {
        command: "dep-batch",
        status,
        dry_run: args.dry_run,
        workspace: plan.workspace_root.display().to_string(),
        written_paths,
        planned_paths,
        pending_paths,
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
