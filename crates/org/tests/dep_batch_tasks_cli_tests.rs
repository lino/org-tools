// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! End-to-end CLI tests for task creation in `org update dep batch`: alias
//! resolution, all-or-nothing validation, idempotent retries, and the published
//! request/response schemas (`ORGFMT-WP-49`).

use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use serde_json::Value;
use tempfile::TempDir;

/// Org file holding a goal with one existing task.
const GOAL_FILE: &str = "* Goal\n** TODO Existing\n* Later\n";

/// Request creating three chained tasks under `* Goal`, linked to `Existing`.
const THREE_TASK_REQUEST: &str = r#"{
  "tasks": [
    { "alias": "design", "destination": "goals.org::*/Goal", "title": "Design" },
    { "alias": "build", "destination": "goals.org::*/Goal", "title": "Build", "tags": ["dev"] },
    { "alias": "ship", "destination": "goals.org::*/Goal", "title": "Ship", "keyword": "NEXT" }
  ],
  "edges": [
    { "blocker": "goals.org::*/Goal/Existing", "blocked": "alias:design" },
    { "blocker": "alias:design", "blocked": "alias:build" },
    { "blocker": "alias:build", "blocked": "alias:ship" }
  ]
}"#;

/// Creates a workspace containing `goals.org` with [`GOAL_FILE`].
fn goal_workspace() -> TempDir {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("goals.org"), GOAL_FILE).unwrap();
    dir
}

/// Runs `org update dep batch --format json` on `ws` feeding `request` on stdin.
fn run_batch(ws: &Path, request: &str, extra_args: &[&str]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_org"))
        .args(["update", "dep", "batch", "--workspace"])
        .arg(ws)
        .args(["--input", "-", "--format", "json"])
        .args(extra_args)
        .env_remove("OTEL_EXPORTER_OTLP_ENDPOINT")
        .env_remove("OTEL_EXPORTER_OTLP_METRICS_ENDPOINT")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(request.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

/// Parses stdout of `out` as JSON.
fn stdout_json(out: &Output) -> Value {
    let text = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("invalid JSON ({e}):\n{text}"))
}

/// Reads `goals.org` from `ws`.
fn read_goals(ws: &Path) -> String {
    fs::read_to_string(ws.join("goals.org")).unwrap()
}

/// Verifies one call creates three linked tasks and returns the alias-to-ID mapping.
#[test]
fn creates_three_tasks_links_them_and_returns_alias_ids() {
    let ws = goal_workspace();
    let dry = run_batch(ws.path(), THREE_TASK_REQUEST, &["--dry-run"]);
    assert!(dry.status.success());
    let dry_val = stdout_json(&dry);
    assert_eq!(dry_val["status"], "planned");
    assert_eq!(dry_val["tasks"][0]["provisional"], true);
    assert_eq!(read_goals(ws.path()), GOAL_FILE, "dry run must not write");

    let out = run_batch(ws.path(), THREE_TASK_REQUEST, &[]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let val = stdout_json(&out);
    assert_eq!(val["status"], "applied");
    assert_eq!(val["tasks"].as_array().unwrap().len(), 3);
    assert!(val["request_id"].is_string());
    let text = read_goals(ws.path());
    assert!(text.contains("** TODO Design"), "{text}");
    assert!(text.contains("** TODO Build"), "{text}");
    assert!(text.contains(":dev:"), "{text}");
    assert!(text.contains("** NEXT Ship"), "{text}");
    for (idx, alias) in ["design", "build", "ship"].iter().enumerate() {
        let id = val["aliases"][alias].as_str().unwrap();
        assert_eq!(val["tasks"][idx]["alias"], *alias);
        assert_eq!(val["tasks"][idx]["id"], id);
        assert_eq!(val["tasks"][idx]["status"], "created");
        assert!(text.contains(id), "{alias} id {id} missing from file");
    }
    assert_eq!(val["edges"][1]["blocker"], "alias:design");
    assert_eq!(val["edges"][1]["blocker_id"], val["aliases"]["design"]);
    assert_eq!(val["edges"][1]["blocked_id"], val["aliases"]["build"]);
}

/// Verifies invalid task requests exit non-zero, name the cause, and write nothing.
#[test]
fn invalid_requests_write_nothing_and_report_codes() {
    let goal = r#""destination": "goals.org::*/Goal""#;
    let cases = [
        (
            format!(
                r#"{{"tasks":[{{"alias":"a",{goal},"title":"A"}},{{"alias":"a",{goal},"title":"B"}}]}}"#
            ),
            "DUPLICATE_ALIAS",
        ),
        (
            format!(
                r#"{{"tasks":[{{"alias":"a",{goal},"title":"A"}}],"edges":[{{"blocker":"alias:a","blocked":"alias:zzz"}}]}}"#
            ),
            "UNKNOWN_ALIAS",
        ),
        (
            r#"{"tasks":[{"alias":"a","destination":"goals.org::*/Nope","title":"A"}]}"#
                .to_string(),
            "UNRESOLVED_ENDPOINT",
        ),
        (
            format!(
                r#"{{"tasks":[{{"alias":"a",{goal},"title":"A"}},{{"alias":"b",{goal},"title":"B"}}],"edges":[{{"blocker":"alias:a","blocked":"alias:b"}},{{"blocker":"alias:b","blocked":"alias:a"}}]}}"#
            ),
            "DEPENDENCY_CYCLE",
        ),
    ];
    for (request, code) in cases {
        let ws = goal_workspace();
        let out = run_batch(ws.path(), &request, &[]);
        assert!(!out.status.success(), "{code} must fail");
        let val = stdout_json(&out);
        assert_eq!(val["status"], "rejected", "{code}");
        assert!(val.get("tasks").is_none(), "{code}");
        let codes: Vec<&str> = val["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["code"].as_str().unwrap())
            .collect();
        assert!(codes.contains(&code), "{code} not in {codes:?}");
        assert_eq!(read_goals(ws.path()), GOAL_FILE, "{code} wrote files");
    }
}

/// Verifies an exact retry reuses persisted tasks and a stable `id` survives request changes.
#[test]
fn retries_reuse_tasks_without_duplicate_headings_or_edges() {
    let ws = goal_workspace();
    assert!(run_batch(ws.path(), THREE_TASK_REQUEST, &[])
        .status
        .success());
    let after_first = read_goals(ws.path());

    let retry = run_batch(ws.path(), THREE_TASK_REQUEST, &[]);
    assert!(retry.status.success());
    let val = stdout_json(&retry);
    assert_eq!(val["status"], "noop");
    assert_eq!(val["written_paths"].as_array().unwrap().len(), 0);
    assert!(val["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .all(|t| t["status"] == "reused"));
    assert!(val["edges"]
        .as_array()
        .unwrap()
        .iter()
        .all(|e| e["status"] == "already_present"));
    assert_eq!(read_goals(ws.path()), after_first);

    let stable = r#"{"tasks":[{"alias":"x","destination":"goals.org::*/Later","title":"Stable","id":"stable-task-1"}]}"#;
    assert!(run_batch(ws.path(), stable, &[]).status.success());
    let again = r#"{"request_id":"other","tasks":[{"alias":"renamed","destination":"goals.org::*/Later","title":"Stable","id":"stable-task-1"}]}"#;
    let out = run_batch(ws.path(), again, &[]);
    let val = stdout_json(&out);
    assert_eq!(val["status"], "noop");
    assert_eq!(val["aliases"]["renamed"], "stable-task-1");
    assert_eq!(read_goals(ws.path()).matches("Stable").count(), 1);
}

/// Verifies `org schema` publishes the task and alias fields of the request and response.
#[test]
fn schemas_describe_tasks_aliases_and_request_identity() {
    let schema = |name: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_org"))
            .args(["schema", name])
            .output()
            .unwrap();
        assert!(out.status.success());
        stdout_json(&out)
    };
    let input = schema("dep-batch-input");
    for key in ["request_id", "tasks", "edges"] {
        assert!(input["properties"].get(key).is_some(), "input lacks {key}");
    }
    assert_eq!(
        input["properties"]["tasks"]["items"]["additionalProperties"],
        false
    );
    let required = &input["properties"]["tasks"]["items"]["required"];
    assert_eq!(
        required,
        &serde_json::json!(["alias", "destination", "title"])
    );
    let output = schema("dep-batch-output");
    for key in ["request_id", "tasks", "aliases"] {
        assert!(
            output["properties"].get(key).is_some(),
            "output lacks {key}"
        );
    }
}

/// Verifies the usage guide, changelog, manpage, and how-to document task creation.
#[test]
fn docs_and_manpage_describe_task_creation_and_aliases() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let read = |rel: &str| fs::read_to_string(root.join(rel)).unwrap();
    let usage = read("docs/user/usage.org");
    let changelog = read("docs/reference/changelog.md");
    let man = read("man/org.1");
    let how_to = read("docs/how-to/update-clock-and-export.md");
    let architecture = read("docs/technical/architecture.org");
    for needle in ["alias:<name>", "aliases", ":BATCH_REQUEST:", "request_id"] {
        assert!(usage.contains(needle), "usage.org lacks {needle}");
    }
    assert!(changelog.contains("task creation"));
    assert!(changelog.contains("UNKNOWN_ALIAS"));
    assert!(man.contains("update dep batch"));
    assert!(man.contains("alias:NAME"));
    assert!(how_to.contains("alias:design"));
    assert!(architecture.contains("update_dep_batch.rs"));
}
