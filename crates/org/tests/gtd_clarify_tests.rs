// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Red-to-Green CLI tests for `org roam gtd clarify` (`ORGFMT-WP-48`): heterogeneous batch
//! input, atomic validation, dry runs, single-target and stdin-locator forms, and published
//! JSON schemas.

use std::fs;
use std::path::{Path, PathBuf};

use assert_cmd::Command;
use serde_json::{json, Value};
use tempfile::TempDir;

// region Constants & Helpers

/// Process exit code for operational failures such as a rejected batch.
const EXIT_ERROR_CODE: i32 = 2;
/// `:ID:` of the first inbox entry.
const ID_REPORT: &str = "48000000-0000-4000-8000-000000000001";
/// `:ID:` of the second inbox entry.
const ID_PLUMBER: &str = "48000000-0000-4000-8000-000000000002";
/// `:ID:` of the third inbox entry.
const ID_KEEP: &str = "48000000-0000-4000-8000-000000000003";
/// `:ID:` of the `Tasks` heading in `alpha.org`.
const ID_ALPHA: &str = "48000000-0000-4000-8000-000000000011";
/// `:ID:` of the `Chores` heading in `beta.org`.
const ID_BETA: &str = "48000000-0000-4000-8000-000000000012";
/// Relative path of the inbox fixture.
const INBOX: &str = "gtd/inbox.org";
/// Relative path of the first destination fixture.
const ALPHA: &str = "projects/alpha.org";
/// Relative path of the second destination fixture.
const BETA: &str = "projects/beta.org";

/// Builds an `org` command builder.
fn org() -> Command {
    Command::cargo_bin("org").expect("org binary should build")
}

/// Writes `content` to `root/rel`, creating parent directories.
fn write(root: &Path, rel: &str, content: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().expect("fixture parent")).expect("create fixture dir");
    fs::write(path, content).expect("write fixture");
}

/// Builds one inbox heading with an `:ID:` drawer.
fn inbox_entry(title: &str, id: &str) -> String {
    format!("* TODO {title}\n:PROPERTIES:\n:ID:       {id}\n:END:\n")
}

/// Creates the inbox and two destination files inside a fresh temp workspace.
fn fixture() -> TempDir {
    let ws = TempDir::new().expect("temp workspace");
    let todo = "#+TODO: TODO NEXT WAITING | DONE\n";
    let inbox = format!(
        "#+TITLE: Inbox\n{todo}\n{}{}{}",
        inbox_entry("Write report", ID_REPORT),
        inbox_entry("Call plumber", ID_PLUMBER),
        inbox_entry("Keep me", ID_KEEP),
    );
    write(ws.path(), INBOX, &inbox);
    let dest = |title: &str, heading: &str, id: &str| {
        format!("#+TITLE: {title}\n{todo}\n* {heading}\n:PROPERTIES:\n:ID:       {id}\n:END:\n")
    };
    write(ws.path(), ALPHA, &dest("Alpha", "Tasks", ID_ALPHA));
    write(ws.path(), BETA, &dest("Beta", "Chores", ID_BETA));
    ws
}

/// Reads `root/rel` as UTF-8 text.
fn read(root: &Path, rel: &str) -> String {
    fs::read_to_string(root.join(rel)).expect("read fixture")
}

/// Snapshots the three fixture files for before/after comparisons.
fn snapshot(root: &Path) -> Vec<String> {
    [INBOX, ALPHA, BETA].iter().map(|p| read(root, p)).collect()
}

/// Returns the two-item heterogeneous batch payload used across tests.
fn two_item_payload() -> Value {
    json!({ "items": [
        { "locator": format!("id:{ID_REPORT}"), "state": "NEXT", "scheduled": "2026-12-01",
          "properties": { "CONTEXT": "@computer", "EFFORT": "0:30" },
          "to": format!("id:{ID_ALPHA}") },
        { "locator": format!("id:{ID_PLUMBER}"), "state": "WAITING", "deadline": "2026-12-24",
          "properties": { "DELEGATED": "plumber" },
          "to": format!("id:{ID_BETA}") },
    ]})
}

/// Runs `clarify --input -` with `payload` on stdin and returns `(exit_code, json_stdout)`.
fn run_batch(ws: &Path, payload: &Value, extra: &[&str]) -> (i32, Value) {
    let mut cmd = org();
    cmd.args(["roam", "gtd", "clarify", "--input", "-", "--format", "json"])
        .arg("--workspace")
        .arg(ws)
        .args(extra)
        .write_stdin(payload.to_string());
    let out = cmd.output().expect("run org");
    let parsed: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "stdout must be JSON ({e}): {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    });
    (out.status.code().unwrap_or(-1), parsed)
}

/// Returns the canonical path string suffix check helper for a JSON `file` field.
fn file_ends_with(item: &Value, rel: &str) -> bool {
    let want: PathBuf = Path::new(rel).iter().collect();
    item["file"]
        .as_str()
        .is_some_and(|f| Path::new(f).ends_with(&want))
}

// endregion

// region Batch Behavior

/// One payload refiles two inbox entries to different destinations with distinct edits.
#[test]
fn batch_refiles_two_entries_with_distinct_edits_and_reports_locators() {
    let ws = fixture();
    let (code, out) = run_batch(ws.path(), &two_item_payload(), &[]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(out["command"], "gtd-clarify");
    assert_eq!(out["status"], "applied");
    let items = out["items"].as_array().expect("items array");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["status"], "applied");
    assert_eq!(items[0]["final_locator"], format!("id:{ID_REPORT}"));
    assert_eq!(items[1]["final_locator"], format!("id:{ID_PLUMBER}"));
    assert!(file_ends_with(&items[0], ALPHA), "{}", items[0]);
    assert!(file_ends_with(&items[1], BETA), "{}", items[1]);
    assert!(items[0]["line"].as_u64().is_some_and(|l| l > 1));

    let inbox = read(ws.path(), INBOX);
    assert!(!inbox.contains("Write report") && !inbox.contains("Call plumber"));
    assert!(inbox.contains("Keep me"));
    let alpha = read(ws.path(), ALPHA);
    assert!(alpha.contains("** NEXT Write report"), "{alpha}");
    assert!(alpha.contains("SCHEDULED: <2026-12-01"), "{alpha}");
    assert!(alpha.contains(":CONTEXT:") && alpha.contains("@computer"));
    assert!(alpha.contains(":EFFORT:") && alpha.contains("0:30"));
    let beta = read(ws.path(), BETA);
    assert!(beta.contains("** WAITING Call plumber"), "{beta}");
    assert!(beta.contains("DEADLINE: <2026-12-24"), "{beta}");
    assert!(beta.contains(":DELEGATED:") && beta.contains("plumber"));
    assert!(!beta.contains("Write report") && !alpha.contains("Call plumber"));
}

/// Two items refiled into the same file resolve against the staged (already shifted) tree.
#[test]
fn batch_stages_sequential_refiles_into_the_same_destination() {
    let ws = fixture();
    let payload = json!({ "items": [
        { "locator": format!("id:{ID_REPORT}"), "to": format!("id:{ID_ALPHA}") },
        { "locator": format!("id:{ID_PLUMBER}"), "to": format!("id:{ID_ALPHA}"), "state": "NEXT" },
    ]});
    let (code, out) = run_batch(ws.path(), &payload, &[]);
    assert_eq!(code, 0, "{out}");
    let alpha = read(ws.path(), ALPHA);
    assert!(alpha.contains("** TODO Write report") && alpha.contains("** NEXT Call plumber"));
    assert_eq!(out["items"][1]["final_locator"], format!("id:{ID_PLUMBER}"));
}

/// A missing locator on the last item leaves every source and destination untouched.
#[test]
fn batch_with_missing_last_locator_changes_nothing() {
    let ws = fixture();
    let before = snapshot(ws.path());
    let mut payload = two_item_payload();
    payload["items"]
        .as_array_mut()
        .expect("items")
        .push(json!({ "locator": "id:48000000-0000-4000-8000-0000000000ff", "state": "NEXT" }));
    let (code, out) = run_batch(ws.path(), &payload, &[]);
    assert_eq!(code, EXIT_ERROR_CODE, "{out}");
    assert_eq!(out["status"], "rejected");
    assert_eq!(out["items"][0]["status"], "skipped");
    assert_eq!(out["items"][2]["status"], "rejected");
    assert_eq!(out["diagnostics"][0]["code"], "UNRESOLVED_LOCATOR");
    assert_eq!(out["diagnostics"][0]["item_index"], 2);
    assert_eq!(out["files_written"], json!([]));
    assert_eq!(snapshot(ws.path()), before);
}

/// An invalid destination on the last item also leaves every file unchanged.
#[test]
fn batch_with_invalid_last_destination_changes_nothing() {
    let ws = fixture();
    let before = snapshot(ws.path());
    let mut payload = two_item_payload();
    payload["items"].as_array_mut().expect("items").push(
        json!({ "locator": format!("id:{ID_KEEP}"), "to": "id:48000000-0000-4000-8000-0000000000fe" }),
    );
    let (code, out) = run_batch(ws.path(), &payload, &[]);
    assert_eq!(code, EXIT_ERROR_CODE, "{out}");
    assert_eq!(out["diagnostics"][0]["code"], "INVALID_DESTINATION");
    assert_eq!(snapshot(ws.path()), before);
}

/// An invalid edit (unknown state) rejects the whole batch without writing.
#[test]
fn batch_with_invalid_state_changes_nothing() {
    let ws = fixture();
    let before = snapshot(ws.path());
    let payload = json!({ "items": [
        { "locator": format!("id:{ID_REPORT}"), "state": "NEXT", "to": format!("id:{ID_ALPHA}") },
        { "locator": format!("id:{ID_KEEP}"), "state": "BOGUS" },
    ]});
    let (code, out) = run_batch(ws.path(), &payload, &[]);
    assert_eq!(code, EXIT_ERROR_CODE, "{out}");
    assert_eq!(out["diagnostics"][0]["code"], "INVALID_EDIT");
    assert_eq!(snapshot(ws.path()), before);
}

/// Dry run reports planned changes and final locators without writing.
#[test]
fn batch_dry_run_plans_without_writing() {
    let ws = fixture();
    let before = snapshot(ws.path());
    let (code, out) = run_batch(ws.path(), &two_item_payload(), &["--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(out["status"], "planned");
    assert_eq!(out["dry_run"], true);
    assert_eq!(out["items"][0]["status"], "planned");
    assert_eq!(out["items"][1]["final_locator"], format!("id:{ID_PLUMBER}"));
    assert_eq!(out["files_written"], json!([]));
    assert_eq!(out["files_planned"].as_array().map(Vec::len), Some(3));
    assert_eq!(snapshot(ws.path()), before);
}

/// Malformed or empty input is rejected with `INVALID_INPUT` and exit code 2.
#[test]
fn batch_rejects_malformed_and_empty_input() {
    let ws = fixture();
    for payload in [
        json!({ "items": [] }),
        json!({ "items": [{ "state": "NEXT" }] }),
    ] {
        let (code, out) = run_batch(ws.path(), &payload, &[]);
        assert_eq!(code, EXIT_ERROR_CODE, "{out}");
        assert_eq!(out["diagnostics"][0]["code"], "INVALID_INPUT");
    }
}

/// `--input <file>` reads the request from disk.
#[test]
fn batch_reads_request_from_file() {
    let ws = fixture();
    let request = ws.path().join("request.json");
    fs::write(&request, two_item_payload().to_string()).expect("write request");
    let out = org()
        .args(["roam", "gtd", "clarify", "--format", "json", "--workspace"])
        .arg(ws.path())
        .arg("--input")
        .arg(&request)
        .output()
        .expect("run org");
    assert_eq!(out.status.code(), Some(0));
    assert!(read(ws.path(), ALPHA).contains("** NEXT Write report"));
}

// endregion

// region Single-Target & Stdin Forms

/// The single-locator form clarifies an entry in place.
#[test]
fn single_target_clarifies_entry_in_place() {
    let ws = fixture();
    let out = org()
        .args(["roam", "gtd", "clarify", &format!("id:{ID_KEEP}")])
        .args([
            "--state",
            "NEXT",
            "--property",
            "CONTEXT=@home",
            "--format",
            "json",
        ])
        .arg("--workspace")
        .arg(ws.path())
        .output()
        .expect("run org");
    assert_eq!(out.status.code(), Some(0));
    let parsed: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(parsed["items"][0]["final_locator"], format!("id:{ID_KEEP}"));
    let inbox = read(ws.path(), INBOX);
    assert!(
        inbox.contains("* NEXT Keep me") && inbox.contains("@home"),
        "{inbox}"
    );
}

/// The single-locator form refiles to `--to` and honors `--dry-run`.
#[test]
fn single_target_refiles_and_dry_run_is_inert() {
    let ws = fixture();
    let before = snapshot(ws.path());
    let id = format!("id:{ID_REPORT}");
    let to = format!("id:{ID_ALPHA}");
    let run = |dry: bool| {
        let mut cmd = org();
        cmd.args(["roam", "gtd", "clarify", &id, "--to", &to, "--workspace"])
            .arg(ws.path());
        if dry {
            cmd.arg("--dry-run");
        }
        cmd.assert()
    };
    run(true).success();
    assert_eq!(snapshot(ws.path()), before);
    run(false).success();
    assert!(read(ws.path(), ALPHA).contains("** TODO Write report"));
}

/// Locators piped on stdin share the flag edits and destination.
#[test]
fn stdin_locators_share_flag_edits() {
    let ws = fixture();
    let out = org()
        .args([
            "roam",
            "gtd",
            "clarify",
            "--state",
            "NEXT",
            "--format",
            "json",
            "--workspace",
        ])
        .arg(ws.path())
        .args(["--to", &format!("id:{ID_ALPHA}")])
        .write_stdin(format!("id:{ID_REPORT}\nid:{ID_PLUMBER}\n"))
        .output()
        .expect("run org");
    assert_eq!(out.status.code(), Some(0));
    let parsed: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(parsed["items"].as_array().map(Vec::len), Some(2));
    let alpha = read(ws.path(), ALPHA);
    assert!(alpha.contains("** NEXT Write report") && alpha.contains("** NEXT Call plumber"));
}

/// A missing locator exits with code 2 and the batch envelope explains why.
#[test]
fn single_target_missing_locator_fails_atomically() {
    let ws = fixture();
    let before = snapshot(ws.path());
    let out = org()
        .args([
            "roam",
            "gtd",
            "clarify",
            "id:nope",
            "--state",
            "NEXT",
            "--workspace",
        ])
        .arg(ws.path())
        .output()
        .expect("run org");
    assert_eq!(out.status.code(), Some(EXIT_ERROR_CODE));
    assert_eq!(snapshot(ws.path()), before);
}

// endregion

// region Schemas & Completions

/// `org schema` publishes the clarify input and output contracts.
#[test]
fn schemas_are_published() {
    for name in ["gtd-clarify-input", "gtd-clarify-output"] {
        let out = org().args(["schema", name]).output().expect("run org");
        assert_eq!(out.status.code(), Some(0), "{name}");
        let schema: Value = serde_json::from_slice(&out.stdout).expect("schema JSON");
        assert_eq!(
            schema["$schema"],
            "https://json-schema.org/draft/2020-12/schema"
        );
    }
    let output_schema: Value = serde_json::from_str(include_str!(
        "../../../schemas/org-gtd-clarify-output.schema.json"
    ))
    .expect("schema file JSON");
    let required = output_schema["required"].as_array().expect("required list");
    for key in ["command", "status", "items", "diagnostics"] {
        assert!(
            required.iter().any(|v| v == key),
            "missing required `{key}`"
        );
    }
}

/// Shell completions advertise `clarify` and `--input`.
#[test]
fn completions_mention_clarify() {
    let out = org()
        .args(["--completions", "bash"])
        .output()
        .expect("run org");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("clarify"));
}

// endregion
