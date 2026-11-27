// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Task creation and request-local alias resolution for `org update dep batch`.
//!
//! Requested tasks are validated against the initial snapshot, inserted as the
//! last child of their destination heading in memory, and re-indexed into a new
//! snapshot so the edge pipeline sees created headings (and their `:ID:`
//! values) exactly like existing ones. Created headings persist the request
//! identity and alias, which lets an exact retry find and reuse them.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::document::OrgDocument;
use crate::entry::{add_entry, NewEntryOpts};
use crate::property::{finalize_added_todo, resolve_tag_column, FinalizeTodoOptions};
use crate::source::SourceFile;

use super::resolve::{
    index_document_ids, EndpointCtx, EndpointKey, SnapshotFile, WorkspaceSnapshot,
};
use super::{
    workspace_rel_path, BatchDiagnostic, BatchEdgeInput, BatchPlan, BatchRequestInput,
    BatchTaskInput, BatchTaskResult, BatchTaskStatus, EndpointRole, ALIAS_REF_PREFIX,
    ERR_DUPLICATE_ALIAS, ERR_DUPLICATE_ID, ERR_DUPLICATE_TASK_ID, ERR_INVALID_TASK,
    ERR_TASK_ID_CONFLICT, ERR_UNKNOWN_ALIAS, PROP_BATCH_ALIAS, PROP_BATCH_REQUEST,
};

// region Types

/// Outcome of staging requested tasks into a derived snapshot.
pub(crate) struct PreparedTasks {
    /// Snapshot including created headings, or `None` when no tasks were requested.
    pub(crate) snapshot: Option<WorkspaceSnapshot>,
    /// Alias-to-heading results in task input order.
    pub(crate) results: Vec<BatchTaskResult>,
    /// Alias -> `:ID:` mapping used to rewrite edge endpoints.
    pub(crate) alias_ids: HashMap<String, String>,
}

/// Validated destination and identity for one requested task.
struct TaskSlot {
    /// Resolved destination heading the task is created under.
    destination: EndpointKey,
    /// Existing `:ID:` when an earlier run (or the stable `id`) already has the heading.
    existing: Option<String>,
}

// endregion

// region Task Preparation

/// Validates requested tasks and edge aliases, then stages created headings.
///
/// Returns every diagnostic found (and nothing is staged) when the request is invalid.
pub(crate) fn prepare_tasks<F>(
    snapshot: &WorkspaceSnapshot,
    request: &BatchRequestInput,
    dry_run: bool,
    mint_id: &mut F,
) -> Result<PreparedTasks, Vec<BatchDiagnostic>>
where
    F: FnMut() -> String,
{
    let mut diagnostics = validate_task_shapes(request);
    diagnostics.extend(check_alias_refs(&request.edges, &request.tasks));
    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }
    if request.tasks.is_empty() {
        return Ok(PreparedTasks {
            snapshot: None,
            results: Vec::new(),
            alias_ids: HashMap::new(),
        });
    }
    let request_id = request.effective_request_id();
    let slots = resolve_task_slots(snapshot, &request.tasks, &request_id, &mut diagnostics);
    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }
    let ids = assign_task_ids(&request.tasks, &slots, mint_id);
    let contents = stage_created_tasks(snapshot, request, &slots, &ids, &request_id)
        .map_err(|msg| vec![task_diag(ERR_INVALID_TASK, msg)])?;
    let staged = snapshot.with_staged_contents(contents);
    let results = build_task_results(&staged, &request.tasks, &slots, &ids, dry_run)?;
    let alias_ids = request
        .tasks
        .iter()
        .zip(&ids)
        .map(|(task, id)| (task.alias.clone(), id.clone()))
        .collect();
    Ok(PreparedTasks {
        snapshot: Some(staged),
        results,
        alias_ids,
    })
}

/// Picks the `:ID:` of every task: the existing heading's, the stable `id`, or a minted one.
fn assign_task_ids<F>(tasks: &[BatchTaskInput], slots: &[TaskSlot], mint_id: &mut F) -> Vec<String>
where
    F: FnMut() -> String,
{
    tasks
        .iter()
        .zip(slots)
        .map(|(task, slot)| match &slot.existing {
            Some(existing) => existing.clone(),
            None => task.id.clone().unwrap_or_else(&mut *mint_id),
        })
        .collect()
}

/// Resolves destinations and existing headings for every task, collecting diagnostics.
fn resolve_task_slots(
    snapshot: &WorkspaceSnapshot,
    tasks: &[BatchTaskInput],
    request_id: &str,
    diagnostics: &mut Vec<BatchDiagnostic>,
) -> Vec<TaskSlot> {
    let mut slots = Vec::with_capacity(tasks.len());
    for (idx, task) in tasks.iter().enumerate() {
        let ctx = EndpointCtx::task_destination(idx, &task.destination);
        let destination = match snapshot.resolve_endpoint(&ctx) {
            Ok(key) => key,
            Err(diag) => {
                diagnostics.push(*diag);
                continue;
            }
        };
        match find_existing_task(snapshot, idx, task, request_id) {
            Ok(existing) => slots.push(TaskSlot {
                destination,
                existing,
            }),
            Err(diag) => diagnostics.push(*diag),
        }
    }
    slots
}

/// Finds the heading an earlier run created for `task` by stable `id` or persisted identity.
fn find_existing_task(
    snapshot: &WorkspaceSnapshot,
    idx: usize,
    task: &BatchTaskInput,
    request_id: &str,
) -> Result<Option<String>, Box<BatchDiagnostic>> {
    let Some(stable) = task.id.as_deref() else {
        return Ok(find_persisted_task(snapshot, request_id, &task.alias));
    };
    let matches = snapshot
        .id_index
        .get(&stable.to_lowercase())
        .map_or(&[][..], Vec::as_slice);
    match matches {
        [] => Ok(None),
        [(_, Some(_))] => Ok(Some(stable.to_string())),
        [(_, None)] => Err(Box::new(task_diag(
            ERR_TASK_ID_CONFLICT,
            format!("tasks[{idx}].id '{stable}' belongs to a file-level node, not a heading"),
        ))),
        many => Err(Box::new(task_diag(
            ERR_DUPLICATE_ID,
            format!(
                "tasks[{idx}].id '{stable}' matches {} headings in the workspace",
                many.len()
            ),
        ))),
    }
}

/// Scans the snapshot for a heading persisted by `request_id` under `alias`.
fn find_persisted_task(
    snapshot: &WorkspaceSnapshot,
    request_id: &str,
    alias: &str,
) -> Option<String> {
    snapshot.files.values().find_map(|file| {
        (0..file.doc.entries.len()).find_map(|idx| {
            let doc = &file.doc;
            let same_request =
                doc.property(idx, PROP_BATCH_REQUEST).map(str::trim) == Some(request_id);
            let same_alias = doc.property(idx, PROP_BATCH_ALIAS).map(str::trim) == Some(alias);
            if !(same_request && same_alias) {
                return None;
            }
            doc.property(idx, "ID")
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_string)
        })
    })
}

// endregion

// region Staging & Results

/// Inserts every not-yet-existing task into per-file working content.
///
/// Parents are processed from the highest heading index down so an insertion
/// never shifts the index of a destination that is still waiting.
fn stage_created_tasks(
    snapshot: &WorkspaceSnapshot,
    request: &BatchRequestInput,
    slots: &[TaskSlot],
    ids: &[String],
    request_id: &str,
) -> Result<BTreeMap<PathBuf, String>, String> {
    let mut contents: BTreeMap<PathBuf, String> = snapshot
        .files
        .iter()
        .map(|(path, file)| (path.clone(), file.content.clone()))
        .collect();
    let mut order: Vec<usize> = (0..slots.len())
        .filter(|&i| slots[i].existing.is_none())
        .collect();
    order.sort_by(|&a, &b| slots[b].destination.cmp(&slots[a].destination));
    for idx in order {
        let task = &request.tasks[idx];
        let dest = &slots[idx].destination;
        let mut properties = vec![("ID".to_string(), ids[idx].clone())];
        if task.id.is_none() {
            properties.push((PROP_BATCH_REQUEST.to_string(), request_id.to_string()));
            properties.push((PROP_BATCH_ALIAS.to_string(), task.alias.clone()));
        }
        let current = contents
            .get(&dest.file)
            .ok_or_else(|| format!("missing staged file {}", dest.file.display()))?;
        let updated = insert_task(current, &dest.file, dest.entry_idx, task, properties)?;
        contents.insert(dest.file.clone(), updated);
    }
    Ok(contents)
}

/// Inserts `task` as the last child of heading `parent_idx` and writes its drawer.
fn insert_task(
    content: &str,
    path: &Path,
    parent_idx: usize,
    task: &BatchTaskInput,
    properties: Vec<(String, String)>,
) -> Result<String, String> {
    let source = SourceFile::new(path, content.to_string());
    let doc = OrgDocument::from_source(&source);
    let parent = doc
        .entries
        .get(parent_idx)
        .ok_or_else(|| format!("destination heading {parent_idx} missing in staged file"))?;
    let opts = NewEntryOpts {
        title: task.title.trim().to_string(),
        level: parent.level + 1,
        keyword: Some(task.keyword.clone()),
        priority: None,
        tags: task.tags.clone(),
        scheduled: None,
        deadline: None,
    };
    let added = add_entry(&source, &doc, Some(parent_idx), &opts);
    let finalized = finalize_added_todo(
        false,
        &added.content,
        path,
        Some(parent_idx),
        &FinalizeTodoOptions {
            properties,
            body: None,
            tag_column: resolve_tag_column(None),
        },
    )?;
    Ok(finalized.content)
}

/// Looks up every task heading in the staged snapshot and reports its location.
fn build_task_results(
    staged: &WorkspaceSnapshot,
    tasks: &[BatchTaskInput],
    slots: &[TaskSlot],
    ids: &[String],
    dry_run: bool,
) -> Result<Vec<BatchTaskResult>, Vec<BatchDiagnostic>> {
    let mut results = Vec::with_capacity(tasks.len());
    for (idx, task) in tasks.iter().enumerate() {
        let key = match staged
            .id_index
            .get(&ids[idx].to_lowercase())
            .map(Vec::as_slice)
        {
            Some([(file, Some(entry_idx))]) => EndpointKey {
                file: file.clone(),
                entry_idx: *entry_idx,
            },
            _ => {
                let msg = format!(
                    "tasks[{idx}] heading '{}' not found after staging",
                    ids[idx]
                );
                return Err(vec![task_diag(ERR_INVALID_TASK, msg)]);
            }
        };
        let reused = slots[idx].existing.is_some();
        results.push(BatchTaskResult {
            task_index: idx,
            alias: task.alias.clone(),
            id: ids[idx].clone(),
            locator: staged.actionable_locator(&key),
            file: workspace_rel_path(&staged.root, &key.file),
            line: staged.original_line(&key),
            status: if reused {
                BatchTaskStatus::Reused
            } else {
                BatchTaskStatus::Created
            },
            provisional: dry_run && !reused,
        });
    }
    Ok(results)
}

impl WorkspaceSnapshot {
    /// Derives a snapshot whose working content is `contents`, keeping disk origins.
    pub(crate) fn with_staged_contents(&self, contents: BTreeMap<PathBuf, String>) -> Self {
        let mut files = BTreeMap::new();
        let mut id_index = HashMap::new();
        for (path, content) in contents {
            let origin = self
                .files
                .get(&path)
                .map_or_else(|| content.clone(), |f| f.origin.clone());
            let doc = OrgDocument::from_source(&SourceFile::new(path.clone(), content.clone()));
            index_document_ids(&path, &doc, &mut id_index);
            files.insert(
                path,
                SnapshotFile {
                    origin,
                    content,
                    doc,
                },
            );
        }
        Self {
            root: self.root.clone(),
            files,
            id_index,
        }
    }
}

// endregion

// region Alias Handling

/// Returns the alias name when `raw` is an `alias:<name>` endpoint reference.
fn alias_of(raw: &str) -> Option<&str> {
    raw.trim().strip_prefix(ALIAS_REF_PREFIX).map(str::trim)
}

/// Rewrites alias endpoints to `id:<uuid>` locators for the edge pipeline.
pub(crate) fn rewrite_alias_refs(
    edges: &[BatchEdgeInput],
    alias_ids: &HashMap<String, String>,
) -> Vec<BatchEdgeInput> {
    let rewrite = |raw: &str| match alias_of(raw).and_then(|name| alias_ids.get(name)) {
        Some(id) => format!("id:{id}"),
        None => raw.to_string(),
    };
    edges
        .iter()
        .map(|edge| BatchEdgeInput {
            blocker: rewrite(&edge.blocker),
            blocked: rewrite(&edge.blocked),
            trigger_state: edge.trigger_state.clone(),
        })
        .collect()
}

/// Restores the caller's original endpoint strings in edge results and diagnostics.
pub(crate) fn restore_raw_locators(
    plan: &mut BatchPlan,
    original: &[BatchEdgeInput],
    rewritten: &[BatchEdgeInput],
) {
    for result in &mut plan.edges {
        if let Some(raw) = original.get(result.edge_index) {
            result.blocker = raw.blocker.clone();
            result.blocked = raw.blocked.clone();
        }
    }
    for diag in &mut plan.diagnostics {
        let (Some(idx), Some(locator)) = (diag.edge_index, diag.locator.as_deref()) else {
            continue;
        };
        let (Some(raw), Some(rew)) = (original.get(idx), rewritten.get(idx)) else {
            continue;
        };
        if locator == rew.blocker {
            diag.locator = Some(raw.blocker.clone());
        } else if locator == rew.blocked {
            diag.locator = Some(raw.blocked.clone());
        }
    }
}

/// Rejects edge endpoints that reference an alias no task declares.
fn check_alias_refs(edges: &[BatchEdgeInput], tasks: &[BatchTaskInput]) -> Vec<BatchDiagnostic> {
    let declared: HashSet<&str> = tasks.iter().map(|t| t.alias.as_str()).collect();
    let mut diagnostics = Vec::new();
    for (idx, edge) in edges.iter().enumerate() {
        for (role, raw) in [
            (EndpointRole::Blocker, &edge.blocker),
            (EndpointRole::Blocked, &edge.blocked),
        ] {
            let Some(name) = alias_of(raw) else { continue };
            if declared.contains(name) {
                continue;
            }
            diagnostics.push(BatchDiagnostic {
                code: ERR_UNKNOWN_ALIAS.to_string(),
                message: format!(
                    "edges[{idx}].{} references unknown alias '{name}'",
                    role.field_name()
                ),
                edge_index: Some(idx),
                endpoint_role: Some(role),
                locator: Some(raw.clone()),
                workspace: None,
                cycle_path: None,
            });
        }
    }
    diagnostics
}

// endregion

// region Shape Validation

/// Builds a task-level diagnostic carrying only a code and message.
fn task_diag(code: &str, message: String) -> BatchDiagnostic {
    BatchDiagnostic {
        code: code.to_string(),
        message,
        edge_index: None,
        endpoint_role: None,
        locator: None,
        workspace: None,
        cycle_path: None,
    }
}

/// Returns whether `raw` is a non-empty token without whitespace or control characters.
fn is_plain_token(raw: &str) -> bool {
    !raw.is_empty() && !raw.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Returns whether `alias` uses only letters, digits, `.`, `_`, and `-`.
fn is_valid_alias(alias: &str) -> bool {
    !alias.is_empty()
        && alias
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// Describes the first shape problem of `task`, if any.
fn task_shape_problem(task: &BatchTaskInput) -> Option<&'static str> {
    if !is_valid_alias(&task.alias) {
        return Some("alias must use only letters, digits, '.', '_' and '-'");
    }
    if task.title.trim().is_empty() || task.title.chars().any(char::is_control) {
        return Some("title must be a non-empty single line");
    }
    if !is_plain_token(&task.keyword) {
        return Some("keyword must be a single non-empty token");
    }
    if task
        .tags
        .iter()
        .any(|t| !is_plain_token(t) || t.contains(':'))
    {
        return Some("tags must be non-empty tokens without ':' or whitespace");
    }
    match task.id.as_deref() {
        Some(id) if !is_plain_token(id) => Some("id must be a single non-empty token"),
        _ => None,
    }
}

/// Validates alias syntax, uniqueness, and per-task fields before any resolution.
fn validate_task_shapes(request: &BatchRequestInput) -> Vec<BatchDiagnostic> {
    let mut diagnostics = Vec::new();
    if let Some(id) = request.request_id.as_deref() {
        if !is_plain_token(id.trim()) {
            let msg = "request_id must be a single non-empty token".to_string();
            diagnostics.push(task_diag(ERR_INVALID_TASK, msg));
        }
    }
    let mut aliases: HashSet<&str> = HashSet::new();
    let mut stable_ids: HashSet<String> = HashSet::new();
    for (idx, task) in request.tasks.iter().enumerate() {
        if let Some(problem) = task_shape_problem(task) {
            let msg = format!("tasks[{idx}] {problem}");
            diagnostics.push(task_diag(ERR_INVALID_TASK, msg));
        } else if !aliases.insert(task.alias.as_str()) {
            let msg = format!(
                "tasks[{idx}].alias '{}' is declared more than once",
                task.alias
            );
            diagnostics.push(task_diag(ERR_DUPLICATE_ALIAS, msg));
        }
        let Some(id) = task.id.as_deref() else {
            continue;
        };
        if !stable_ids.insert(id.to_lowercase()) {
            let msg = format!("tasks[{idx}].id '{id}' is claimed by more than one task");
            diagnostics.push(task_diag(ERR_DUPLICATE_TASK_ID, msg));
        }
    }
    diagnostics
}

// endregion
