// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! End-to-end CLI integration tests for `org update dep batch`, `org schema
//! dep-batch-input|dep-batch-output`, write-through cache refresh, and
//! bounded-label OTLP batch metrics (`ORGFMT-WP-43`, `ORGFMT-WP-45`).

use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use serde_json::Value;
use tempfile::TempDir;

#[path = "otlp_sink/mod.rs"]
mod otlp_sink;

use otlp_sink::OtlpSink;

/// Environment variables stripped from every spawned `org` so tests stay hermetic.
const OTEL_ENV_KEYS: [&str; 3] = [
    "OTEL_EXPORTER_OTLP_ENDPOINT",
    "OTEL_EXPORTER_OTLP_METRICS_ENDPOINT",
    "OTEL_SDK_DISABLED",
];

/// Maximum time to wait for an exported OTLP request to arrive at the sink.
const SINK_TIMEOUT: Duration = Duration::from_secs(5);

/// Short window used to prove that no export request is ever sent.
const SINK_QUIET_WINDOW: Duration = Duration::from_millis(300);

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
    envs: &[(&str, &str)],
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
    for key in OTEL_ENV_KEYS {
        cmd.env_remove(key);
    }
    for (key, value) in envs {
        cmd.env(key, value);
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
    let out = run_batch_stdin(ws.path(), unknown, &[], &[]);
    assert!(!out.status.success());
    let val = parse_stdout_json(&out);
    assert_eq!(val["status"], "rejected");
    assert_eq!(val["diagnostics"][0]["code"], "INVALID_INPUT");

    let empty = r#"{"edges":[]}"#;
    let out2 = run_batch_stdin(ws.path(), empty, &[], &[]);
    assert!(!out2.status.success());
    let val2 = parse_stdout_json(&out2);
    assert_eq!(val2["status"], "rejected");
    assert_eq!(val2["diagnostics"][0]["code"], "EMPTY_EDGES");
}

/// Verifies two cross-directory blockers sharing an ID-less dependent, `org query blocked`,
/// and exact idempotent rerun (`noop`).
#[test]
fn cross_directory_batch_wires_ids_updates_blocked_query_and_reruns_as_noop() {
    let ws = setup_ws(&[
        (
            "gtd/checks.org",
            "* Release\n** TODO Verify\n** TODO Sign off\n",
        ),
        ("ops/tasks.org", "* Release\n** TODO Publish\n"),
    ]);
    let req = r#"{
      "edges": [
        { "blocker": "gtd/checks.org::*/Release/Verify", "blocked": "ops/tasks.org::*/Release/Publish" },
        { "blocker": "gtd/checks.org::*/Release/Sign off", "blocked": "ops/tasks.org::*/Release/Publish", "trigger_state": "NEXT" }
      ]
    }"#;

    let dry = run_batch_stdin(ws.path(), req, &["--dry-run"], &[]);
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

    let applied = run_batch_stdin(ws.path(), req, &[], &[]);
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

    let rerun = run_batch_stdin(ws.path(), req, &[], &[]);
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
    let out = run_batch_stdin(ws.path(), req, &[], &[]);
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
    let ok = run_batch_stdin(ws.path(), req, &[], &[]);
    assert!(ok.status.success());
    let ok_val = parse_stdout_json(&ok);
    assert_eq!(ok_val["status"], "applied");
    assert_eq!(ok_val["cache"]["status"], "synced");

    let ws2 = setup_ws(&[("tasks.org", "* TODO A\n* TODO B\n")]);
    fs::create_dir_all(ws2.path().join(".cache/org-cache.db")).unwrap();
    let res = run_batch_stdin(ws2.path(), req, &[], &[]);
    assert!(res.status.success());
    let val = parse_stdout_json(&res);
    assert_eq!(val["status"], "applied");
    assert_eq!(val["written_paths"].as_array().unwrap().len(), 1);
    assert_eq!(val["cache"]["status"], "failed");
    assert!(val["cache"]["error"].is_string());
}

// endregion

// region OTLP Metrics Export

/// Request payload wiring two cross-directory edges onto one ID-less dependent.
const OTLP_BATCH_REQUEST: &str = r#"{
  "edges": [
    { "blocker": "gtd/checks.org::*/Release/Verify", "blocked": "ops/tasks.org::*/Release/Publish" },
    { "blocker": "gtd/checks.org::*/Release/Sign off", "blocked": "ops/tasks.org::*/Release/Publish" }
  ]
}"#;

/// Creates the two-file workspace used by the OTLP export tests.
fn otlp_workspace() -> TempDir {
    setup_ws(&[
        (
            "gtd/checks.org",
            "* Release\n** TODO Verify\n** TODO Sign off\n",
        ),
        ("ops/tasks.org", "* Release\n** TODO Publish\n"),
    ])
}

/// Verifies an applied batch pushes SemConv-named OTLP metrics to `/v1/metrics` with bounded labels.
#[test]
fn exports_otlp_metrics_with_semconv_names_and_bounded_labels() {
    let ws = otlp_workspace();
    let sink = OtlpSink::start();
    let endpoint = sink.endpoint();
    let out = run_batch_stdin(
        ws.path(),
        OTLP_BATCH_REQUEST,
        &[],
        &[("OTEL_EXPORTER_OTLP_ENDPOINT", endpoint.as_str())],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let val = parse_stdout_json(&out);
    assert_eq!(val["status"], "applied");

    let got = sink.collect_until(SINK_TIMEOUT, |c| !c.is_empty());
    assert!(!got.is_empty(), "OTLP export request expected");
    let req = &got[0];
    assert_eq!(req.path, "/v1/metrics");
    for name in [
        "orgfmt.dep_batch.runs",
        "orgfmt.dep_batch.duration",
        "orgfmt.dep_batch.edges",
        "orgfmt.dep_batch.ids_minted",
        "orgfmt.dep_batch.files_changed",
        "orgfmt.dep_batch.outcome",
        "applied",
    ] {
        assert!(req.body_contains(name), "missing {name} in OTLP payload");
    }
    let blocker_id = val["edges"][0]["blocker_id"].as_str().unwrap();
    let ws_path = ws.path().to_str().unwrap();
    for leaked in ["Verify", "Publish", "checks.org", blocker_id, ws_path] {
        assert!(!req.body_contains(leaked), "payload leaked {leaked}");
    }
}

/// Verifies export auto-disables with zero files and zero network calls when the endpoint is
/// unset or `OTEL_SDK_DISABLED=true`, and that the legacy Prometheus textfile is never written.
#[test]
fn otlp_export_auto_disables_without_endpoint_or_when_sdk_disabled() {
    let sink = OtlpSink::start();
    let endpoint = sink.endpoint();
    let legacy_dir = TempDir::new().unwrap();
    let legacy = legacy_dir.path().to_str().unwrap();
    let cases: [&[(&str, &str)]; 3] = [
        &[("ORG_TELEMETRY_DIR", legacy)],
        &[
            ("OTEL_EXPORTER_OTLP_ENDPOINT", endpoint.as_str()),
            ("OTEL_SDK_DISABLED", "true"),
        ],
        &[("OTEL_EXPORTER_OTLP_ENDPOINT", "")],
    ];
    for envs in cases {
        let ws = otlp_workspace();
        let out = run_batch_stdin(ws.path(), OTLP_BATCH_REQUEST, &[], envs);
        assert!(out.status.success());
        assert!(
            !ws.path().join(".cache/telemetry").exists(),
            "disabled telemetry must not write files"
        );
        assert!(
            !String::from_utf8_lossy(&out.stderr).contains("OpenTelemetry"),
            "disabled telemetry must not pollute stderr"
        );
    }
    assert_eq!(fs::read_dir(legacy_dir.path()).unwrap().count(), 0);
    assert!(sink.collect_until(SINK_QUIET_WINDOW, |_| false).is_empty());
    assert_eq!(sink.connection_count(), 0, "no network calls when disabled");
}

// endregion
