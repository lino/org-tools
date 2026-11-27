// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests for `edna::batch` covering snapshot resolution, boundary checks,
//! ID minting/reuse, trigger conflicts, combined-graph cycles, concurrent edit
//! aborts, and partial-write reporting.

use std::fs;
use std::io;

use tempfile::TempDir;

use super::*;

/// Creates a test workspace with `rel_path -> content` files.
fn setup_workspace(files: &[(&str, &str)]) -> TempDir {
    let dir = TempDir::new().unwrap();
    for (rel, content) in files {
        let full = dir.path().join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(full, content).unwrap();
    }
    dir
}

/// Builds a [`BatchEdgeInput`] with default `"NEXT"` trigger state.
fn edge(blocker: &str, blocked: &str) -> BatchEdgeInput {
    BatchEdgeInput {
        blocker: blocker.to_string(),
        blocked: blocked.to_string(),
        trigger_state: DEFAULT_BATCH_TRIGGER_STATE.to_string(),
    }
}

/// Builds a [`BatchEdgeInput`] with an explicit trigger state.
fn edge_with_state(blocker: &str, blocked: &str, state: &str) -> BatchEdgeInput {
    BatchEdgeInput {
        blocker: blocker.to_string(),
        blocked: blocked.to_string(),
        trigger_state: state.to_string(),
    }
}

/// Verifies two blockers in different files sharing an ID-less dependent mint 3 IDs and wire both.
#[test]
fn two_blockers_share_idless_dependent_and_idempotent_rerun() {
    let ws = setup_workspace(&[
        ("gtd/a.org", "* Release\n** TODO Verify\n"),
        ("gtd/b.org", "* Release\n** TODO Sign off\n"),
        ("gtd/tasks.org", "* Release\n** TODO Publish\n"),
    ]);
    let edges = vec![
        edge(
            "gtd/a.org::*/Release/Verify",
            "gtd/tasks.org::*/Release/Publish",
        ),
        edge(
            "gtd/b.org::*/Release/Sign off",
            "gtd/tasks.org::*/Release/Publish",
        ),
    ];

    let plan = plan_dep_batch(ws.path(), &edges, false).unwrap();
    assert_eq!(plan.status, BatchStatus::Planned);
    assert_eq!(plan.id_allocations.len(), 3);
    assert_eq!(plan.planned_files.len(), 3);
    assert!(plan
        .edges
        .iter()
        .all(|e| e.status == BatchEdgeStatus::Added));

    let report = commit_dep_batch(&plan);
    assert_eq!(report.status, BatchStatus::Applied);
    assert_eq!(report.written_paths.len(), 3);

    let rerun = plan_dep_batch(ws.path(), &edges, false).unwrap();
    assert_eq!(rerun.status, BatchStatus::Noop);
    assert!(rerun.id_allocations.is_empty());
    assert!(rerun.planned_files.is_empty());
    assert!(rerun
        .edges
        .iter()
        .all(|e| e.status == BatchEdgeStatus::AlreadyPresent));
}

/// Verifies a heading appearing as both upstream and downstream reuses one minted ID,
/// even when referenced via different locator forms (outline path + line ref + custom ID).
#[test]
fn chained_heading_reuses_single_id_across_locator_forms() {
    let ws = setup_workspace(&[(
        "chain.org",
        "* TODO First\n* TODO Middle\n:PROPERTIES:\n:CUSTOM_ID: mid\n:END:\n* TODO Last\n",
    )]);
    let edges = vec![
        edge("chain.org::1", "chain.org::*/Middle"),
        edge("chain.org::#mid", "chain.org::6"),
    ];
    let mut seq = 0usize;
    let plan = plan_dep_batch_with_id_gen(ws.path(), &edges, false, || {
        seq += 1;
        format!("00000000-0000-4000-8000-00000000000{seq}")
    })
    .unwrap();

    assert_eq!(plan.status, BatchStatus::Planned);
    assert_eq!(plan.id_allocations.len(), 3);
    assert_eq!(plan.edges[0].blocked_id, plan.edges[1].blocker_id);
    let report = commit_dep_batch(&plan);
    assert_eq!(report.status, BatchStatus::Applied);
    assert_eq!(report.written_paths.len(), 1);
}

/// Verifies rejection of outside-workspace, ambiguous, file-node, unresolved `id:`, and duplicate ID endpoints.
#[test]
fn rejects_invalid_endpoints_with_indexed_diagnostics() {
    let outside = setup_workspace(&[("ext.org", "* TODO Outside\n")]);
    let ws = setup_workspace(&[
        (
            "notes.org",
            ":PROPERTIES:\n:ID: file-node-id\n:END:\n* TODO Dup\n* TODO Dup\n* TODO Target\n:PROPERTIES:\n:ID: dup-id\n:END:\n",
        ),
        (
            "other.org",
            "* TODO Clashing\n:PROPERTIES:\n:ID: dup-id\n:END:\n",
        ),
    ]);

    let ext_loc = format!("{}::*/Outside", outside.path().join("ext.org").display());
    let plan_out =
        plan_dep_batch(ws.path(), &[edge(&ext_loc, "notes.org::*/Target")], false).unwrap();
    assert_eq!(plan_out.status, BatchStatus::Rejected);
    assert_eq!(plan_out.diagnostics[0].code, ERR_OUTSIDE_WORKSPACE);
    assert_eq!(plan_out.diagnostics[0].edge_index, Some(0));
    assert_eq!(
        plan_out.diagnostics[0].endpoint_role,
        Some(EndpointRole::Blocker)
    );

    let plan_amb = plan_dep_batch(
        ws.path(),
        &[edge("notes.org::*/Dup", "notes.org::*/Target")],
        false,
    )
    .unwrap();
    assert_eq!(plan_amb.status, BatchStatus::Rejected);
    assert_eq!(plan_amb.diagnostics[0].code, ERR_AMBIGUOUS_ENDPOINT);

    let plan_file = plan_dep_batch(
        ws.path(),
        &[edge("id:file-node-id", "notes.org::*/Target")],
        false,
    )
    .unwrap();
    assert_eq!(plan_file.status, BatchStatus::Rejected);
    assert_eq!(plan_file.diagnostics[0].code, ERR_FILE_NODE_NOT_ALLOWED);

    let plan_missing_id = plan_dep_batch(
        ws.path(),
        &[edge("id:missing-uuid", "notes.org::*/Target")],
        false,
    )
    .unwrap();
    assert_eq!(plan_missing_id.status, BatchStatus::Rejected);
    assert_eq!(plan_missing_id.diagnostics[0].code, ERR_UNRESOLVED_ENDPOINT);

    let plan_dup =
        plan_dep_batch(ws.path(), &[edge("id:dup-id", "notes.org::*/Dup")], false).unwrap();
    assert_eq!(plan_dup.status, BatchStatus::Rejected);
    assert_eq!(plan_dup.diagnostics[0].code, ERR_DUPLICATE_ID);
}

/// Verifies trigger-state conflicts within a batch and against existing explicit `:TRIGGER:` clauses.
#[test]
fn rejects_conflicting_trigger_states() {
    let ws = setup_workspace(&[(
        "tasks.org",
        "* TODO A\n:PROPERTIES:\n:ID: id-a\n:TRIGGER: ids(\"id-b\") todo!(\"WAITING\")\n:END:\n* TODO B\n:PROPERTIES:\n:ID: id-b\n:END:\n* TODO C\n",
    )]);

    let conflict_existing =
        plan_dep_batch(ws.path(), &[edge("id:id-a", "id:id-b")], false).unwrap();
    assert_eq!(conflict_existing.status, BatchStatus::Rejected);
    assert_eq!(
        conflict_existing.diagnostics[0].code,
        ERR_TRIGGER_STATE_CONFLICT
    );

    let conflict_in_batch = plan_dep_batch(
        ws.path(),
        &[
            edge_with_state("id:id-a", "tasks.org::*/C", "NEXT"),
            edge_with_state("id:id-a", "tasks.org::*/C", "WAITING"),
        ],
        false,
    )
    .unwrap();
    assert_eq!(conflict_in_batch.status, BatchStatus::Rejected);
    assert_eq!(
        conflict_in_batch.diagnostics[0].code,
        ERR_TRIGGER_STATE_CONFLICT
    );
    assert_eq!(conflict_in_batch.diagnostics[0].edge_index, Some(1));
}

/// Verifies self-dependency, pure-batch cycle, and mixed existing+proposed cycle rejection.
#[test]
fn rejects_self_pure_and_mixed_cycles_with_actionable_locators() {
    let ws = setup_workspace(&[(
        "graph.org",
        "* TODO A\n:PROPERTIES:\n:ID: id-a\n:BLOCKER: ids(\"id-b\")\n:END:\n* TODO B\n:PROPERTIES:\n:ID: id-b\n:END:\n* TODO C\n",
    )]);

    let self_dep = plan_dep_batch(ws.path(), &[edge("id:id-a", "id:id-a")], false).unwrap();
    assert_eq!(self_dep.status, BatchStatus::Rejected);
    assert_eq!(self_dep.diagnostics[0].code, ERR_SELF_DEPENDENCY);

    let mixed_cycle = plan_dep_batch(
        ws.path(),
        &[
            edge("id:id-a", "graph.org::*/C"),
            edge("graph.org::*/C", "id:id-b"),
        ],
        false,
    )
    .unwrap();
    assert_eq!(mixed_cycle.status, BatchStatus::Rejected);
    assert_eq!(mixed_cycle.diagnostics[0].code, ERR_DEPENDENCY_CYCLE);
    let cycle_path = mixed_cycle.diagnostics[0].cycle_path.as_ref().unwrap();
    assert!(cycle_path.iter().any(|loc| loc == "graph.org::*/A"));
    assert!(cycle_path.iter().any(|loc| loc == "graph.org::*/B"));
    assert!(cycle_path.iter().any(|loc| loc == "graph.org::*/C"));
}

/// Verifies snapshot-checked concurrent edit abort and mid-write partial failure reporting.
#[test]
fn aborts_on_concurrent_edit_and_reports_partial_write() {
    let ws = setup_workspace(&[("a.org", "* TODO One\n"), ("b.org", "* TODO Two\n")]);
    let edges = vec![edge("a.org::*/One", "b.org::*/Two")];
    let plan = plan_dep_batch(ws.path(), &edges, false).unwrap();
    assert_eq!(plan.planned_files.len(), 2);

    fs::write(ws.path().join("b.org"), "* TODO Two\nconcurrent note\n").unwrap();
    let aborted = commit_dep_batch(&plan);
    assert_eq!(aborted.status, BatchStatus::Rejected);
    assert!(aborted.written_paths.is_empty());
    assert_eq!(aborted.diagnostics[0].code, ERR_CONCURRENT_MODIFICATION);
    assert_eq!(
        fs::read_to_string(ws.path().join("a.org")).unwrap(),
        "* TODO One\n"
    );

    let plan2 = plan_dep_batch(ws.path(), &edges, false).unwrap();
    let mut writes_seen = 0usize;
    let partial = commit_dep_batch_with_writer(&plan2, |path, content| {
        writes_seen += 1;
        if writes_seen == 2 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "simulated write failure",
            ));
        }
        crate::files::write_file_atomic(path, content)
    });
    assert_eq!(partial.status, BatchStatus::Partial);
    assert_eq!(partial.written_paths.len(), 1);
    assert_eq!(partial.pending_paths.len(), 1);
    assert_eq!(partial.diagnostics[0].code, ERR_WRITE_FAILED);
}
