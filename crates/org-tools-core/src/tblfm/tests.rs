// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Checks table parsing, evaluation and formula round trips.

use super::eval::format_result;
use super::parser::parse_cell_ref;
use super::*;

/// Checks parsing of simple reference.
#[test]
fn parse_simple_reference() {
    let (row, col) = parse_cell_ref("@2$3").unwrap();
    assert_eq!(row, Some(RowRef::Absolute(2)));
    assert_eq!(col, Some(ColRef::Absolute(3)));
}

/// Checks parsing of special refs.
#[test]
fn parse_special_refs() {
    let (row, col) = parse_cell_ref("@>$>").unwrap();
    assert_eq!(row, Some(RowRef::Last));
    assert_eq!(col, Some(ColRef::Last));
}

/// Checks parsing of column only.
#[test]
fn parse_column_only() {
    let (row, col) = parse_cell_ref("$3").unwrap();
    assert_eq!(row, None);
    assert_eq!(col, Some(ColRef::Absolute(3)));
}

/// Checks parsing of hgroup ref.
#[test]
fn parse_hgroup_ref() {
    let (row, col) = parse_cell_ref("@I$2").unwrap();
    assert_eq!(row, Some(RowRef::HGroup(1)));
    assert_eq!(col, Some(ColRef::Absolute(2)));

    let (row, _) = parse_cell_ref("@II$1").unwrap();
    assert_eq!(row, Some(RowRef::HGroup(2)));
}

/// Checks parsing of named col.
#[test]
fn parse_named_col() {
    let (_, col) = parse_cell_ref("$total").unwrap();
    assert_eq!(col, Some(ColRef::Named("total".to_string())));
}

/// Checks parsing of roman.
#[test]
fn parse_roman() {
    assert_eq!(parser::parse_roman("I"), 1);
    assert_eq!(parser::parse_roman("II"), 2);
    assert_eq!(parser::parse_roman("III"), 3);
    assert_eq!(parser::parse_roman("IV"), 4);
    assert_eq!(parser::parse_roman("V"), 5);
}

/// Checks parsing of simple expr.
#[test]
fn parse_simple_expr() {
    let expr = parse_expr("$1+$2").unwrap();
    match expr {
        Expr::BinOp(_, Op::Add, _) => {}
        other => panic!("expected BinOp Add, got {other:?}"),
    }
}

/// Checks parsing of multiplication.
#[test]
fn parse_multiplication() {
    let expr = parse_expr("$2*$3").unwrap();
    match expr {
        Expr::BinOp(_, Op::Mul, _) => {}
        other => panic!("expected BinOp Mul, got {other:?}"),
    }
}

/// Checks parsing of precedence.
#[test]
fn parse_precedence() {
    // $1 + $2 * $3 should parse as $1 + ($2 * $3)
    let expr = parse_expr("$1+$2*$3").unwrap();
    match expr {
        Expr::BinOp(_, Op::Add, right) => {
            assert!(matches!(*right, Expr::BinOp(_, Op::Mul, _)));
        }
        other => panic!("expected Add at top, got {other:?}"),
    }
}

/// Checks parsing of function call.
#[test]
fn parse_function_call() {
    let expr = parse_expr("vsum($1..$3)").unwrap();
    match expr {
        Expr::FnCall(name, args) => {
            assert_eq!(name, "vsum");
            assert_eq!(args.len(), 1);
        }
        other => panic!("expected FnCall, got {other:?}"),
    }
}

/// Checks parsing of elisp detected.
#[test]
fn parse_elisp_detected() {
    let expr = parse_expr("lisp:(format \"%s\" val)").unwrap();
    assert!(matches!(expr, Expr::Elisp(_)));
}

/// Checks parsing of unsupported fn.
#[test]
fn parse_unsupported_fn() {
    let expr = parse_expr("sqrt($1)").unwrap();
    assert!(matches!(expr, Expr::Elisp(_)));
}

/// Checks parsing of tblfm assignment.
#[test]
fn parse_tblfm_assignment() {
    let assignments = parse_tblfm_line("$4=$2*$3").unwrap();
    assert_eq!(assignments.len(), 1);
    assert!(matches!(
        assignments[0].target,
        CellTarget::Column(ColRef::Absolute(4))
    ));
}

/// Checks parsing of tblfm multiple.
#[test]
fn parse_tblfm_multiple() {
    let assignments = parse_tblfm_line("$4=$2*$3::@>$4=vsum(@I$4..@II$4)").unwrap();
    assert_eq!(assignments.len(), 2);
}

/// Checks parsing of tblfm with format spec.
#[test]
fn parse_tblfm_with_format_spec() {
    let assignments = parse_tblfm_line("$4=$2*$3;%.2f").unwrap();
    assert_eq!(assignments.len(), 1);
}

/// Checks evaluation of simple table.
#[test]
fn eval_simple_table() {
    let table = parse_eval_table(&[
        "| Item  | Price | Qty | Total |",
        "|-------+-------+-----+-------|",
        "| Apple |  1.50 |   3 |       |",
        "| Pear  |  2.00 |   5 |       |",
    ]);

    let constants = HashMap::new();
    let assignments = parse_tblfm_line("$4=$2*$3").unwrap();

    let updates = evaluate(&assignments[0], &table, &constants).unwrap();
    // Should update rows 2 and 3 (the data rows after separator).
    assert_eq!(updates.len(), 2); // Two data rows below separator get $4.

    // First data row: 1.5 * 3 = 4.5
    let (_, col, val) = &updates[0];
    assert_eq!(*col, 3);
    assert_eq!(val, "4.5");

    // Second data row: 2.0 * 5 = 10
    let (_, col, val) = &updates[1];
    assert_eq!(*col, 3);
    assert_eq!(val, "10");
}

/// Checks evaluation of vsum range.
#[test]
fn eval_vsum_range() {
    let table = parse_eval_table(&[
        "| A |  B |",
        "|---+----|",
        "| x | 10 |",
        "| y | 20 |",
        "| z | 30 |",
        "|---+----|",
        "|   |    |",
    ]);

    let constants = HashMap::new();
    let assignments = parse_tblfm_line("@>$2=vsum(@I$2..@II$2)").unwrap();

    let updates = evaluate(&assignments[0], &table, &constants).unwrap();
    assert_eq!(updates.len(), 1);
    let (_, _, val) = &updates[0];
    assert_eq!(val, "60");
}

/// Checks evaluation of with constant.
#[test]
fn eval_with_constant() {
    let table = parse_eval_table(&[
        "| Radius | Area |",
        "|--------+------|",
        "|      5 |      |",
    ]);

    let mut constants = HashMap::new();
    constants.insert("pi".to_string(), "3.14159".to_string());

    let assignments = parse_tblfm_line("$2=$1*$1*pi").unwrap();
    let updates = evaluate(&assignments[0], &table, &constants).unwrap();
    assert_eq!(updates.len(), 1);
    let (_, _, val) = &updates[0];
    // 5 * 5 * 3.14159 = 78.53975
    let n: f64 = val.parse().unwrap();
    assert!((n - 78.54).abs() < 0.01);
}

/// Checks evaluation of elisp returns error.
#[test]
fn eval_elisp_returns_error() {
    let table = parse_eval_table(&["| A | B |", "|---+---|", "| 1 | 2 |"]);

    let constants = HashMap::new();
    let assignments = parse_tblfm_line("$2=lisp:(+ 1 2)").unwrap();
    let result = evaluate(&assignments[0], &table, &constants);
    assert!(matches!(result, Err(TblfmError::RequiresEmacs(_))));
}

/// Checks evaluation of division by zero.
#[test]
fn eval_division_by_zero() {
    let table = parse_eval_table(&["| A | B |", "|---+---|", "| 1 | 0 |"]);

    let constants = HashMap::new();
    let assignments = parse_tblfm_line("$2=$1/$2").unwrap();
    let result = evaluate(&assignments[0], &table, &constants);
    assert!(matches!(result, Err(TblfmError::Eval(_))));
}

/// Checks calc file end to end.
#[test]
fn calc_file_end_to_end() {
    let content = "\
| Item  | Price | Qty | Total |
|-------+-------+-----+-------|
| Apple |  1.50 |   3 |       |
| Pear  |  2.00 |   5 |       |
#+TBLFM: $4=$2*$3
";
    let constants = HashMap::new();
    let result = calc_file(content, &constants);
    assert_eq!(result.cells_updated, 2);
    assert!(!result.requires_emacs);
    assert!(result.content.contains("4.5"));
    assert!(result.content.contains("10"));
}

/// Checks calc file vsum end to end.
#[test]
fn calc_file_vsum_end_to_end() {
    let content = "\
| Item  | Price | Qty | Total |
|-------+-------+-----+-------|
| Apple |  1.50 |   3 |       |
| Pear  |  2.00 |   5 |       |
|-------+-------+-----+-------|
| Sum   |       |     |       |
#+TBLFM: $4=$2*$3::@>$4=vsum(@I$4..@II$4)
";
    let constants = HashMap::new();
    let result = calc_file(content, &constants);
    assert!(result.errors.is_empty(), "errors: {:?}", result.errors);
    assert!(result.content.contains("4.5"));
    assert!(result.content.contains("10"));
    // Sum should be 14.5
    assert!(result.content.contains("14.5"));
}

/// Checks format result integer.
#[test]
fn format_result_integer() {
    assert_eq!(format_result(42.0), "42");
    assert_eq!(format_result(0.0), "0");
}

/// Verifies formatting of non-integer decimal table formula results.
#[test]
#[allow(clippy::approx_constant)]
fn format_result_decimal() {
    assert_eq!(format_result(4.5), "4.5");
    assert_eq!(format_result(3.25), "3.25");
}

/// Checks evaluation of vmean.
#[test]
fn eval_vmean() {
    let table = parse_eval_table(&[
        "| A |", "|---|", "| 10 |", "| 20 |", "| 30 |", "|---|", "|   |",
    ]);
    let constants = HashMap::new();
    let assignments = parse_tblfm_line("@>$1=vmean(@I$1..@II$1)").unwrap();
    let updates = evaluate(&assignments[0], &table, &constants).unwrap();
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].2, "20");
}

/// Checks evaluation of abs and round.
#[test]
fn eval_abs_and_round() {
    let table = parse_eval_table(&["| A | B |", "|---+---|", "| -3.7 |   |"]);
    let constants = HashMap::new();

    let assignments = parse_tblfm_line("$2=round(abs($1))").unwrap();
    let updates = evaluate(&assignments[0], &table, &constants).unwrap();
    assert_eq!(updates[0].2, "4");
}

/// Verifies cell references strip currency prefixes and comma group separators via `parse_number`.
#[test]
fn eval_cell_with_currency_and_commas() {
    let table = parse_eval_table(&["| Price | Subtotal |", "|---|---|", "| $1,250.50 | |"]);
    let constants = HashMap::new();

    let assignments = parse_tblfm_line("$2=$1*2").unwrap();
    let updates = evaluate(&assignments[0], &table, &constants).unwrap();
    assert_eq!(updates[0].2, "2501");
}

/// Keeps original numeric spelling, indentation and an active formula across recalculations.
#[test]
fn formula_round_trip() {
    let input =
        "  | SKU | Value | Sum |\n  |-----+-------+-----|\n  | 007 | 1.50 | 0 |\n#+TBLFM: $3=$2*2";
    let result = calc_file(input, &HashMap::new());
    assert_eq!(result.content, input.replace(" 0 |", " 3 |"));
    let next = calc_file(&result.content.replace("1.50", "2.50"), &HashMap::new());
    assert!(next.content.contains(" 5 |\n#+TBLFM:"));
}

/// Includes the first data row when no header separator is present.
#[test]
fn headerless_table_recalculates() {
    let table = "| 1 | 2 | 0 |\n#+TBLFM: $3=$1+$2\n";
    let result = calc_file(table, &HashMap::new());
    assert_eq!(result.content, table.replace(" 0 ", " 3 "));
}
