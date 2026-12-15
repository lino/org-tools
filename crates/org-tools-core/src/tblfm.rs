// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Table formula (`#+TBLFM:`) parser and evaluator.
//!
//! Evaluates the subset of org-mode table formulas that can be computed
//! without Emacs Calc or Emacs Lisp. Supported: basic arithmetic (`+`, `-`,
//! `*`, `/`), aggregate functions (`vsum`, `vmean`, `vmin`, `vmax`, `vcount`),
//! math functions (`abs`, `round`, `ceil`, `floor`), cell references (`$N`,
//! `@R$C`), ranges (`@I..@II`), and named constants (`#+CONSTANTS:`).
//!
//! Spec: [§3.5 The Spreadsheet](https://orgmode.org/manual/The-Spreadsheet.html),
//! [§3.5.2 References](https://orgmode.org/manual/References.html)

use std::collections::HashMap;

mod calc;
mod eval;
mod parser;
#[cfg(test)]
mod tests;
mod tokenizer;

pub use calc::{calc_file, CalcResult};
pub use eval::{evaluate, EvalContext};
pub use parser::{parse_expr, parse_tblfm_line};

// region Table model

/// A table parsed for formula evaluation.
#[derive(Debug, Clone)]
pub struct EvalTable {
    /// Table rows in document order (data and separator).
    pub rows: Vec<EvalRow>,
    /// Number of columns (max across all data rows).
    pub col_count: usize,
    /// Indices into `rows` that are separator rows (for @I, @II, etc.).
    pub separators: Vec<usize>,
}

/// A single row in the evaluation table.
#[derive(Debug, Clone)]
pub enum EvalRow {
    /// A horizontal rule / separator row.
    Separator,
    /// A data row with cell values.
    Data(Vec<CellValue>),
}

/// A cell value.
#[derive(Debug, Clone)]
pub enum CellValue {
    /// Numeric value.
    Number(f64),
    /// Non-numeric text.
    Text(String),
    /// Empty cell.
    Empty,
}

impl CellValue {
    /// Try to interpret as a number.
    pub fn as_number(&self) -> Option<f64> {
        match self {
            CellValue::Number(n) => Some(*n),
            CellValue::Text(s) => parse_number(s),
            CellValue::Empty => None,
        }
    }
}

/// Parse a string as a number, handling thousands separators and currency.
fn parse_number(s: &str) -> Option<f64> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Strip currency symbols and percent.
    let cleaned: String = trimmed
        .chars()
        .filter(|c| !matches!(c, '$' | '€' | '£' | '¥' | '%'))
        .collect();
    // Strip thousands separators (commas between digits).
    let no_commas: String = cleaned.replace(',', "");
    no_commas.trim().parse::<f64>().ok()
}

// endregion

// region Cell references

/// A row reference in a formula.
#[derive(Debug, Clone, PartialEq)]
pub enum RowRef {
    /// `@N` — absolute row (1-indexed, counting only data rows).
    Absolute(usize),
    /// `@>` — last data row.
    Last,
    /// `@<` — first data row.
    First,
    /// `@I`, `@II`, etc. — first data row after the Nth separator.
    HGroup(usize),
    /// `@-N`, `@+N` — relative to the current row.
    Relative(i32),
}

/// A column reference in a formula.
#[derive(Debug, Clone, PartialEq)]
pub enum ColRef {
    /// `$N` — absolute column (1-indexed).
    Absolute(usize),
    /// `$>` — last column.
    Last,
    /// `$<` — first column.
    First,
    /// `$name` — named constant or column header.
    Named(String),
}

/// A target specifying where to write a formula result.
#[derive(Debug, Clone, PartialEq)]
pub enum CellTarget {
    /// `@R$C` — single cell.
    Cell(RowRef, ColRef),
    /// `$C` — entire column (apply to each data row).
    Column(ColRef),
}

// endregion

// region Expression AST

/// A parsed expression from a TBLFM formula.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    /// Literal number.
    Number(f64),
    /// Cell reference: `@R$C`.
    CellRef(RowRef, ColRef),
    /// Range: `@R1$C1..@R2$C2`.
    Range(Box<RangeRef>),
    /// Binary operation.
    BinOp(Box<Expr>, Op, Box<Expr>),
    /// Unary negation.
    Neg(Box<Expr>),
    /// Function call: `vsum(...)`, `abs(...)`.
    FnCall(String, Vec<Expr>),
    /// Named constant from `#+CONSTANTS:`.
    Constant(String),
    /// Unsupported Emacs Lisp expression (triggers exit code 3).
    Elisp(String),
}

/// A range reference.
#[derive(Debug, Clone, PartialEq)]
pub struct RangeRef {
    /// Start row.
    pub start_row: RowRef,
    /// Start column.
    pub start_col: ColRef,
    /// End row.
    pub end_row: RowRef,
    /// End column.
    pub end_col: ColRef,
}

/// Binary operator.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op {
    /// `+`.
    Add,
    /// `-`.
    Sub,
    /// `*`.
    Mul,
    /// `/`.
    Div,
    /// `%`.
    Mod,
}

/// A parsed TBLFM assignment.
#[derive(Debug, Clone)]
pub struct Assignment {
    /// Where to write the result.
    pub target: CellTarget,
    /// The expression to evaluate.
    pub expr: Expr,
}

// endregion

// region Errors

/// Error during formula parsing or evaluation.
#[derive(Debug, Clone, PartialEq)]
pub enum TblfmError {
    /// Syntax error in the formula.
    Parse(String),
    /// Formula uses unsupported Emacs features.
    RequiresEmacs(String),
    /// Runtime evaluation error (division by zero, invalid reference, etc.).
    Eval(String),
}

impl std::fmt::Display for TblfmError {
    /// Describes the parse, evaluation or compatibility error.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TblfmError::Parse(msg) => write!(f, "formula parse error: {msg}"),
            TblfmError::RequiresEmacs(msg) => write!(f, "requires Emacs: {msg}"),
            TblfmError::Eval(msg) => write!(f, "evaluation error: {msg}"),
        }
    }
}

// endregion

// region Table parsing (from org source text)

/// Parse table lines into an [`EvalTable`].
///
/// `lines` should be the raw text lines of the table (each starting with `|`).
pub fn parse_eval_table(lines: &[&str]) -> EvalTable {
    let mut rows = Vec::new();
    let mut separators = Vec::new();
    let mut max_cols = 0usize;

    for line in lines {
        let trimmed = line.trim();
        if is_separator(trimmed) {
            separators.push(rows.len());
            rows.push(EvalRow::Separator);
        } else {
            let cells = parse_data_cells(trimmed);
            max_cols = max_cols.max(cells.len());
            rows.push(EvalRow::Data(cells));
        }
    }

    EvalTable {
        rows,
        col_count: max_cols,
        separators,
    }
}

/// Identifies a horizontal separator in a table.
fn is_separator(line: &str) -> bool {
    if !line.starts_with('|') {
        return false;
    }
    let inner = line.trim_start_matches('|').trim_end_matches('|');
    !inner.is_empty()
        && inner
            .chars()
            .all(|c| c == '-' || c == '+' || c == '|' || c == ' ')
        && inner.contains('-')
}

/// Parses a row into typed cells for arithmetic.
fn parse_data_cells(line: &str) -> Vec<CellValue> {
    let inner = line.strip_prefix('|').unwrap_or(line);
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    inner
        .split('|')
        .map(|cell| {
            let trimmed = cell.trim();
            if trimmed.is_empty() {
                CellValue::Empty
            } else if let Some(n) = parse_number(trimmed) {
                CellValue::Number(n)
            } else {
                CellValue::Text(trimmed.to_string())
            }
        })
        .collect()
}
// endregion
