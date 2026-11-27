// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! `org roam gtd clarify`: reuses the state, planning, property, and refile primitives to
//! clarify inbox entries one at a time, from a locator stream, or from a heterogeneous
//! `--input <file|->` batch that is staged in memory and committed atomically.

use std::path::PathBuf;

use clap::{Args, ValueHint};

use org_tools_core::files::write_file_atomic;

use self::input::build_items;
use self::item::{build_search_paths, refresh_final_positions, stage_item_checkpointed, to_result};
use self::model::*;
use self::output::{
    decide_status, emit_input_rejection, emit_output, finalize_rows, rejection_diagnostics,
    render_paths,
};
use self::stage::Stage;
use super::update::invalidate_warm_workspace_caches;
use super::MutationOutputFormat;
use crate::{EXIT_ERROR, EXIT_OK};

#[path = "roam_gtd_clarify/input.rs"]
mod input;
#[path = "roam_gtd_clarify/item.rs"]
mod item;
#[path = "roam_gtd_clarify/model.rs"]
mod model;
#[path = "roam_gtd_clarify/output.rs"]
mod output;
#[path = "roam_gtd_clarify/stage.rs"]
mod stage;

// region CLI Types

/// CLI arguments for `org roam gtd clarify`.
#[derive(Args, Debug, Clone)]
pub(crate) struct RoamGtdClarifyArgs {
    /// Entry locator to clarify (reads locators from piped stdin when omitted and no `--input`).
    #[arg(conflicts_with = "input")]
    pub(crate) locator: Option<String>,
    /// JSON request file path, or `-` to read the batch request from stdin.
    #[arg(
        long,
        value_hint = ValueHint::FilePath,
        conflicts_with_all = ["locator", "state", "scheduled", "deadline", "property", "to", "as_root"]
    )]
    pub(crate) input: Option<String>,
    /// New TODO keyword (for example `NEXT`).
    #[arg(long)]
    pub(crate) state: Option<String>,
    /// `SCHEDULED:` spec (`YYYY-MM-DD`, `<...>`, relative shift, or `clear`).
    #[arg(long)]
    pub(crate) scheduled: Option<String>,
    /// `DEADLINE:` spec (`YYYY-MM-DD`, `<...>`, relative shift, or `clear`).
    #[arg(long)]
    pub(crate) deadline: Option<String>,
    /// Repeatable `KEY=VALUE` property assignment.
    #[arg(long)]
    pub(crate) property: Vec<String>,
    /// Refile destination: locator, `org-roam` node title/alias/ID, or `.org` file path.
    #[arg(long = "to")]
    pub(crate) to: Option<String>,
    /// Refile as a top-level (`*`) heading at the end of the destination file.
    #[arg(long)]
    pub(crate) as_root: bool,
    /// Skip automatic `:agenda:` filetag synchronization on `org-roam` files.
    #[arg(long)]
    pub(crate) no_agenda_sync: bool,
    /// Optional workspace root directory override.
    #[arg(long, value_hint = ValueHint::DirPath)]
    pub(crate) workspace: Option<PathBuf>,
    /// Report planned changes and final locators without writing files.
    #[arg(long)]
    pub(crate) dry_run: bool,
    /// Output format (`human` or `json`).
    #[arg(long, value_enum, default_value = "human")]
    pub(crate) format: MutationOutputFormat,
}

// endregion

// region Batch Commit & Entrypoint

/// Writes every staged change atomically, restoring earlier writes when one fails.
fn commit_changes(stage: &Stage) -> Result<Vec<PathBuf>, String> {
    let changes = stage.changes();
    let mut written: Vec<&stage::StagedChange> = Vec::new();
    for change in &changes {
        if let Err(e) = write_file_atomic(&change.path, &change.content) {
            for done in &written {
                let _ = write_file_atomic(&done.path, &done.original);
            }
            return Err(format!("error writing {}: {e}", change.path.display()));
        }
        written.push(change);
    }
    Ok(changes.into_iter().map(|c| c.path).collect())
}

/// Stages every item in order, rolling failed items back individually.
fn stage_all(stage: &mut Stage, ctx: &RunCtx, items: &[ClarifyItem]) -> Vec<ItemResult> {
    items
        .iter()
        .enumerate()
        .map(|(i, item)| to_result(i, item, stage_item_checkpointed(stage, ctx, item)))
        .collect()
}

/// Commits staged changes when `status` is [`BatchStatus::Applied`], downgrading on write failure.
fn commit_phase(
    stage: &Stage,
    status: &mut BatchStatus,
    diagnostics: &mut Vec<ClarifyDiagnostic>,
) -> Vec<PathBuf> {
    if *status != BatchStatus::Applied {
        return Vec::new();
    }
    match commit_changes(stage) {
        Ok(paths) => paths,
        Err(message) => {
            *status = BatchStatus::Rejected;
            diagnostics.push(ClarifyDiagnostic {
                code: CODE_WRITE_FAILED.to_string(),
                message,
                item_index: None,
            });
            Vec::new()
        }
    }
}

/// Executes `org roam gtd clarify`.
pub(crate) fn run_gtd_clarify(args: RoamGtdClarifyArgs, no_cache: bool) -> i32 {
    let items = match build_items(&args) {
        Ok(items) => items,
        Err(message) => return emit_input_rejection(&args, message),
    };
    let ctx = RunCtx {
        workspace: args.workspace.clone(),
        no_cache,
        agenda_sync: !args.no_agenda_sync,
    };
    let mut stage = Stage::new(build_search_paths(args.workspace.as_deref()));
    let mut rows = stage_all(&mut stage, &ctx, &items);
    let mut diagnostics = rejection_diagnostics(&rows);
    let mut status = decide_status(&rows, args.dry_run);
    refresh_final_positions(&mut stage, &mut rows);
    let planned: Vec<PathBuf> = stage.changes().into_iter().map(|c| c.path).collect();
    let written = commit_phase(&stage, &mut status, &mut diagnostics);
    finalize_rows(&mut rows, status);
    if !written.is_empty() && !no_cache {
        invalidate_warm_workspace_caches(args.workspace.as_deref(), &written);
    }
    let rejected = status == BatchStatus::Rejected;
    let output = ClarifyOutput {
        command: COMMAND_NAME,
        status,
        dry_run: args.dry_run,
        items: rows,
        files_written: render_paths(&written),
        files_planned: render_paths(if rejected { &[] } else { &planned }),
        diagnostics,
    };
    emit_output(&output, args.format);
    if rejected {
        EXIT_ERROR
    } else {
        EXIT_OK
    }
}

// endregion
