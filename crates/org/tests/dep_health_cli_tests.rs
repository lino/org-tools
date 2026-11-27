// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Behavioural CLI tests for `ORGFMT-WP-50`: the read-only `org query dep-health`
//! audit, its published JSON schema, shell completion, and documentation contract.

use std::fs;
use std::path::Path;
use std::process::Command as StdCommand;

use assert_cmd::Command;
use org_tools_core::files::join_slash_rel;
use serde_json::Value;
use tempfile::TempDir;

// region Helpers

/// Builds an [`assert_cmd::Command`] targeting the compiled `org` binary.
fn org() -> Command {
    Command::from_std(StdCommand::new(env!("CARGO_BIN_EXE_org")))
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

/// Builds a heading with an `:ID:` and optional `:BLOCKER:` and `:TRIGGER:` expressions.
fn task(state: &str, id: &str, blocker: Option<&str>, trigger: Option<&str>) -> String {
    let extra = |key: &str, value: Option<&str>| {
        value.map_or_else(String::new, |v| format!(":{key}: {v}\n"))
    };
    format!(
        "* {state} Task {id}\n:PROPERTIES:\n:ID: {id}\n{}{}:END:\n",
        extra("BLOCKER", blocker),
        extra("TRIGGER", trigger)
    )
}

/// Seeds one fixture per problem class plus a healthy pair.
fn seed_problems(root: &Path) {
    write_org(
        root,
        "dangling.org",
        &task("TODO", "d1", Some("ids(\"ghost\")"), None),
    );
    write_org(root, "dup/one.org", &task("TODO", "dup", None, None));
    write_org(root, "dup/two.org", &task("TODO", "dup", None, None));
    write_org(
        root,
        "cycle/a.org",
        &task("TODO", "c1", Some("ids(\"c2\")"), None),
    );
    write_org(
        root,
        "cycle/b.org",
        &task("TODO", "c2", Some("ids(\"c1\")"), None),
    );
    write_org(
        root,
        "bad.org",
        &task("TODO", "u1", Some("bogus-finder(\"x\")"), None),
    );
    write_org(
        root,
        "ok/a.org",
        &task("TODO", "o1", Some("ids(\"o2\")"), None),
    );
    write_org(root, "ok/b.org", &task("TODO", "o2", None, None));
}

/// Runs `dep-health` as JSON, validates the payload, and returns `(exit code, payload)`.
fn health_json(root: &Path, extra: &[&str]) -> (i32, Value) {
    let ws = root.to_str().unwrap();
    let mut args = vec!["query", "dep-health"];
    args.extend_from_slice(extra);
    args.extend_from_slice(&["--workspace", ws, "--format", "json"]);
    let (code, stdout, stderr) = run_any(&args);
    let value: Value = serde_json::from_str(&stdout)
        .unwrap_or_else(|e| panic!("valid JSON expected ({e}): {stdout} / {stderr}"));
    validate_schema(&value);
    (code, value)
}

/// Returns the `(kind, locator)` pairs of the findings in `payload`.
fn kinds(payload: &Value) -> Vec<(String, String)> {
    payload["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["kind"].as_str().unwrap().to_string(),
                f["locator"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

/// Snapshots every file under `root` as sorted `(path, content)` pairs.
fn snapshot(root: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let text = fs::read_to_string(&path).unwrap_or_default();
                out.push((path.display().to_string(), text));
            }
        }
    }
    out.sort();
    out
}

// endregion

// region Schema Validation

/// Validates `payload` against the published schema (required keys, closed objects, enums, types).
fn validate_schema(payload: &Value) {
    let schema: Value = serde_json::from_str(include_str!(
        "../../../schemas/org-dep-health-output.schema.json"
    ))
    .expect("schema parses");
    check(payload, &schema, &schema);
}

/// Recursively checks `instance` against `node`, resolving local `$defs` references.
fn check(instance: &Value, node: &Value, root: &Value) {
    let node = match node.get("$ref").and_then(Value::as_str) {
        Some(r) => &root["$defs"][r.strip_prefix("#/$defs/").unwrap()],
        None => node,
    };
    if let Some(allowed) = node.get("enum").and_then(Value::as_array) {
        assert!(allowed.contains(instance), "{instance} not in {allowed:?}");
    }
    match node.get("type").and_then(Value::as_str) {
        Some("object") => check_object(instance, node, root),
        Some("array") => {
            let items = instance.as_array().expect("array");
            items.iter().for_each(|i| check(i, &node["items"], root));
        }
        Some("string") => assert!(instance.is_string(), "{instance} not a string"),
        Some("integer") => assert!(instance.is_u64(), "{instance} not an integer"),
        Some("boolean") => assert!(instance.is_boolean(), "{instance} not a boolean"),
        _ => {}
    }
}

/// Checks required keys and rejects keys the schema does not declare.
fn check_object(instance: &Value, node: &Value, root: &Value) {
    let obj = instance.as_object().expect("object");
    for key in node["required"].as_array().unwrap() {
        assert!(obj.contains_key(key.as_str().unwrap()), "missing {key}");
    }
    for (key, value) in obj {
        let prop = node["properties"]
            .get(key)
            .unwrap_or_else(|| panic!("undeclared `{key}`"));
        check(value, prop, root);
    }
}

/// `org schema dep-health` publishes a Draft 2020-12 contract with closed objects.
#[test]
fn schema_is_published() {
    let (code, out, err) = run_any(&["schema", "dep-health"]);
    assert_eq!(code, 0, "{err}");
    let value: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        value["$schema"],
        "https://json-schema.org/draft/2020-12/schema"
    );
    assert_eq!(value["additionalProperties"], false);
    let (_, listed, _) = run_any(&["schema", "--list"]);
    assert!(listed.contains("dep-health"));
}

// endregion

// region Audit Behaviour

/// Fixtures distinguish every problem class with source locators.
#[test]
fn classes_are_distinguished_with_locators() {
    let dir = TempDir::new().unwrap();
    seed_problems(dir.path());
    let (code, payload) = health_json(dir.path(), &[]);
    assert_eq!(code, 1);
    let found = kinds(&payload);
    for expected in [
        ("dangling-reference", "id:d1"),
        ("duplicate-id", "id:dup"),
        ("cycle", "id:c1"),
        ("unsupported-expression", "id:u1"),
    ] {
        assert!(
            found.contains(&(expected.0.to_string(), expected.1.to_string())),
            "missing {expected:?} in {found:?}"
        );
    }
    assert_eq!(found.iter().filter(|(k, _)| k == "duplicate-id").count(), 2);
    assert!(!found.iter().any(|(k, _)| k == "missing-reciprocal"));
    let cycle = payload["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["kind"] == "cycle")
        .unwrap();
    assert_eq!(cycle["detail"], "id:c1 -> id:c2 -> id:c1");
    assert_eq!(cycle["line"], 1);
    assert!(cycle["file"].as_str().unwrap().ends_with("a.org"));
}

/// Output is deterministic across runs.
#[test]
fn json_output_is_stable() {
    let dir = TempDir::new().unwrap();
    seed_problems(dir.path());
    let (_, first) = health_json(dir.path(), &[]);
    let (_, second) = health_json(dir.path(), &[]);
    assert_eq!(first, second);
}

/// Positional paths limit findings while resolution still spans the workspace.
#[test]
fn report_scope_limits_findings_not_resolution() {
    let dir = TempDir::new().unwrap();
    write_org(
        dir.path(),
        "in/a.org",
        &task("TODO", "a1", Some("ids(\"b1\" \"ghost\")"), None),
    );
    write_org(
        dir.path(),
        "out/b.org",
        &task("TODO", "b1", Some("ids(\"nope\")"), None),
    );
    let scope = dir.path().join("in");
    let (code, payload) = health_json(dir.path(), &[scope.to_str().unwrap()]);
    assert_eq!(code, 1);
    assert_eq!(payload["workspace_files"], 2);
    assert_eq!(payload["scoped_files"], 1);
    let found = kinds(&payload);
    assert_eq!(
        found,
        [("dangling-reference".to_string(), "id:a1".to_string())]
    );
    assert_eq!(payload["findings"][0]["detail"], "ghost");
}

/// Missing reciprocal triggers appear only with `--check-reciprocal` (alias `--reciprocal`).
#[test]
fn reciprocal_check_is_opt_in() {
    let dir = TempDir::new().unwrap();
    write_org(
        dir.path(),
        "a.org",
        &task("TODO", "a1", Some("ids(\"b1\")"), None),
    );
    write_org(dir.path(), "b.org", &task("TODO", "b1", None, None));
    let (code, payload) = health_json(dir.path(), &[]);
    assert_eq!(code, 0);
    assert!(payload["findings"].as_array().unwrap().is_empty());
    for flag in ["--check-reciprocal", "--reciprocal"] {
        let (code, payload) = health_json(dir.path(), &[flag]);
        assert_eq!(code, 1);
        assert_eq!(
            kinds(&payload),
            [("missing-reciprocal".to_string(), "id:a1".to_string())]
        );
        assert_eq!(payload["reciprocal_checked"], true);
    }
}

/// The audit never modifies Org files.
#[test]
fn audit_is_read_only() {
    let dir = TempDir::new().unwrap();
    seed_problems(dir.path());
    let before = snapshot(dir.path());
    health_json(dir.path(), &["--check-reciprocal"]);
    run_any(&[
        "query",
        "dep-health",
        "--workspace",
        dir.path().to_str().unwrap(),
    ]);
    assert_eq!(snapshot(dir.path()), before);
}

/// Healthy workspaces exit 0; bad workspaces and scopes exit 2; human and locator formats work.
#[test]
fn exit_codes_and_formats() {
    let dir = TempDir::new().unwrap();
    write_org(
        dir.path(),
        "a.org",
        &task("TODO", "a1", Some("ids(\"b1\")"), None),
    );
    write_org(dir.path(), "b.org", &task("TODO", "b1", None, None));
    let ws = dir.path().to_str().unwrap();
    let (code, out, _) = run_any(&["query", "dep-health", "--workspace", ws]);
    assert_eq!(code, 0);
    assert!(out.contains("No dependency problems found."));
    let (code, _, err) = run_any(&["query", "dep-health", "--workspace", "no-such-dir-here"]);
    assert_eq!(code, 2, "{err}");
    let (code, _, _) = run_any(&["query", "dep-health", "nowhere-dir", "--workspace", ws]);
    assert_eq!(code, 2);

    write_org(
        dir.path(),
        "c.org",
        &task("TODO", "c1", Some("ids(\"ghost\")"), None),
    );
    let (code, out, _) = run_any(&["query", "dep-health", "--workspace", ws]);
    assert_eq!(code, 1);
    assert!(
        out.contains("dangling-reference") && out.contains("c.org:1"),
        "{out}"
    );
    let (_, out, _) = run_any(&[
        "query",
        "dep-health",
        "--workspace",
        ws,
        "--format",
        "locator",
    ]);
    assert_eq!(out.trim(), "id:c1");
}

// endregion

// region Completion And Docs

/// Generated completions list the `dep-health` subcommand and its reciprocal flag.
#[test]
fn completions_include_dep_health() {
    for shell in ["zsh", "fish", "bash"] {
        let (code, script, _) = run_any(&["--completions", shell]);
        assert_eq!(code, 0);
        assert!(script.contains("dep-health"), "{shell} misses dep-health");
        assert!(
            script.contains("check-reciprocal"),
            "{shell} misses --check-reciprocal"
        );
    }
}

/// Reads a repository file relative to the workspace root.
fn read_repo(rel: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    fs::read_to_string(root.join(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"))
}

/// User, technical, reference, manpage, and changelog docs cover the new surface.
#[test]
fn docs_cover_dep_health() {
    for (file, needles) in [
        (
            "docs/user/usage.org",
            &["org query dep-health", "--check-reciprocal", "dep-health"][..],
        ),
        (
            "docs/technical/architecture.org",
            &["health.rs", "query_dep_health.rs"][..],
        ),
        (
            "docs/reference/changelog.md",
            &["org query dep-health", "--check-reciprocal"][..],
        ),
        (
            "docs/reference/json-schemas.md",
            &["org-dep-health-output.schema.json"][..],
        ),
        (
            "docs/how-to/validate-json-schemas.md",
            &["org-dep-health-output.schema.json"][..],
        ),
        (
            "docs/how-to/query-and-build-agendas.md",
            &["org query dep-health"][..],
        ),
        ("man/org.1", &["dep\\-health", "check\\-reciprocal"][..]),
    ] {
        let text = read_repo(file);
        for needle in needles {
            assert!(text.contains(needle), "{file} must mention `{needle}`");
        }
    }
}

// endregion
