// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests for batch task creation: alias resolution, staged validation with
//! zero writes on rejection, and idempotent retries by persisted request
//! identity or caller-provided stable `id`.

use std::fs;
use std::path::Path;

use tempfile::TempDir;

use super::*;

/// Org file holding a goal with one existing task.
const GOAL_FILE: &str = "* Goal\n** TODO Existing\n* Later\n";

/// Creates a workspace containing `goals.org` with [`GOAL_FILE`].
fn goal_workspace() -> TempDir {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("goals.org"), GOAL_FILE).unwrap();
    dir
}

/// Builds a task under `destination` with the default keyword and no stable `id`.
fn task(alias: &str, destination: &str) -> BatchTaskInput {
    BatchTaskInput {
        alias: alias.to_string(),
        destination: destination.to_string(),
        title: format!("Task {alias}"),
        keyword: DEFAULT_TASK_KEYWORD.to_string(),
        tags: Vec::new(),
        id: None,
    }
}

/// Builds a default-trigger edge between two endpoint strings.
fn edge(blocker: &str, blocked: &str) -> BatchEdgeInput {
    BatchEdgeInput {
        blocker: blocker.to_string(),
        blocked: blocked.to_string(),
        trigger_state: DEFAULT_BATCH_TRIGGER_STATE.to_string(),
    }
}

/// Builds a request with three tasks under `* Goal` chained to each other and to `Existing`.
fn three_task_request() -> BatchRequestInput {
    let goal = "goals.org::*/Goal";
    BatchRequestInput {
        request_id: None,
        tasks: vec![task("a", goal), task("b", goal), task("c", goal)],
        edges: vec![
            edge("goals.org::*/Goal/Existing", "alias:a"),
            edge("alias:a", "alias:b"),
            edge("alias:b", "alias:c"),
        ],
    }
}

/// Writes every planned file of `plan` to disk like a successful commit.
fn apply(plan: &BatchPlan) {
    for file in &plan.planned_files {
        fs::write(&file.path, &file.new_content).unwrap();
    }
}

/// Reads `goals.org` from `ws`.
fn read_goals(ws: &Path) -> String {
    fs::read_to_string(ws.join("goals.org")).unwrap()
}

/// Verifies three tasks are created under a goal, linked to each other and an existing task.
#[test]
fn creates_three_linked_tasks_under_goal_in_one_plan() {
    let ws = goal_workspace();
    let plan = plan_batch_request(ws.path(), &three_task_request(), false).unwrap();
    assert_eq!(plan.status, BatchStatus::Planned, "{:?}", plan.diagnostics);
    assert_eq!(plan.tasks.len(), 3);
    assert!(plan.request_id.is_some());
    assert_eq!(read_goals(ws.path()), GOAL_FILE, "planning must not write");

    apply(&plan);
    let text = read_goals(ws.path());
    for (task, title) in plan.tasks.iter().zip(["Task a", "Task b", "Task c"]) {
        assert_eq!(task.status, BatchTaskStatus::Created);
        assert!(text.contains(&format!("** TODO {title}")), "{text}");
        assert!(text.contains(&task.id), "{text}");
        assert!(task.locator.ends_with(&format!("*/Goal/{title}")));
    }
    assert!(text.find("Task c").unwrap() < text.find("* Later").unwrap());
    assert_eq!(plan.edges[1].blocker, "alias:a");
    assert_eq!(
        plan.edges[1].blocker_id.as_deref(),
        Some(plan.tasks[0].id.as_str())
    );
    assert_eq!(
        plan.edges[1].blocked_id.as_deref(),
        Some(plan.tasks[1].id.as_str())
    );
}

/// Verifies tasks may target different destinations in one file without index drift.
#[test]
fn creates_tasks_under_nested_and_sibling_destinations() {
    let ws = goal_workspace();
    let request = BatchRequestInput {
        request_id: None,
        tasks: vec![
            task("later", "goals.org::*/Later"),
            task("nested", "goals.org::*/Goal/Existing"),
            task("goal", "goals.org::*/Goal"),
        ],
        edges: vec![edge("alias:nested", "alias:later")],
    };
    let plan = plan_batch_request(ws.path(), &request, false).unwrap();
    assert_eq!(plan.status, BatchStatus::Planned, "{:?}", plan.diagnostics);
    apply(&plan);
    let text = read_goals(ws.path());
    let pos = |needle: &str| text.find(needle).unwrap();
    assert!(text.contains("*** TODO Task nested"));
    assert!(pos("Task nested") < pos("Task goal"));
    assert!(pos("Task goal") < pos("* Later"));
    assert!(pos("* Later") < pos("Task later"));
}

/// Verifies invalid requests report diagnostics and plan zero writes.
#[test]
fn rejects_duplicate_unknown_missing_and_cyclic_requests_with_zero_writes() {
    let ws = goal_workspace();
    let goal = "goals.org::*/Goal";
    let cases: Vec<(BatchRequestInput, &str)> = vec![
        (
            BatchRequestInput {
                tasks: vec![task("a", goal), task("a", goal)],
                ..BatchRequestInput::default()
            },
            ERR_DUPLICATE_ALIAS,
        ),
        (
            BatchRequestInput {
                tasks: vec![task("a", goal)],
                edges: vec![edge("alias:a", "alias:ghost")],
                ..BatchRequestInput::default()
            },
            ERR_UNKNOWN_ALIAS,
        ),
        (
            BatchRequestInput {
                tasks: vec![task("a", goal), task("b", "goals.org::*/Nowhere")],
                ..BatchRequestInput::default()
            },
            ERR_UNRESOLVED_ENDPOINT,
        ),
        (
            BatchRequestInput {
                tasks: vec![task("a", goal), task("b", goal)],
                edges: vec![edge("alias:a", "alias:b"), edge("alias:b", "alias:a")],
                ..BatchRequestInput::default()
            },
            ERR_DEPENDENCY_CYCLE,
        ),
        (
            BatchRequestInput {
                tasks: vec![task("a", goal)],
                edges: vec![
                    edge("goals.org::*/Goal/Existing", "alias:a"),
                    edge("alias:a", "goals.org::*/Goal/Existing"),
                ],
                ..BatchRequestInput::default()
            },
            ERR_DEPENDENCY_CYCLE,
        ),
    ];
    for (request, code) in cases {
        let plan = plan_batch_request(ws.path(), &request, false).unwrap();
        assert_eq!(plan.status, BatchStatus::Rejected, "{code}");
        assert!(plan.planned_files.is_empty(), "{code}");
        assert!(plan.tasks.is_empty(), "{code}");
        assert!(
            plan.diagnostics.iter().any(|d| d.code == code),
            "{code}: {:?}",
            plan.diagnostics
        );
        assert_eq!(read_goals(ws.path()), GOAL_FILE);
    }
}

/// Verifies an exact retry reuses persisted tasks and plans no further writes.
#[test]
fn exact_retry_reuses_tasks_by_persisted_request_identity() {
    let ws = goal_workspace();
    let request = three_task_request();
    let first = plan_batch_request(ws.path(), &request, false).unwrap();
    apply(&first);
    let after_first = read_goals(ws.path());

    let retry = plan_batch_request(ws.path(), &request, false).unwrap();
    assert_eq!(retry.status, BatchStatus::Noop, "{:?}", retry.diagnostics);
    assert!(retry.planned_files.is_empty());
    assert!(retry
        .tasks
        .iter()
        .all(|t| t.status == BatchTaskStatus::Reused));
    let first_ids: Vec<_> = first.tasks.iter().map(|t| t.id.clone()).collect();
    let retry_ids: Vec<_> = retry.tasks.iter().map(|t| t.id.clone()).collect();
    assert_eq!(first_ids, retry_ids);
    assert!(retry
        .edges
        .iter()
        .all(|e| e.status == BatchEdgeStatus::AlreadyPresent));
    assert_eq!(read_goals(ws.path()), after_first);
}

/// Verifies a caller-provided stable `id` makes a retry reuse the task without request props.
#[test]
fn stable_task_id_is_reused_without_duplicates() {
    let ws = goal_workspace();
    let mut stable = task("a", "goals.org::*/Goal");
    stable.id = Some("task-a-stable".to_string());
    let request = BatchRequestInput {
        request_id: None,
        tasks: vec![stable],
        edges: vec![edge("goals.org::*/Goal/Existing", "alias:a")],
    };
    let first = plan_batch_request(ws.path(), &request, false).unwrap();
    assert_eq!(first.tasks[0].id, "task-a-stable");
    apply(&first);
    assert!(!read_goals(ws.path()).contains(PROP_BATCH_REQUEST));

    let changed = BatchRequestInput {
        request_id: Some("another-run".to_string()),
        ..request
    };
    let retry = plan_batch_request(ws.path(), &changed, false).unwrap();
    assert_eq!(retry.status, BatchStatus::Noop, "{:?}", retry.diagnostics);
    assert_eq!(retry.tasks[0].status, BatchTaskStatus::Reused);
    assert_eq!(read_goals(ws.path()).matches("Task a").count(), 1);
}

/// Verifies a caller-provided `request_id` survives content edits on retry.
#[test]
fn caller_request_id_reuses_tasks_even_when_edges_change() {
    let ws = goal_workspace();
    let mut request = three_task_request();
    request.request_id = Some("req-1".to_string());
    apply(&plan_batch_request(ws.path(), &request, false).unwrap());

    request.edges.push(edge("alias:a", "alias:c"));
    let retry = plan_batch_request(ws.path(), &request, false).unwrap();
    assert_eq!(
        retry.status,
        BatchStatus::Planned,
        "{:?}",
        retry.diagnostics
    );
    assert!(retry
        .tasks
        .iter()
        .all(|t| t.status == BatchTaskStatus::Reused));
    apply(&retry);
    assert_eq!(read_goals(ws.path()).matches("TODO Task a").count(), 1);
}

/// Verifies edge-only requests behave exactly as before and ignore the task machinery.
#[test]
fn edge_only_requests_stay_compatible() {
    let ws = goal_workspace();
    let edges = [edge("goals.org::*/Goal/Existing", "goals.org::*/Later")];
    let plan = plan_dep_batch(ws.path(), &edges, false).unwrap();
    assert_eq!(plan.status, BatchStatus::Planned);
    assert!(plan.tasks.is_empty());
    assert!(plan.request_id.is_none());
    let alias_edge = [edge("alias:x", "goals.org::*/Later")];
    let rejected = plan_dep_batch(ws.path(), &alias_edge, false).unwrap();
    assert_eq!(rejected.diagnostics[0].code, ERR_UNKNOWN_ALIAS);
}

/// Verifies `--dry-run` style plans mark created task IDs as provisional and stay deterministic.
#[test]
fn dry_run_marks_created_tasks_provisional() {
    let ws = goal_workspace();
    let plan = plan_batch_request(ws.path(), &three_task_request(), true).unwrap();
    assert!(plan.tasks.iter().all(|t| t.provisional));
    assert!(plan.tasks.iter().all(|t| t.file == "goals.org"));
}
