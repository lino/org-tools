// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Evaluates cell references, arithmetic and range functions.

use super::*;

/// Context for evaluating a formula against a table.
pub struct EvalContext<'a> {
    /// The table being evaluated.
    pub table: &'a EvalTable,
    /// Named constants from `#+CONSTANTS:`.
    pub constants: &'a HashMap<String, String>,
    /// Current row index (for `$N` column-only references). `None` for whole-column formulas.
    pub current_row: Option<usize>,
}

/// Evaluate a formula and return the result as a string to write into a cell.
///
/// Returns `Err(TblfmError::RequiresEmacs(_))` if the formula uses unsupported features.
pub fn evaluate(
    assignment: &Assignment,
    table: &EvalTable,
    constants: &HashMap<String, String>,
) -> Result<Vec<(usize, usize, String)>, TblfmError> {
    let mut results = Vec::new();

    match &assignment.target {
        CellTarget::Cell(row_ref, col_ref) => {
            let row = resolve_row(row_ref, table, None)?;
            let col = resolve_col(col_ref, table, constants)?;
            let ctx = EvalContext {
                table,
                constants,
                current_row: Some(row),
            };
            let val = eval_expr(&assignment.expr, &ctx)?;
            results.push((row, col, format_result(val)));
        }
        CellTarget::Column(col_ref) => {
            let col = resolve_col(col_ref, table, constants)?;
            // Apply to each data row, skipping header rows (rows before first separator).
            let first_data = table.separators.first().map_or(0, |row| row + 1);
            for (i, row) in table.rows.iter().enumerate() {
                if matches!(row, EvalRow::Data(_)) && i >= first_data {
                    let ctx = EvalContext {
                        table,
                        constants,
                        current_row: Some(i),
                    };
                    let val = eval_expr(&assignment.expr, &ctx)?;
                    results.push((i, col, format_result(val)));
                }
            }
        }
    }

    Ok(results)
}

/// Format a numeric result for display in a table cell.
pub(super) fn format_result(val: f64) -> String {
    if val == val.floor() && val.abs() < 1e15 {
        format!("{:.0}", val)
    } else {
        // Use up to 2 decimal places, trim trailing zeros.
        let s = format!("{:.2}", val);
        let s = s.trim_end_matches('0');
        let s = s.trim_end_matches('.');
        s.to_string()
    }
}

/// Resolve a row reference to an index into `table.rows`.
fn resolve_row(
    row_ref: &RowRef,
    table: &EvalTable,
    current: Option<usize>,
) -> Result<usize, TblfmError> {
    let data_rows: Vec<usize> = table
        .rows
        .iter()
        .enumerate()
        .filter(|(_, r)| matches!(r, EvalRow::Data(_)))
        .map(|(i, _)| i)
        .collect();

    match row_ref {
        RowRef::Absolute(n) => {
            if *n == 0 || *n > data_rows.len() {
                Err(TblfmError::Eval(format!(
                    "row @{n} out of range (1..{})",
                    data_rows.len()
                )))
            } else {
                Ok(data_rows[n - 1])
            }
        }
        RowRef::Last => data_rows
            .last()
            .copied()
            .ok_or_else(|| TblfmError::Eval("no data rows".to_string())),
        RowRef::First => data_rows
            .first()
            .copied()
            .ok_or_else(|| TblfmError::Eval("no data rows".to_string())),
        RowRef::HGroup(n) => resolve_group(*n, table),
        RowRef::Relative(offset) => {
            let base = current.ok_or_else(|| {
                TblfmError::Eval("relative row reference without current row context".to_string())
            })?;
            let target = base as i32 + offset;
            if target < 0 || target as usize >= table.rows.len() {
                Err(TblfmError::Eval(format!(
                    "relative row @{offset:+} out of range from row {base}"
                )))
            } else {
                Ok(target as usize)
            }
        }
    }
}

/// Resolves the first data row after a one-based horizontal separator.
fn resolve_group(n: usize, table: &EvalTable) -> Result<usize, TblfmError> {
    let Some(separator) = n
        .checked_sub(1)
        .and_then(|index| table.separators.get(index))
    else {
        return Err(TblfmError::Eval(format!(
            "hgroup @{} out of range (only {} separators)",
            "I".repeat(n),
            table.separators.len()
        )));
    };
    table
        .rows
        .iter()
        .enumerate()
        .skip(separator + 1)
        .find_map(|(i, row)| matches!(row, EvalRow::Data(_)).then_some(i))
        .ok_or_else(|| TblfmError::Eval(format!("no data row after separator @{}", "I".repeat(n))))
}

/// Resolve a column reference to a 0-indexed column number.
fn resolve_col(
    col_ref: &ColRef,
    table: &EvalTable,
    constants: &HashMap<String, String>,
) -> Result<usize, TblfmError> {
    match col_ref {
        ColRef::Absolute(n) => {
            if *n == 0 || *n > table.col_count {
                Err(TblfmError::Eval(format!(
                    "column ${n} out of range (1..{})",
                    table.col_count
                )))
            } else {
                Ok(n - 1) // Convert to 0-indexed.
            }
        }
        ColRef::Last => {
            if table.col_count == 0 {
                Err(TblfmError::Eval("table has no columns".to_string()))
            } else {
                Ok(table.col_count - 1)
            }
        }
        ColRef::First => Ok(0),
        ColRef::Named(name) => {
            // Check constants first.
            if constants.contains_key(name) {
                return Err(TblfmError::Eval(format!(
                    "${name} is a constant, not a column reference"
                )));
            }
            // Try to find column by header name.
            // Look at first data row for column names.
            for row in &table.rows {
                if let EvalRow::Data(cells) = row {
                    for (j, cell) in cells.iter().enumerate() {
                        if let CellValue::Text(txt) = cell {
                            if txt.eq_ignore_ascii_case(name) {
                                return Ok(j);
                            }
                        }
                    }
                    break; // Only check first data row.
                }
            }
            Err(TblfmError::Eval(format!("unknown column name: ${name}")))
        }
    }
}

/// Evaluate an expression in the given context.
fn eval_expr(expr: &Expr, ctx: &EvalContext<'_>) -> Result<f64, TblfmError> {
    match expr {
        Expr::Number(n) => Ok(*n),
        Expr::Elisp(s) => Err(TblfmError::RequiresEmacs(s.clone())),
        Expr::Constant(name) => {
            let val = ctx
                .constants
                .get(name)
                .ok_or_else(|| TblfmError::Eval(format!("unknown constant: {name}")))?;
            val.parse::<f64>()
                .map_err(|_| TblfmError::Eval(format!("constant {name} is not numeric: {val}")))
        }
        Expr::CellRef(row_ref, col_ref) => {
            let row = resolve_row(row_ref, ctx.table, ctx.current_row)?;
            let col = resolve_col(col_ref, ctx.table, ctx.constants)?;
            get_cell_value(ctx.table, row, col)
        }
        Expr::Range(_) => Err(TblfmError::Eval(
            "range used outside of aggregate function".to_string(),
        )),
        Expr::BinOp(left, op, right) => {
            let l = eval_expr(left, ctx)?;
            let r = eval_expr(right, ctx)?;
            arithmetic(*op, l, r)
        }
        Expr::Neg(inner) => {
            let v = eval_expr(inner, ctx)?;
            Ok(-v)
        }
        Expr::FnCall(name, args) => eval_function(name, args, ctx),
    }
}

/// Applies a binary operator, rejecting undefined division and remainder operations.
fn arithmetic(op: Op, left: f64, right: f64) -> Result<f64, TblfmError> {
    match op {
        Op::Add => Ok(left + right),
        Op::Sub => Ok(left - right),
        Op::Mul => Ok(left * right),
        Op::Div if right == 0.0 => Err(TblfmError::Eval("division by zero".to_string())),
        Op::Mod if right == 0.0 => Err(TblfmError::Eval("modulo by zero".to_string())),
        Op::Div => Ok(left / right),
        Op::Mod => Ok(left % right),
    }
}

/// Get the numeric value of a cell.
fn get_cell_value(table: &EvalTable, row: usize, col: usize) -> Result<f64, TblfmError> {
    match &table.rows[row] {
        EvalRow::Separator => Err(TblfmError::Eval(format!(
            "cell @{}${} is a separator row",
            row + 1,
            col + 1
        ))),
        EvalRow::Data(cells) => {
            if col >= cells.len() {
                Ok(0.0) // Missing cells treated as 0.
            } else {
                match &cells[col] {
                    CellValue::Number(n) => Ok(*n),
                    CellValue::Empty => Ok(0.0),
                    CellValue::Text(s) => parse_number(s).ok_or_else(|| {
                        TblfmError::Eval(format!(
                            "cell @{}${} is not numeric: {s}",
                            row + 1,
                            col + 1
                        ))
                    }),
                }
            }
        }
    }
}

/// Collect numeric values from a range.
fn collect_range_values(range: &RangeRef, ctx: &EvalContext<'_>) -> Result<Vec<f64>, TblfmError> {
    let start_row = resolve_row(&range.start_row, ctx.table, ctx.current_row)?;
    let end_row = resolve_row(&range.end_row, ctx.table, ctx.current_row)?;
    let start_col = resolve_col(&range.start_col, ctx.table, ctx.constants)?;
    let end_col = resolve_col(&range.end_col, ctx.table, ctx.constants)?;

    let r_lo = start_row.min(end_row);
    let r_hi = start_row.max(end_row);
    let c_lo = start_col.min(end_col);
    let c_hi = start_col.max(end_col);

    let mut values = Vec::new();
    for row in &ctx.table.rows[r_lo..=r_hi] {
        if let EvalRow::Data(cells) = row {
            let end = (c_hi + 1).min(cells.len());
            if c_lo < end {
                for cell in &cells[c_lo..end] {
                    if let Some(n) = cell.as_number() {
                        values.push(n);
                    }
                }
            }
        }
    }

    Ok(values)
}

/// Evaluate a function call.
fn eval_function(name: &str, args: &[Expr], ctx: &EvalContext<'_>) -> Result<f64, TblfmError> {
    match name {
        "vsum" => {
            let values = collect_fn_range_values(args, ctx)?;
            Ok(values.iter().sum())
        }
        "vmean" => {
            let values = collect_fn_range_values(args, ctx)?;
            if values.is_empty() {
                Ok(0.0)
            } else {
                Ok(values.iter().sum::<f64>() / values.len() as f64)
            }
        }
        "vmin" => {
            let values = collect_fn_range_values(args, ctx)?;
            values
                .iter()
                .copied()
                .reduce(f64::min)
                .ok_or_else(|| TblfmError::Eval("vmin on empty range".to_string()))
        }
        "vmax" => {
            let values = collect_fn_range_values(args, ctx)?;
            values
                .iter()
                .copied()
                .reduce(f64::max)
                .ok_or_else(|| TblfmError::Eval("vmax on empty range".to_string()))
        }
        "vcount" => {
            let values = collect_fn_range_values(args, ctx)?;
            Ok(values.len() as f64)
        }
        "abs" => scalar(name, args, ctx, f64::abs),
        "round" => scalar(name, args, ctx, f64::round),
        "ceil" => scalar(name, args, ctx, f64::ceil),
        "floor" => scalar(name, args, ctx, f64::floor),
        _ => Err(TblfmError::RequiresEmacs(format!(
            "unsupported function: {name}"
        ))),
    }
}

/// Applies a single-argument math function after validating its arity.
fn scalar(
    name: &str,
    args: &[Expr],
    ctx: &EvalContext<'_>,
    op: fn(f64) -> f64,
) -> Result<f64, TblfmError> {
    let [arg] = args else {
        return Err(TblfmError::Eval(format!("{name}() expects 1 argument")));
    };
    eval_expr(arg, ctx).map(op)
}

/// Collect range values for aggregate functions.
fn collect_fn_range_values(args: &[Expr], ctx: &EvalContext<'_>) -> Result<Vec<f64>, TblfmError> {
    if args.len() != 1 {
        return Err(TblfmError::Eval(
            "aggregate function expects 1 range argument".to_string(),
        ));
    }
    match &args[0] {
        Expr::Range(range) => collect_range_values(range, ctx),
        // If a single cell ref is passed, return its value.
        other => {
            let val = eval_expr(other, ctx)?;
            Ok(vec![val])
        }
    }
}
