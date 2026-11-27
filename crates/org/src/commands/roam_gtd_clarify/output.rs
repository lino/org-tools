// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Output rendering and batch status decisions for `org roam gtd clarify`.

use std::path::PathBuf;

use super::model::*;
use super::RoamGtdClarifyArgs;
use crate::commands::MutationOutputFormat;
use crate::EXIT_ERROR;

/// Renders `output` as JSON or a concise human summary.
pub(super) fn emit_output(output: &ClarifyOutput, format: MutationOutputFormat) {
    if matches!(format, MutationOutputFormat::Json) {
        println!(
            "{}",
            serde_json::to_string_pretty(output).unwrap_or_default()
        );
        return;
    }
    for diag in &output.diagnostics {
        eprintln!("org: [{}] {}", diag.code, diag.message);
    }
    for row in &output.items {
        let target = row.final_locator.as_deref().unwrap_or(&row.locator);
        println!(
            "[{}] {:?} {target} ({})",
            row.index,
            row.status,
            row.actions.join(", ")
        );
    }
    println!(
        "{COMMAND_NAME} {:?}: {} items, {} files written, {} planned",
        output.status,
        output.items.len(),
        output.files_written.len(),
        output.files_planned.len()
    );
}

/// Emits a rejected envelope for input-level failures.
pub(super) fn emit_input_rejection(args: &RoamGtdClarifyArgs, message: String) -> i32 {
    let output = ClarifyOutput {
        command: COMMAND_NAME,
        status: BatchStatus::Rejected,
        dry_run: args.dry_run,
        items: Vec::new(),
        files_written: Vec::new(),
        files_planned: Vec::new(),
        diagnostics: vec![ClarifyDiagnostic {
            code: CODE_INVALID_INPUT.to_string(),
            message,
            item_index: None,
        }],
    };
    emit_output(&output, args.format);
    EXIT_ERROR
}

/// Collects one diagnostic per rejected item.
pub(super) fn rejection_diagnostics(rows: &[ItemResult]) -> Vec<ClarifyDiagnostic> {
    rows.iter()
        .filter(|r| r.status == ItemStatus::Rejected)
        .map(|r| {
            let raw = r.error.clone().unwrap_or_default();
            let (code, message) = raw
                .strip_prefix('[')
                .and_then(|s| s.split_once("] "))
                .map_or((CODE_INVALID_INPUT, raw.as_str()), |(c, m)| (c, m));
            ClarifyDiagnostic {
                code: code.to_string(),
                message: message.to_string(),
                item_index: Some(r.index),
            }
        })
        .collect()
}

/// Renders absolute paths as display strings.
pub(super) fn render_paths(paths: &[PathBuf]) -> Vec<String> {
    paths.iter().map(|p| p.display().to_string()).collect()
}

/// Derives the batch status from the staged item rows.
pub(super) fn decide_status(rows: &[ItemResult], dry_run: bool) -> BatchStatus {
    if rows.iter().any(|r| r.status == ItemStatus::Rejected) {
        BatchStatus::Rejected
    } else if rows.iter().all(|r| r.status == ItemStatus::Unchanged) {
        BatchStatus::Noop
    } else if dry_run {
        BatchStatus::Planned
    } else {
        BatchStatus::Applied
    }
}

/// Maps provisional `planned` rows to their final status once the batch outcome is known.
pub(super) fn finalize_rows(rows: &mut [ItemResult], status: BatchStatus) {
    for row in rows.iter_mut() {
        row.status = match (row.status, status) {
            (ItemStatus::Planned, BatchStatus::Applied) => ItemStatus::Applied,
            (ItemStatus::Planned | ItemStatus::Unchanged, BatchStatus::Rejected) => {
                ItemStatus::Skipped
            }
            (other, _) => other,
        };
    }
}
