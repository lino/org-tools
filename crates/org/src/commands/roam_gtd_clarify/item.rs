// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Per-item staging for `org roam gtd clarify`: edits, refile, and result rows.

use std::path::{Path, PathBuf};

use org_tools_core::config::Config;
use org_tools_core::gtd_roam::{apply_clarify_edits, ClarifyEdits};
use org_tools_core::locator::{locator_for_entry, ResolvedEntry};
use org_tools_core::property::resolve_tag_column;
use org_tools_core::refile::RefileOptions;

use super::model::*;
use super::stage::Stage;

/// Builds ordered locator search roots: workspace, configured roam vaults, then the cwd.
pub(super) fn build_search_paths(workspace: Option<&Path>) -> Vec<PathBuf> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut roots: Vec<PathBuf> = workspace.into_iter().map(Path::to_path_buf).collect();
    if let Ok(cfg) = Config::load_for_dir(workspace.unwrap_or(&cwd)) {
        for (_, vault) in cfg.roam_directories() {
            if vault.exists() && !roots.contains(&vault) {
                roots.push(vault);
            }
        }
    }
    if !roots.contains(&cwd) {
        roots.push(cwd);
    }
    roots
}

/// Applies the state, date, and property edits to the staged source entry.
pub(super) fn stage_edits(
    stage: &mut Stage,
    src: &ResolvedEntry,
    edits: &ClarifyEdits,
) -> Result<Vec<String>, ItemError> {
    if edits.is_empty() {
        return Ok(Vec::new());
    }
    let content = stage
        .read(&src.file)
        .map_err(|m| item_error(CODE_INVALID_EDIT, m))?;
    let edited = apply_clarify_edits(&src.file, &content, src.entry_index, edits)
        .map_err(|m| item_error(CODE_INVALID_EDIT, m))?;
    stage.put(&src.file, edited.content);
    Ok(edited.actions)
}

/// Reports the in-place location of the staged entry after edits.
pub(super) fn processed_in_place(
    stage: &mut Stage,
    src: &ResolvedEntry,
    actions: Vec<String>,
) -> Result<Processed, ItemError> {
    let (_, doc) = stage
        .doc(&src.file)
        .map_err(|m| item_error(CODE_INVALID_EDIT, m))?;
    Ok(Processed {
        actions,
        file: src.file.clone(),
        line: doc.entries[src.entry_index].heading_line,
        final_locator: locator_for_entry(&doc, src.entry_index).to_canonical_string(),
        destination: None,
    })
}

/// Refiles the staged source entry to `item.to` and reports its new location.
pub(super) fn stage_refile(
    stage: &mut Stage,
    ctx: &RunCtx,
    item: &ClarifyItem,
    src: &ResolvedEntry,
    mut actions: Vec<String>,
) -> Result<Processed, ItemError> {
    let to = item.to.as_deref().unwrap_or_default();
    let (dest_file, dest) = stage
        .resolve_destination(
            to,
            item.as_root,
            &src.file,
            ctx.workspace.as_deref(),
            ctx.no_cache,
        )
        .map_err(|m| item_error(CODE_INVALID_DESTINATION, m))?;
    let opts = RefileOptions {
        as_root: item.as_root,
        tag_column: resolve_tag_column(None),
    };
    let outcome = stage
        .refile(
            src,
            &dest_file,
            dest,
            opts,
            ctx.agenda_sync,
            ctx.workspace.as_deref(),
        )
        .map_err(|m| item_error(CODE_REFILE_FAILED, m))?;
    actions.push("refile".to_string());
    Ok(Processed {
        actions,
        destination: Some(dest_file.display().to_string()),
        file: dest_file,
        line: outcome.new_line,
        final_locator: outcome.new_locator,
    })
}

/// Stages one item (edits, then refile) against the in-memory workspace.
pub(super) fn stage_item(
    stage: &mut Stage,
    ctx: &RunCtx,
    item: &ClarifyItem,
) -> Result<Processed, ItemError> {
    if item.edits.is_empty() && item.to.is_none() {
        return Err(item_error(
            CODE_EMPTY_ITEM,
            "item specifies no edits or destination",
        ));
    }
    let src = stage
        .resolve(&item.locator, None)
        .map_err(|m| item_error(CODE_UNRESOLVED_LOCATOR, m))?;
    if src.is_file_node() {
        return Err(item_error(
            CODE_UNRESOLVED_LOCATOR,
            format!("cannot clarify file-level node '{}'", item.locator),
        ));
    }
    let actions = stage_edits(stage, &src, &item.edits)?;
    if item.to.is_some() {
        stage_refile(stage, ctx, item, &src, actions)
    } else {
        processed_in_place(stage, &src, actions)
    }
}

/// Stages one item and rolls the staged buffers back when it fails.
pub(super) fn stage_item_checkpointed(
    stage: &mut Stage,
    ctx: &RunCtx,
    item: &ClarifyItem,
) -> Result<Processed, ItemError> {
    let snapshot = stage.checkpoint();
    let result = stage_item(stage, ctx, item);
    if result.is_err() {
        stage.restore(snapshot);
    }
    result
}

/// Converts a staged item into its result row using the provisional `planned` status.
pub(super) fn to_result(
    index: usize,
    item: &ClarifyItem,
    outcome: Result<Processed, ItemError>,
) -> ItemResult {
    let mut row = ItemResult {
        index,
        locator: item.locator.clone(),
        status: ItemStatus::Planned,
        actions: Vec::new(),
        final_locator: None,
        file: None,
        line: None,
        destination: None,
        error: None,
    };
    match outcome {
        Ok(p) => {
            row.status = if p.actions.is_empty() {
                ItemStatus::Unchanged
            } else {
                ItemStatus::Planned
            };
            row.actions = p.actions;
            row.final_locator = Some(p.final_locator);
            row.file = Some(p.file.display().to_string());
            row.line = Some(p.line);
            row.destination = p.destination;
        }
        Err(e) => {
            row.status = ItemStatus::Rejected;
            row.error = Some(format!("[{}] {}", e.code, e.message));
        }
    }
    row
}

/// Re-resolves each final locator against the finished stage to report post-batch lines.
pub(super) fn refresh_final_positions(stage: &mut Stage, rows: &mut [ItemResult]) {
    for row in rows.iter_mut() {
        let Some(locator) = row.final_locator.clone() else {
            continue;
        };
        if let Ok(res) = stage.resolve(&locator, None) {
            row.file = Some(res.file.display().to_string());
            row.line = Some(res.line);
        }
    }
}
