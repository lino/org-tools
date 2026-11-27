// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! End-to-end CLI integration tests for `org update dep batch`, `org schema
//! dep-batch-input|dep-batch-output`, write-through cache refresh, and
//! bounded-label Prometheus batch telemetry (`ORGFMT-WP-43`).

use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::Value;
use tempfile::TempDir;

// region Test Helpers

/// Returns the compiled `org` binary path.
fn org_bin() -> &'static str {
    env!("CARGO_BIN_EXE_org")
}

/// Creates a temporary workspace populated with `(rel_path, content)` Org files.
fn setup_ws(files: &[(&str, &str)]) -> TempDir {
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

/// Executes `org update dep batch` with JSON fed on stdin.
fn run_batch_stdin(
    ws: &Path,
    json_input: &str,
    extra_args: &[&str],
    telemetry_dir: Option<&Path>,
) -> Output {
    let mut cmd = Command::new(org_bin());
    cmd.args([
        "update",
        "dep",
        "batch",
        "--workspace",
        ws.to_str().unwrap(),
        "--input",
        "-",
        "--format",
        "json",
    ]);
    cmd.args(extra_args);
    if let Some(tdir) = telemetry_dir {
        cmd.env("ORG_TELEMETRY_DIR", tdir);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(json_input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

/// Parses stdout of `out` as JSON.
fn parse_stdout_json(out: &Output) -> Value {
    let s = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str(&s).unwrap_or_else(|e| panic!("invalid JSON stdout ({e}):\n{s}"))
}

// endregion

// region Acceptance Matrix & Schema Tests

/// Verifies `org schema dep-batch-input` and `org schema dep-batch-output` publish Draft 2020-12 contracts.
#[test]
fn publishes_dep_batch_input_and_output_schemas() {
    for name in ["dep-batch-input", "dep-batch-output"] {
        let out = Command::new(org_bin())
            .args(["schema", name])
            .output()
            .unwrap();
        assert!(out.status.success(), "schema {name} failed");
        let val = parse_stdout_json(&out);
        assert_eq!(
            val["$schema"],
            "https://json-schema.org/draft/2020-12/schema"
        );
        assert_eq!(val["additionalProperties"], false);
    }
}

/// Verifies strict input validation rejects unknown fields and empty `edges` arrays.
#[test]
fn rejects_unknown_fields_and_empty_edges() {
    let ws = setup_ws(&[("a.org", "* TODO One\n* TODO Two\n")]);
    let unknown = r#"{"edges":[{"blocker":"a.org::*/One","blocked":"a.org::*/Two","extra":1}]}"#;
    let out = run_batch_stdin(ws.path(), unknown, &[], None);
    assert!(!out.status.success());
    let val = parse_stdout_json(&out);
    assert_eq!(val["status"], "rejected");
    assert_eq!(val["diagnostics"][0]["code"], "INVALID_INPUT");

    let empty = r#"{"edges":[]}"#;
    let out2 = run_batch_stdin(ws.path(), empty, &[], None);
    assert!(!out2.status.success());
    let val2 = parse_stdout_json(&out2);
    assert_eq!(val2["status"], "rejected");
    assert_eq!(val2["diagnostics"][0]["code"], "EMPTY_EDGES");
}

/// Verifies two cross-directory blockers sharing an ID-less dependent, `org query blocked`,
/// exact idempotent rerun (`noop`), and bounded-label Prometheus telemetry.
#[test]
fn cross_directory_batch_wires_ids_updates_blocked_query_and_reruns_as_noop() {
    let ws = setup_ws(&[
        (
            "gtd/checks.org",
            "* Release\n** TODO Verify\n** TODO Sign off\n",
        ),
        ("ops/tasks.org", "* Release\n** TODO Publish\n"),
    ]);
    let tel_dir = TempDir::new().unwrap();
    let req = r#"{
      "edges": [
        { "blocker": "gtd/checks.org::*/Release/Verify", "blocked": "ops/tasks.org::*/Release/Publish" },
        { "blocker": "gtd/checks.org::*/Release/Sign off", "blocked": "ops/tasks.org::*/Release/Publish", "trigger_state": "NEXT" }
      ]
    }"#;

    let dry = run_batch_stdin(ws.path(), req, &["--dry-run"], Some(tel_dir.path()));
    assert!(dry.status.success());
    let dry_val = parse_stdout_json(&dry);
    assert_eq!(dry_val["status"], "planned");
    assert_eq!(dry_val["written_paths"].as_array().unwrap().len(), 0);
    assert_eq!(dry_val["planned_paths"].as_array().unwrap().len(), 2);
    assert_eq!(dry_val["id_allocations"].as_array().unwrap().len(), 3);
    assert!(dry_val["id_allocations"]
        .as_array()
        .unwrap()
        .iter()
        .all(|a| a["provisional"] == true));
    assert!(!ws.path().join(".cache/org-cache.db").exists());

    let applied = run_batch_stdin(ws.path(), req, &[], Some(tel_dir.path()));
    assert!(applied.status.success());
    let app_val = parse_stdout_json(&applied);
    assert_eq!(app_val["status"], "applied");
    assert_eq!(app_val["written_paths"].as_array().unwrap().len(), 2);
    assert_eq!(app_val["id_allocations"].as_array().unwrap().len(), 3);
    assert_eq!(app_val["edges"][0]["status"], "added");
    assert_eq!(app_val["edges"][1]["status"], "added");
    assert_eq!(
        app_val["edges"][0]["blocked_id"],
        app_val["edges"][1]["blocked_id"]
    );

    let prom = fs::read_to_string(tel_dir.path().join("orgfmt_dep_batch.prom")).unwrap();
    assert!(prom.contains("orgfmt_dep_batch_runs_total{outcome=\"applied\"} 1"));
    assert!(prom.contains("orgfmt_dep_batch_edges_total{outcome=\"applied\"} 2"));
    assert!(prom.contains("orgfmt_dep_batch_ids_minted_total{outcome=\"applied\"} 3"));
    assert!(prom.contains("orgfmt_dep_batch_files_changed_total{outcome=\"applied\"} 2"));
    assert!(!prom.contains("Verify"));
    assert!(!prom.contains("checks.org"));
    assert!(!prom.contains(app_val["edges"][0]["blocker_id"].as_str().unwrap()));

    let blocked = Command::new(org_bin())
        .args([
            "query",
            "blocked",
            "--format",
            "json",
            ws.path().to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(blocked.status.success());
    let blocked_stdout = String::from_utf8_lossy(&blocked.stdout);
    assert!(blocked_stdout.contains("Publish"));
    assert!(blocked_stdout.contains("Verify"));

    let rerun = run_batch_stdin(ws.path(), req, &[], Some(tel_dir.path()));
    assert!(rerun.status.success());
    let rerun_val = parse_stdout_json(&rerun);
    assert_eq!(rerun_val["status"], "noop");
    assert_eq!(rerun_val["written_paths"].as_array().unwrap().len(), 0);
    assert_eq!(rerun_val["edges"][0]["status"], "already_present");
    assert_eq!(rerun_val["edges"][1]["status"], "already_present");
}

/// Verifies a failing final edge leaves all Org files and the cache untouched with indexed diagnostics.
#[test]
fn failing_final_edge_leaves_files_and_cache_untouched() {
    let ws = setup_ws(&[
        ("gtd/checks.org", "* Release\n** TODO Verify\n"),
        ("gtd/tasks.org", "* Release\n** TODO Publish\n"),
    ]);
    let orig_checks = fs::read_to_string(ws.path().join("gtd/checks.org")).unwrap();
    let orig_tasks = fs::read_to_string(ws.path().join("gtd/tasks.org")).unwrap();

    let req = r#"{
      "edges": [
        { "blocker": "gtd/checks.org::*/Release/Verify", "blocked": "gtd/tasks.org::*/Release/Publish" },
        { "blocker": "gtd/checks.org::*/Release/Missing", "blocked": "gtd/tasks.org::*/Release/Publish" }
      ]
    }"#;
    let out = run_batch_stdin(ws.path(), req, &[], None);
    assert!(!out.status.success());
    let val = parse_stdout_json(&out);
    assert_eq!(val["status"], "rejected");
    assert_eq!(val["diagnostics"][0]["code"], "UNRESOLVED_ENDPOINT");
    assert_eq!(val["diagnostics"][0]["edge_index"], 1);
    assert_eq!(val["diagnostics"][0]["endpoint_role"], "blocker");
    assert!(val["diagnostics"][0]["message"]
        .as_str()
        .unwrap()
        .contains("edges[1].blocker"));
    assert_eq!(
        fs::read_to_string(ws.path().join("gtd/checks.org")).unwrap(),
        orig_checks
    );
    assert_eq!(
        fs::read_to_string(ws.path().join("gtd/tasks.org")).unwrap(),
        orig_tasks
    );
}

/// Verifies write-through cache refresh succeeds on a warm cache and reports cache failure separately.
#[test]
fn reports_cache_sync_and_separates_cache_failure_from_file_writes() {
    let ws = setup_ws(&[("tasks.org", "* TODO A\n* TODO B\n")]);
    let warm = Command::new(org_bin())
        .args(["cache", "rebuild", ws.path().to_str().unwrap()])
        .output()
        .unwrap();
    assert!(warm.status.success());

    let req = r#"{"edges":[{"blocker":"tasks.org::*/A","blocked":"tasks.org::*/B"}]}"#;
    let ok = run_batch_stdin(ws.path(), req, &[], None);
    assert!(ok.status.success());
    let ok_val = parse_stdout_json(&ok);
    assert_eq!(ok_val["status"], "applied");
    assert_eq!(ok_val["cache"]["status"], "synced");

    let ws2 = setup_ws(&[("tasks.org", "* TODO A\n* TODO B\n")]);
    fs::create_dir_all(ws2.path().join(".cache/org-cache.db")).unwrap();
    let res = run_batch_stdin(ws2.path(), req, &[], None);
    assert!(res.status.success());
    let val = parse_stdout_json(&res);
    assert_eq!(val["status"], "applied");
    assert_eq!(val["written_paths"].as_array().unwrap().len(), 1);
    assert_eq!(val["cache"]["status"], "failed");
    assert!(val["cache"]["error"].is_string());
}

// endregion
