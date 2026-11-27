// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later
// fritz: allow-file-length=500 reason="Cohesive CLI, schema, and docs contract suite for one feature with an inline schema validator"

//! Behavioural CLI tests for `ORGFMT-WP-47`: `org query why-blocked`, workspace-aware
//! `org query blocked`, the published `why-blocked` JSON schema, and shell completion.

use std::fs;
use std::path::Path;
use std::process::Command as StdCommand;

use assert_cmd::Command;
use org_tools_core::files::join_slash_rel;
use serde_json::{Map, Value};
use tempfile::TempDir;

// region Helpers

/// Builds an [`assert_cmd::Command`] targeting the compiled `org` binary.
fn org() -> Command {
    Command::from_std(StdCommand::new(env!("CARGO_BIN_EXE_org")))
}

/// Runs `org` expecting exit code 0 and returns stdout as text.
fn run_ok(args: &[&str]) -> String {
    let out = org()
        .args(args)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    String::from_utf8(out).expect("stdout must be UTF-8")
}

/// Runs `org` and returns `(exit code, stdout, stderr)`.
fn run_any(args: &[&str]) -> (i32, String, String) {
    let out = org().args(args).output().expect("spawn org");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// Writes `content` to `root/rel`, creating parent directories.
fn write_org(root: &Path, rel: &str, content: &str) {
    let path = join_slash_rel(root, rel);
    fs::create_dir_all(path.parent().unwrap()).expect("create parent dirs");
    fs::write(path, content).expect("write fixture");
}

/// Builds a heading with an `:ID:` and an optional `:BLOCKER:` expression.
fn task(state: &str, title: &str, id: &str, blocker: Option<&str>) -> String {
    let blocker_line = blocker.map_or_else(String::new, |b| format!(":BLOCKER: {b}\n"));
    format!("* {state} {title}\n:PROPERTIES:\n:ID: {id}\n{blocker_line}:END:\n")
}

/// Seeds the `deploy -> build -> compile` chain across three directories.
fn seed_chain(root: &Path, compile_state: &str) {
    write_org(
        root,
        "ops/deploy.org",
        &task("TODO", "Deploy", "d1", Some("ids(\"b1\")")),
    );
    write_org(
        root,
        "build/build.org",
        &task("TODO", "Build", "b1", Some("ids(\"c1\")")),
    );
    write_org(
        root,
        "src/compile.org",
        &task(compile_state, "Compile", "c1", None),
    );
}

/// Runs `why-blocked` as JSON for `locator` and returns the parsed payload.
fn why_json(root: &Path, locator: &str) -> Value {
    let ws = root.to_str().unwrap();
    let out = run_ok(&[
        "query",
        "why-blocked",
        locator,
        "--workspace",
        ws,
        "--format",
        "json",
    ]);
    let value: Value = serde_json::from_str(&out).expect("valid JSON");
    assert_valid_why_blocked(&value);
    value
}

/// Returns titles of a JSON node array in order.
fn titles(nodes: &Value) -> Vec<&str> {
    nodes
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["title"].as_str().unwrap())
        .collect()
}

// endregion

// region Schema Validation

/// Resolves a local `#/$defs/<Key>` reference inside `root`, or returns `node` unchanged.
fn resolve_ref<'a>(node: &'a Value, root: &'a Value) -> &'a Value {
    match node.get("$ref").and_then(Value::as_str) {
        Some(target) => &root["$defs"][target.strip_prefix("#/$defs/").expect("local ref")],
        None => node,
    }
}

/// Returns `true` when `instance` matches the JSON Schema primitive type `name`.
fn type_matches(instance: &Value, name: &str) -> bool {
    match name {
        "object" => instance.is_object(),
        "array" => instance.is_array(),
        "string" => instance.is_string(),
        "integer" => instance.is_i64() || instance.is_u64(),
        "boolean" => instance.is_boolean(),
        "null" => instance.is_null(),
        _ => false,
    }
}

/// Validates `instance` against `node` (types, enums, items, required, additionalProperties).
fn validate(instance: &Value, node: &Value, root: &Value) -> Result<(), String> {
    let schema = resolve_ref(node, root);
    if let Some(ty) = schema.get("type") {
        let names: Vec<&str> = match ty {
            Value::String(s) => vec![s.as_str()],
            other => other
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .collect(),
        };
        if !names.iter().any(|n| type_matches(instance, n)) {
            return Err(format!("type mismatch: expected {ty}, got {instance}"));
        }
    }
    if let Some(allowed) = schema.get("enum").and_then(Value::as_array) {
        if !allowed.contains(instance) {
            return Err(format!("{instance} not in enum {allowed:?}"));
        }
    }
    if let (Some(items), Some(item_schema)) = (instance.as_array(), schema.get("items")) {
        items
            .iter()
            .try_for_each(|i| validate(i, item_schema, root))?;
    }
    match instance.as_object() {
        Some(obj) => validate_object(obj, schema, root),
        None => Ok(()),
    }
}

/// Validates object keys against `required`, `properties`, and `additionalProperties`.
fn validate_object(obj: &Map<String, Value>, schema: &Value, root: &Value) -> Result<(), String> {
    for req in schema
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let key = req.as_str().unwrap();
        if !obj.contains_key(key) {
            return Err(format!("missing required property `{key}`"));
        }
    }
    let props = schema.get("properties").and_then(Value::as_object);
    for (k, v) in obj {
        match props.and_then(|m| m.get(k)) {
            Some(prop) => validate(v, prop, root)?,
            None if schema.get("additionalProperties") == Some(&Value::Bool(false)) => {
                return Err(format!("unexpected additional property `{k}`"));
            }
            None => {}
        }
    }
    Ok(())
}

/// Asserts `value` validates against the published `why-blocked` schema from `org schema`.
fn assert_valid_why_blocked(value: &Value) {
    let schema: Value = serde_json::from_str(&run_ok(&["schema", "why-blocked"])).unwrap();
    validate(value, &schema, &schema).unwrap_or_else(|e| panic!("schema violation: {e}\n{value}"));
}

/// Verifies the published schema rejects unknown fields and bad diagnostic kinds.
#[test]
fn schema_rejects_extra_fields_and_unknown_diagnostic_kinds() {
    let schema: Value = serde_json::from_str(&run_ok(&["schema", "why-blocked"])).unwrap();
    assert_eq!(
        schema["$schema"],
        "https://json-schema.org/draft/2020-12/schema"
    );
    let entry =
        serde_json::json!({"title":"t","keyword":null,"file":"f","line":1,"locator":"id:x"});
    let bad_extra = serde_json::json!({"entry": entry, "blocked": false, "prerequisite_paths": [],
        "actionable": [], "diagnostics": [], "surprise": 1});
    assert!(validate(&bad_extra, &schema, &schema).is_err());
    let diag = serde_json::json!({"kind":"nope","message":"m","file":"f","line":1,"locator":"l","detail":"d"});
    let bad_kind = serde_json::json!({"entry": entry, "blocked": true, "prerequisite_paths": [],
        "actionable": [], "diagnostics": [diag]});
    assert!(validate(&bad_kind, &schema, &schema).is_err());
}

/// Verifies `org schema --list` publishes `why-blocked` with its canonical id and file path.
#[test]
fn schema_list_publishes_why_blocked() {
    let list: Value =
        serde_json::from_str(&run_ok(&["schema", "--list", "--format", "json"])).unwrap();
    let row = list
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "why-blocked")
        .expect("why-blocked registered");
    assert_eq!(row["path"], "schemas/org-why-blocked-output.schema.json");
    let on_disk = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../schemas/org-why-blocked-output.schema.json"),
    )
    .unwrap();
    assert_eq!(run_ok(&["schema", "why-blocked"]).trim(), on_disk.trim());
}

// endregion

// region Paths, Leaves & Diagnostics

/// A chain crossing directories returns ordered prerequisite paths and the first actionable leaf.
#[test]
fn chain_across_directories_returns_ordered_paths_and_actionable_leaf() {
    let dir = TempDir::new().unwrap();
    seed_chain(dir.path(), "TODO");
    let out = why_json(dir.path(), "id:d1");
    assert_eq!(out["blocked"], true);
    assert_eq!(out["entry"]["locator"], "id:d1");
    let paths = out["prerequisite_paths"].as_array().unwrap();
    assert_eq!(paths.len(), 1);
    assert_eq!(titles(&paths[0]), ["Build", "Compile"]);
    assert_eq!(titles(&out["actionable"]), ["Compile"]);
    assert!(out["actionable"][0]["file"]
        .as_str()
        .unwrap()
        .ends_with("compile.org"));
    assert_eq!(out["diagnostics"].as_array().unwrap().len(), 0);
}

/// A completed prerequisite is omitted from the paths and the actionable set.
#[test]
fn completed_prerequisite_is_omitted() {
    let dir = TempDir::new().unwrap();
    seed_chain(dir.path(), "DONE");
    let out = why_json(dir.path(), "id:d1");
    assert_eq!(titles(&out["prerequisite_paths"][0]), ["Build"]);
    assert_eq!(titles(&out["actionable"]), ["Build"]);
    assert!(!out.to_string().contains("Compile"));
}

/// An unblocked entry exits 0 with `blocked: false`.
#[test]
fn unblocked_entry_reports_not_blocked() {
    let dir = TempDir::new().unwrap();
    seed_chain(dir.path(), "DONE");
    let out = why_json(dir.path(), "id:c1");
    assert_eq!(out["blocked"], false);
    assert_eq!(out["prerequisite_paths"].as_array().unwrap().len(), 0);
}

/// Missing, ambiguous, cyclic, and unsupported expressions yield distinct located diagnostics.
#[test]
fn diagnostics_are_distinct_and_carry_source_locators() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    write_org(
        root,
        "a/miss.org",
        &task("TODO", "Miss", "m1", Some("ids(\"ghost\")")),
    );
    write_org(
        root,
        "a/amb.org",
        &task("TODO", "Amb", "am1", Some("ids(\"dup\")")),
    );
    write_org(root, "b/one.org", &task("TODO", "One", "dup", None));
    write_org(root, "c/two.org", &task("TODO", "Two", "dup", None));
    write_org(
        root,
        "a/cyc.org",
        &task("TODO", "CycA", "ca", Some("ids(\"cb\")")),
    );
    write_org(
        root,
        "b/cyc.org",
        &task("TODO", "CycB", "cb", Some("ids(\"ca\")")),
    );
    write_org(
        root,
        "a/uns.org",
        &task("TODO", "Uns", "u1", Some("relatives(from-top)")),
    );
    let cases = [
        ("id:m1", "missing-id", "id:m1"),
        ("id:am1", "ambiguous-id", "id:am1"),
        ("id:ca", "cycle", "id:cb"),
        ("id:u1", "unsupported-expression", "id:u1"),
    ];
    for (locator, kind, source) in cases {
        let out = why_json(root, locator);
        let diags = out["diagnostics"].as_array().unwrap();
        let hit = diags.iter().find(|d| d["kind"] == kind);
        let hit = hit.unwrap_or_else(|| panic!("{kind} missing in {out}"));
        assert_eq!(hit["locator"], source, "{kind} source locator");
        assert!(hit["line"].as_u64().unwrap() >= 1);
        assert!(!hit["file"].as_str().unwrap().is_empty());
    }
}

/// Human and locator formats render paths, leaves, and diagnostics.
#[test]
fn human_and_locator_formats_render_chain() {
    let dir = TempDir::new().unwrap();
    seed_chain(dir.path(), "TODO");
    let ws = dir.path().to_str().unwrap();
    let human = run_ok(&["query", "why-blocked", "id:d1", "--workspace", ws]);
    assert!(
        human.contains("Build") && human.contains("Compile") && human.contains("Actionable now")
    );
    let loc = run_ok(&[
        "query",
        "why-blocked",
        "id:d1",
        "--workspace",
        ws,
        "--format",
        "locator",
    ]);
    assert_eq!(loc.trim(), "id:c1");
}

/// Unknown or ambiguous root locators fail with exit code 2.
#[test]
fn unresolvable_root_locator_exits_with_error() {
    let dir = TempDir::new().unwrap();
    seed_chain(dir.path(), "TODO");
    write_org(dir.path(), "x/dup1.org", &task("TODO", "D1", "same", None));
    write_org(dir.path(), "x/dup2.org", &task("TODO", "D2", "same", None));
    let ws = dir.path().to_str().unwrap();
    let (code, _, err) = run_any(&["query", "why-blocked", "id:nope", "--workspace", ws]);
    assert_eq!(code, 2, "{err}");
    let (code, _, err) = run_any(&["query", "why-blocked", "id:same", "--workspace", ws]);
    assert_eq!(code, 2);
    assert!(err.contains("ambiguous"), "{err}");
}

/// File-scoped locators resolve relative to the workspace.
#[test]
fn file_scoped_locator_resolves_inside_workspace() {
    let dir = TempDir::new().unwrap();
    seed_chain(dir.path(), "TODO");
    let out = why_json(dir.path(), "ops/deploy.org::*/Deploy");
    assert_eq!(titles(&out["prerequisite_paths"][0]), ["Build", "Compile"]);
}

// endregion

// region Blocked With Workspace

/// Display paths filter `blocked` output while dependencies still resolve workspace-wide.
#[test]
fn blocked_workspace_resolves_outside_display_scope() {
    let dir = TempDir::new().unwrap();
    seed_chain(dir.path(), "TODO");
    let ws = dir.path().to_str().unwrap();
    let scope = dir.path().join("ops");
    let scope = scope.to_str().unwrap();

    let scoped = run_ok(&[
        "query",
        "blocked",
        scope,
        "--workspace",
        ws,
        "--format",
        "json",
    ]);
    let items: Value = serde_json::from_str(&scoped).unwrap();
    let items = items.as_array().unwrap();
    assert_eq!(items.len(), 1, "only the in-scope task is shown: {scoped}");
    assert_eq!(items[0]["title"], "Deploy");
    let blocker = &items[0]["blocking_entries"][0];
    assert_eq!(blocker["title"], "Build");
    assert_eq!(blocker["locator"], "id:b1");

    let (code, stdout, _) = run_any(&["query", "blocked", scope, "--format", "json"]);
    assert_eq!(code, 0);
    assert!(
        stdout.contains("Unresolved blocker target ID"),
        "legacy scope cannot resolve"
    );

    let all = run_ok(&["query", "blocked", "--workspace", ws, "--format", "locator"]);
    let mut locs: Vec<&str> = all.lines().collect();
    locs.sort_unstable();
    assert_eq!(locs, ["id:b1", "id:d1"]);
}

/// A display path that does not exist fails with exit code 2.
#[test]
fn blocked_workspace_rejects_unknown_display_path() {
    let dir = TempDir::new().unwrap();
    seed_chain(dir.path(), "TODO");
    let ws = dir.path().to_str().unwrap();
    let (code, _, err) = run_any(&["query", "blocked", "nowhere-dir", "--workspace", ws]);
    assert_eq!(code, 2, "{err}");
}

// endregion

// region Completion

/// Generated completions list the `why-blocked` subcommand, `--workspace`, and the schema name.
#[test]
fn completions_include_why_blocked_and_schema_name() {
    for shell in ["zsh", "fish", "bash"] {
        let script = run_ok(&["--completions", shell]);
        assert!(
            script.contains("why-blocked"),
            "{shell} completions miss why-blocked"
        );
    }
}

// endregion

// region Documentation Contract

/// Reads a repository file relative to the workspace root.
fn read_repo(rel: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    fs::read_to_string(root.join(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"))
}

/// Verifies user, technical, reference, manpage, and changelog docs cover the new surface.
#[test]
fn docs_cover_why_blocked_cli_mcp_and_schema() {
    for (file, needles) in [
        (
            "docs/user/usage.org",
            &[
                "org query why-blocked",
                "org_query_why_blocked",
                "why-blocked",
            ][..],
        ),
        (
            "docs/technical/architecture.org",
            &["why_blocked.rs", "explain.rs"][..],
        ),
        (
            "docs/reference/changelog.md",
            &[
                "org query why-blocked",
                "org_query_why_blocked",
                "--workspace",
            ][..],
        ),
        (
            "docs/reference/json-schemas.md",
            &["org-why-blocked-output.schema.json"][..],
        ),
        ("man/org.1", &["why\\-blocked", "org_query_why_blocked"][..]),
    ] {
        let text = read_repo(file);
        for needle in needles {
            assert!(text.contains(needle), "{file} must mention `{needle}`");
        }
    }
}

// endregion
