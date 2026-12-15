// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Regression tests for preserving Org content and reporting complete results.

use assert_cmd::Command;
use predicates::str::contains;
use serde_json::Value;
use std::fs;
use tempfile::TempDir;

/// Runs the CLI with isolated input files and settings.
fn org(dir: &TempDir, args: &[&str]) -> Command {
    let mut cmd = Command::cargo_bin("org").unwrap();
    cmd.current_dir(dir.path()).args(args);
    cmd
}

/// Checks a same-file move and a second run with the destination already populated.
#[test]
fn same_file_archive_preserves_subtrees_once() {
    let dir = TempDir::new().unwrap();
    let source = dir.path().join("notes.org");
    let original =
        "* TODO Keep\n* DONE Café\nBody\n** DONE Child\n#+begin_src org\n* Literal\n#+end_src\n";
    fs::write(&source, original).unwrap();
    let args = ["archive", "--target", "::* Archived", "notes.org"];
    org(&dir, &args).arg("--dry-run").assert().success();
    assert_eq!(fs::read_to_string(&source).unwrap(), original);
    org(&dir, &args).assert().success();
    let moved = fs::read_to_string(&source).unwrap();
    assert!(moved.contains("* TODO Keep\n"));
    assert!(moved.contains("* Archived\n"));
    assert!(moved.contains("** DONE Café\n"));
    assert!(moved.contains("Body\n*** DONE Child\n#+begin_src org\n* Literal\n#+end_src\n"));
    org(&dir, &args).assert().success();
    assert_eq!(fs::read_to_string(&source).unwrap(), moved);
}

/// Exercises the documented directory example with sources sorting on both sides of the target.
#[test]
fn archive_excludes_shared_destination() {
    let dir = TempDir::new().unwrap();
    for name in ["a", "z"] {
        fs::write(
            dir.path().join(format!("{name}.org")),
            format!("* DONE {name}\n"),
        )
        .unwrap();
    }
    let dest = dir.path().join("archive.org");
    fs::write(&dest, "* Old Projects\n** DONE Original\n* Unrelated\n").unwrap();
    let args = ["archive", "--target", "archive.org::* Old Projects", "."];
    for _ in 0..2 {
        org(&dir, &args).assert().success();
        let data = fs::read_to_string(&dest).unwrap();
        let section = data.split_once("* Unrelated").unwrap().0;
        for marker in ["* Old Projects", "DONE Original", "DONE a", "DONE z"] {
            assert_eq!(data.matches(marker).count(), 1, "{data}");
            assert!(section.contains(marker), "{data}");
        }
    }
}

/// Verifies that an earlier default archive cannot be archived again during a directory scan.
#[test]
fn repeated_default_archive_is_inert() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("a.org"), "* DONE Finished\n").unwrap();
    for _ in 0..2 {
        org(&dir, &["archive", "."]).assert().success();
    }
    assert!(!dir.path().join("a_archive_archive.org").exists());
    assert!(fs::read_to_string(dir.path().join("a_archive.org"))
        .unwrap()
        .contains("DONE Finished"));
}

/// Preserves identifiers, literal examples and formulas through repeated recalculation.
#[test]
fn calc_only_updates_target_cells() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("table.org");
    let table =
        "| SKU | A | B | C |\n|-----+---+---+---|\n| 007 | 1 | 2 | 0 |\n#+TBLFM: $4=$2+$3\n";
    let literal = format!("#+begin_example\n{table}#+end_example\n");
    let input = format!("{literal}\n{table}");
    fs::write(&file, &input).unwrap();
    org(&dir, &["update", "calc", "--dry-run", "table.org"])
        .assert()
        .success();
    assert_eq!(fs::read_to_string(&file).unwrap(), input);
    for value in [1, 4] {
        let data = table.replace("1 | 2", &format!("{value} | 2"));
        fs::write(&file, format!("{literal}\n{data}")).unwrap();
        org(&dir, &["update", "calc", "table.org"])
            .assert()
            .success();
        let expected = data.replace("0 |", &format!("{} |", value + 2));
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            format!("{literal}\n{expected}")
        );
    }
}

/// Protects literal content even when delimiters use mixed case or are incomplete.
#[test]
fn formatting_preserves_literals() {
    let dir = TempDir::new().unwrap();
    let literal = "#+BeGiN_SrC python\ns = '試'  \n#+end_example\n|a|bc|\n* Sample\n#+End_Src\n#+begin_quote\nrest  \n";
    let output = org(&dir, &["fmt", "format"])
        .write_stdin(format!("outside  \n{literal}"))
        .assert()
        .success();
    output.stdout(format!("outside\n{literal}"));
}

/// Requires an operational error before any fix when a requested input is missing.
#[test]
fn missing_input_stops_fix() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("good.org");
    fs::write(&file, "* OK  \n").unwrap();
    org(&dir, &["fmt", "check", "--fix", "good.org", "missing.org"])
        .assert()
        .code(2)
        .stderr(contains("missing.org"));
    assert_eq!(fs::read_to_string(file).unwrap(), "* OK  \n");
}

/// Rejects incomplete dependency audits even when a display filter excludes the unreadable file.
#[test]
fn unreadable_workspace_is_an_error() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("good.org"), "* TODO Good\n").unwrap();
    fs::write(dir.path().join("bad.org"), [0xff]).unwrap();
    org(
        &dir,
        &["query", "dep-health", "--workspace", ".", "good.org"],
    )
    .assert()
    .code(2)
    .stderr(contains("bad.org"))
    .stdout("");
}

/// Validates a single JSON document for clean, fixed and multi-file checks.
#[test]
fn fmt_json_is_one_array() {
    let dir = TempDir::new().unwrap();
    let args = ["fmt", "check", "--format", "json"];
    org(&dir, &args)
        .write_stdin("* Clean\n")
        .assert()
        .success()
        .stdout(contains("[]"));
    for body in ["* Clean  \n", "* A  \n*** Gap\n"] {
        for name in ["a.org", "b.org"] {
            fs::write(dir.path().join(name), body).unwrap();
        }
        let res = org(&dir, &args)
            .args(["--fix", "a.org", "b.org"])
            .output()
            .unwrap();
        let json: Value = serde_json::from_slice(&res.stdout).unwrap();
        let n = if body.contains("Gap") { 2 } else { 0 };
        assert_eq!(json.as_array().unwrap().len(), n);
        assert!(String::from_utf8_lossy(&res.stderr).contains("Fixed:"));
    }
    org(&dir, &args)
        .arg("--fix")
        .write_stdin("* Clean  \n")
        .assert()
        .success()
        .stdout(contains("[]"));
}

/// Rejects a later invalid archive target before writing any earlier plan.
#[test]
fn archive_validates_all_destinations_before_writing() {
    let dir = TempDir::new().unwrap();
    let source = dir.path().join("a.org");
    fs::write(&source, "* DONE Keep\n").unwrap();
    fs::write(
        dir.path().join("z.org"),
        "#+ARCHIVE: a.org/invalid.org\n* DONE Other\n",
    )
    .unwrap();
    org(&dir, &["archive", "."]).assert().code(2);
    assert_eq!(fs::read_to_string(source).unwrap(), "* DONE Keep\n");
    assert!(!dir.path().join("a_archive.org").exists());
}

/// Requires a symlink alias of the source to share one atomic same-file edit.
#[cfg(unix)]
#[test]
fn archive_alias_preserves_existing_section() {
    let dir = TempDir::new().unwrap();
    let source = dir.path().join("tasks.org");
    fs::write(&source, "* History\n** DONE Previous\n* DONE New\n").unwrap();
    std::os::unix::fs::symlink(&source, dir.path().join("alias.org")).unwrap();
    org(
        &dir,
        &["archive", "tasks.org", "--target", "alias.org::* History"],
    )
    .assert()
    .success();
    let data = fs::read_to_string(source).unwrap();
    assert!(data.starts_with("* History\n** DONE Previous\n** DONE New\n"));
    assert_eq!(data.matches(":ARCHIVE_TIME:").count(), 1);
    assert!(dir.path().join("alias.org").is_symlink());
}

/// Avoids publishing updates when a later table in the batch fails validation.
#[test]
fn failed_calculation_keeps_every_input_unchanged() {
    let dir = TempDir::new().unwrap();
    let input = "| A | B |\n|---+---|\n| 2 | 0 |\n#+TBLFM: $2=$1*3\n";
    fs::write(dir.path().join("a.org"), input).unwrap();
    fs::write(dir.path().join("z.org"), input.replace("*3", "/0")).unwrap();
    org(&dir, &["update", "calc", "."]).assert().code(2);
    assert_eq!(fs::read_to_string(dir.path().join("a.org")).unwrap(), input);
}
