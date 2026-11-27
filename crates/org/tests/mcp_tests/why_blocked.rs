// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! MCP `org_query_why_blocked` integration tests: CLI parity, schema conformance,
//! diagnostics, and workspace confinement.

use std::fs;
use std::path::Path;
use std::process::Command;

use serde_json::{json, Value};
use tempfile::TempDir;

use super::{write_file_str, McpTestClient};

/// Builds a heading with an `:ID:` and an optional `:BLOCKER:` expression.
fn task(state: &str, title: &str, id: &str, blocker: Option<&str>) -> String {
    let blocker_line = blocker.map_or_else(String::new, |b| format!(":BLOCKER: {b}\n"));
    format!("* {state} {title}\n:PROPERTIES:\n:ID: {id}\n{blocker_line}:END:\n")
}

/// Seeds a cross-directory chain plus a missing-ID task.
fn seed(root: &Path) {
    let files = [
        (
            "ops/deploy.org",
            task("TODO", "Deploy", "d1", Some("ids(\"b1\")")),
        ),
        (
            "build/build.org",
            task("TODO", "Build", "b1", Some("ids(\"c1\")")),
        ),
        ("src/compile.org", task("TODO", "Compile", "c1", None)),
        (
            "ops/ghost.org",
            task("TODO", "Ghost", "g1", Some("ids(\"nowhere\")")),
        ),
    ];
    for (rel, body) in files {
        write_file_str(&root.join(rel), &body);
    }
}

/// Runs `org query why-blocked <locator> --format json` for `root` and parses stdout.
fn cli_payload(root: &Path, locator: &str) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_org"))
        .args([
            "query",
            "why-blocked",
            locator,
            "--format",
            "json",
            "--workspace",
        ])
        .arg(root)
        .output()
        .expect("spawn org");
    assert!(
        out.status.success(),
        "cli failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("cli JSON")
}

/// Asserts `payload` (minus telemetry) only uses published schema properties and has all required keys.
fn assert_matches_published_schema(payload: &Value) {
    let out = Command::new(env!("CARGO_BIN_EXE_org"))
        .args(["schema", "why-blocked"])
        .output()
        .expect("spawn org schema");
    let schema: Value = serde_json::from_slice(&out.stdout).expect("schema JSON");
    let props = schema["properties"].as_object().unwrap();
    let obj = payload.as_object().unwrap();
    for key in schema["required"].as_array().unwrap() {
        assert!(obj.contains_key(key.as_str().unwrap()), "missing {key}");
    }
    for key in obj.keys() {
        assert!(props.contains_key(key), "unpublished property {key}");
    }
}

/// Verifies the MCP tool returns the CLI result and publishes its descriptor.
#[test]
fn why_blocked_tool_matches_cli_structured_result() {
    let dir = TempDir::new().unwrap();
    seed(dir.path());
    let mut client = McpTestClient::spawn_ws(&dir);
    for (n, locator) in ["id:d1", "id:g1", "ops/deploy.org::*/Deploy"]
        .iter()
        .enumerate()
    {
        let mut mcp = client.call_ok(
            n as i64 + 1,
            "org_query_why_blocked",
            json!({ "locator": locator }),
        );
        assert!(mcp["telemetry"]["duration_us"].is_u64());
        assert_matches_published_schema(&mcp);
        mcp.as_object_mut().unwrap().remove("telemetry");
        let cli = cli_payload(dir.path(), locator);
        // The CLI reports canonical paths while MCP echoes the session's display workspace.
        let canon = fs::canonicalize(dir.path()).unwrap();
        let display = dir.path().display().to_string();
        let mcp_text = mcp
            .to_string()
            .replace(&display, &canon.display().to_string());
        let mcp_norm: Value = serde_json::from_str(&mcp_text).unwrap();
        assert_eq!(mcp_norm, cli, "CLI/MCP mismatch for {locator}");
    }
    client.close_cleanly();
}

/// Verifies diagnostics and failures surface through the MCP envelope.
#[test]
fn why_blocked_tool_reports_diagnostics_and_errors() {
    let dir = TempDir::new().unwrap();
    seed(dir.path());
    let mut client = McpTestClient::spawn_ws(&dir);
    let ghost = client.call_ok(1, "org_query_why_blocked", json!({ "locator": "id:g1" }));
    assert_eq!(ghost["diagnostics"][0]["kind"], "missing-id");
    assert_eq!(ghost["diagnostics"][0]["locator"], "id:g1");
    client.assert_err(
        2,
        "org_query_why_blocked",
        json!({ "locator": "id:unknown" }),
    );
    client.assert_err(3, "org_query_why_blocked", json!({}));
    client.assert_err(
        4,
        "org_query_why_blocked",
        json!({ "locator": "../outside.org::1" }),
    );
    client.assert_err(
        5,
        "org_query_why_blocked",
        json!({ "locator": "id:d1", "bogus": true }),
    );
    client.close_cleanly();
    assert!(fs::read_dir(dir.path()).unwrap().count() > 0);
}
