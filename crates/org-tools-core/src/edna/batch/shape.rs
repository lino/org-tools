// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Shape validation of requested tasks for `org update dep batch`: alias
//! syntax and uniqueness, titles, keywords, tags, and stable IDs.

use std::collections::HashSet;

use super::{
    BatchDiagnostic, BatchRequestInput, BatchTaskInput, ERR_DUPLICATE_ALIAS, ERR_DUPLICATE_TASK_ID,
    ERR_INVALID_TASK,
};

/// Builds a task-level diagnostic carrying only a code and message.
pub(crate) fn task_diag(code: &str, message: String) -> BatchDiagnostic {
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
pub(crate) fn validate_task_shapes(request: &BatchRequestInput) -> Vec<BatchDiagnostic> {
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
