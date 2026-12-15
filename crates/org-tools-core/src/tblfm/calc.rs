// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Applies formulas to their original table cells without rewriting surrounding text.

use super::*;
use crate::rules::format::regions::{is_protected, protected_regions};

/// Result of evaluating all TBLFM formulas in a source file.
pub struct CalcResult {
    /// Updated source content.
    pub content: String,
    /// Number of cells updated.
    pub cells_updated: usize,
    /// Errors encountered (non-fatal — per-formula).
    pub errors: Vec<TblfmError>,
    /// Whether any formula requires Emacs.
    pub requires_emacs: bool,
}

/// Evaluates table formulas while preserving all lines outside their target cells.
pub fn calc_file(content: &str, constants: &HashMap<String, String>) -> CalcResult {
    let mut result = CalcResult {
        content: String::new(),
        cells_updated: 0,
        errors: Vec::new(),
        requires_emacs: false,
    };
    let protected = protected_regions(content);
    let mut lines: Vec<_> = content.split('\n').map(str::to_owned).collect();
    let mut i = 0;
    while i < lines.len() {
        if is_protected(i, &protected) || !lines[i].trim_start().starts_with('|') {
            i += 1;
            continue;
        }
        let start = i;
        while i < lines.len() && lines[i].trim_start().starts_with('|') {
            i += 1;
        }
        let end = i;
        while i < lines.len() && strip_tblfm_prefix(lines[i].trim()).is_some() {
            i += 1;
        }
        if end < i {
            let (before, formulas) = lines.split_at_mut(end);
            calculate_table(
                &mut before[start..],
                &formulas[..i - end],
                constants,
                &mut result,
            );
        }
    }
    result.content = lines.join("\n");
    result
}

/// Applies assignments in order so later formulas can reference earlier results.
fn calculate_table(
    lines: &mut [String],
    formulas: &[String],
    constants: &HashMap<String, String>,
    result: &mut CalcResult,
) {
    let raw: Vec<_> = lines.iter().map(String::as_str).collect();
    let mut table = parse_eval_table(&raw);
    for formula in formulas
        .iter()
        .filter_map(|line| strip_tblfm_prefix(line.trim()))
    {
        let assignments = match parse_tblfm_line(formula) {
            Ok(values) => values,
            Err(error) => {
                result.errors.push(error);
                continue;
            }
        };
        for assignment in assignments {
            match evaluate(&assignment, &table, constants) {
                Ok(updates) => {
                    for (row, col, value) in updates {
                        apply_cell_update(&mut table, row, col, &value);
                        replace_cell(&mut lines[row], col, &value);
                        result.cells_updated += 1;
                    }
                }
                Err(error) => {
                    result.requires_emacs |= matches!(error, TblfmError::RequiresEmacs(_));
                    result.errors.push(error);
                }
            }
        }
    }
}

/// Replaces the selected field, retaining its surrounding padding and all sibling fields.
fn replace_cell(line: &mut String, column: usize, value: &str) {
    let mut fields: Vec<_> = line.split('|').map(str::to_owned).collect();
    let index = column + 1;
    let trailing = line
        .trim_end()
        .ends_with('|')
        .then(|| fields.pop().unwrap());
    fields.resize_with(fields.len().max(index + 1), String::new);
    let field = &mut fields[index];
    let trimmed = field.trim();
    if trimmed.is_empty() {
        *field = format!(" {:>width$} ", value, width = field.len().saturating_sub(2));
    } else {
        let start = field.len() - field.trim_start().len();
        field.replace_range(start..start + trimmed.len(), value);
    }
    fields.extend(trailing);
    *line = fields.join("|");
}

/// Strip `#+TBLFM:` prefix (case-insensitive).
fn strip_tblfm_prefix(line: &str) -> Option<&str> {
    let lower = line.to_lowercase();
    if lower.starts_with("#+tblfm:") {
        Some(&line[8..])
    } else {
        None
    }
}

/// Apply a cell update to the eval table.
fn apply_cell_update(table: &mut EvalTable, row: usize, col: usize, value: &str) {
    if let EvalRow::Data(cells) = &mut table.rows[row] {
        // Extend cells if needed.
        while cells.len() <= col {
            cells.push(CellValue::Empty);
        }
        if let Some(n) = parse_number(value) {
            cells[col] = CellValue::Number(n);
        } else {
            cells[col] = CellValue::Text(value.to_string());
        }
    }
}
