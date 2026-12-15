// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Parses references, assignments and formula expressions.

use super::tokenizer::{tokenize_expr, Token};
use super::*;

/// Parse a row reference like `@2`, `@>`, `@I`, `@-1`.
fn parse_row_ref(s: &str) -> Result<RowRef, TblfmError> {
    let s = s.trim();
    match s {
        ">" => Ok(RowRef::Last),
        "<" => Ok(RowRef::First),
        "#" => Ok(RowRef::Relative(0)), // Current row.
        _ => {
            // Roman numeral hgroup references.
            if s.chars().all(|c| c == 'I' || c == 'V' || c == 'X') && !s.is_empty() {
                let n = parse_roman(s);
                return Ok(RowRef::HGroup(n));
            }
            // Relative: -1, +2.
            if s.starts_with('-') || s.starts_with('+') {
                return s
                    .parse::<i32>()
                    .map(RowRef::Relative)
                    .map_err(|_| TblfmError::Parse(format!("invalid relative row: @{s}")));
            }
            // Absolute.
            s.parse::<usize>()
                .map(RowRef::Absolute)
                .map_err(|_| TblfmError::Parse(format!("invalid row reference: @{s}")))
        }
    }
}

/// Parse a column reference like `$1`, `$>`, `$name`.
fn parse_col_ref(s: &str) -> Result<ColRef, TblfmError> {
    let s = s.trim();
    match s {
        ">" => Ok(ColRef::Last),
        "<" => Ok(ColRef::First),
        "#" => Ok(ColRef::Absolute(0)), // Column counter (context-dependent).
        _ => {
            if let Ok(n) = s.parse::<usize>() {
                Ok(ColRef::Absolute(n))
            } else {
                Ok(ColRef::Named(s.to_string()))
            }
        }
    }
}

/// Parse a simple Roman numeral (I, II, III, IV, V, etc.).
pub(super) fn parse_roman(s: &str) -> usize {
    let mut total = 0;
    let mut prev = 0;
    for ch in s.chars().rev() {
        let val = match ch {
            'I' => 1,
            'V' => 5,
            'X' => 10,
            _ => 0,
        };
        if val < prev {
            total -= val;
        } else {
            total += val;
        }
        prev = val;
    }
    total
}

/// Parse a cell reference from a formula token.
///
/// Formats: `@R$C`, `$C`, `@R`.
pub(super) fn parse_cell_ref(s: &str) -> Result<(Option<RowRef>, Option<ColRef>), TblfmError> {
    if let Some(rest) = s.strip_prefix('@') {
        if let Some(dollar_pos) = rest.find('$') {
            let row_part = &rest[..dollar_pos];
            let col_part = &rest[dollar_pos + 1..];
            Ok((
                Some(parse_row_ref(row_part)?),
                Some(parse_col_ref(col_part)?),
            ))
        } else {
            Ok((Some(parse_row_ref(rest)?), None))
        }
    } else if let Some(rest) = s.strip_prefix('$') {
        Ok((None, Some(parse_col_ref(rest)?)))
    } else {
        Err(TblfmError::Parse(format!("expected cell reference: {s}")))
    }
}

// ---------------------------------------------------------------------------
// Formula parser
// ---------------------------------------------------------------------------

/// Parse a TBLFM line into assignments.
///
/// A TBLFM line has the form: `TARGET=EXPR[::TARGET=EXPR...]`
pub fn parse_tblfm_line(line: &str) -> Result<Vec<Assignment>, TblfmError> {
    let formulas = line.split("::");
    let mut assignments = Vec::new();

    for formula in formulas {
        let formula = formula.trim();
        if formula.is_empty() {
            continue;
        }

        let eq_pos = formula
            .find('=')
            .ok_or_else(|| TblfmError::Parse(format!("missing '=' in formula: {formula}")))?;

        let target_str = formula[..eq_pos].trim();
        let expr_str = formula[eq_pos + 1..].trim();

        // Strip format specifiers (;%.2f etc.) from expression.
        let expr_str = strip_format_spec(expr_str);

        let target = parse_target(target_str)?;
        let expr = parse_expr(expr_str)?;
        assignments.push(Assignment { target, expr });
    }

    Ok(assignments)
}

/// Strip format specifiers (`;%...` or `;N` at end of expression).
fn strip_format_spec(s: &str) -> &str {
    // Format specs follow the last `;` not inside parens.
    let mut depth = 0i32;
    let mut last_semi = None;
    for (i, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            ';' if depth == 0 => last_semi = Some(i),
            _ => {}
        }
    }
    match last_semi {
        Some(i) => s[..i].trim(),
        None => s,
    }
}

/// Parse a target like `$3`, `@2$4`, `@>$4`.
fn parse_target(s: &str) -> Result<CellTarget, TblfmError> {
    let (row, col) = parse_cell_ref(s)?;
    match (row, col) {
        (Some(r), Some(c)) => Ok(CellTarget::Cell(r, c)),
        (None, Some(c)) => Ok(CellTarget::Column(c)),
        _ => Err(TblfmError::Parse(format!("invalid target: {s}"))),
    }
}

/// Parse an expression string into an [`Expr`] AST.
pub fn parse_expr(s: &str) -> Result<Expr, TblfmError> {
    let s = s.trim();
    if s.is_empty() {
        return Err(TblfmError::Parse("empty expression".to_string()));
    }

    // Check for unsupported Emacs Lisp.
    if s.starts_with("lisp:") || s.starts_with("'(") {
        return Ok(Expr::Elisp(s.to_string()));
    }

    let tokens = tokenize_expr(s)?;
    let (expr, rest) = parse_additive(&tokens)?;
    if !rest.is_empty() {
        return Err(TblfmError::Parse(format!(
            "unexpected tokens after expression: {:?}",
            rest
        )));
    }
    Ok(expr)
}

// -- Recursive descent parser --

/// Parses addition and subtraction from left to right.
fn parse_additive(tokens: &[Token]) -> Result<(Expr, &[Token]), TblfmError> {
    let (mut left, mut rest) = parse_multiplicative(tokens)?;

    loop {
        match rest.first() {
            Some(Token::Plus) => {
                let (right, new_rest) = parse_multiplicative(&rest[1..])?;
                left = Expr::BinOp(Box::new(left), Op::Add, Box::new(right));
                rest = new_rest;
            }
            Some(Token::Minus) => {
                let (right, new_rest) = parse_multiplicative(&rest[1..])?;
                left = Expr::BinOp(Box::new(left), Op::Sub, Box::new(right));
                rest = new_rest;
            }
            _ => break,
        }
    }

    Ok((left, rest))
}

/// Parses multiplication, division and remainder operations.
fn parse_multiplicative(tokens: &[Token]) -> Result<(Expr, &[Token]), TblfmError> {
    let (mut left, mut rest) = parse_unary(tokens)?;

    loop {
        match rest.first() {
            Some(Token::Star) => {
                let (right, new_rest) = parse_unary(&rest[1..])?;
                left = Expr::BinOp(Box::new(left), Op::Mul, Box::new(right));
                rest = new_rest;
            }
            Some(Token::Slash) => {
                let (right, new_rest) = parse_unary(&rest[1..])?;
                left = Expr::BinOp(Box::new(left), Op::Div, Box::new(right));
                rest = new_rest;
            }
            Some(Token::Percent) => {
                let (right, new_rest) = parse_unary(&rest[1..])?;
                left = Expr::BinOp(Box::new(left), Op::Mod, Box::new(right));
                rest = new_rest;
            }
            _ => break,
        }
    }

    Ok((left, rest))
}

/// Parses a negated value or a primary expression.
fn parse_unary(tokens: &[Token]) -> Result<(Expr, &[Token]), TblfmError> {
    if matches!(tokens.first(), Some(Token::Minus)) {
        let (inner, rest) = parse_atom(&tokens[1..])?;
        return Ok((Expr::Neg(Box::new(inner)), rest));
    }
    parse_atom(tokens)
}

/// Parses one literal, reference, function call or grouped expression.
fn parse_atom(tokens: &[Token]) -> Result<(Expr, &[Token]), TblfmError> {
    match tokens.first() {
        Some(Token::Number(n)) => Ok((Expr::Number(*n), &tokens[1..])),
        Some(Token::CellRef(r)) => {
            let (row, col) = parse_cell_ref(r)?;
            match (row, col) {
                (Some(r), Some(c)) => Ok((Expr::CellRef(r, c), &tokens[1..])),
                (None, Some(c)) => {
                    // Column-only ref like $3 — row determined by context.
                    Ok((Expr::CellRef(RowRef::Relative(0), c), &tokens[1..]))
                }
                _ => Err(TblfmError::Parse(format!("incomplete cell reference: {r}"))),
            }
        }
        Some(Token::Range(r1, r2)) => {
            let (sr, sc) = parse_cell_ref(r1)?;
            let (er, ec) = parse_cell_ref(r2)?;
            Ok((
                Expr::Range(Box::new(RangeRef {
                    start_row: sr.unwrap_or(RowRef::First),
                    start_col: sc.unwrap_or(ColRef::First),
                    end_row: er.unwrap_or(RowRef::Last),
                    end_col: ec.unwrap_or(ColRef::Last),
                })),
                &tokens[1..],
            ))
        }
        Some(Token::Ident(name)) if tokens.get(1) == Some(&Token::LParen) => {
            parse_call(name, &tokens[2..])
        }
        Some(Token::Ident(name)) => Ok((Expr::Constant(name.clone()), &tokens[1..])),
        Some(Token::LParen) => {
            let (inner, rest) = parse_additive(&tokens[1..])?;
            if rest.first() != Some(&Token::RParen) {
                return Err(TblfmError::Parse("missing ')'".to_string()));
            }
            Ok((inner, &rest[1..]))
        }
        Some(tok) => Err(TblfmError::Parse(format!("unexpected token: {tok:?}"))),
        None => Err(TblfmError::Parse(
            "unexpected end of expression".to_string(),
        )),
    }
}

/// Parses a comma-separated argument list and classifies unsupported functions.
fn parse_call<'a>(name: &str, mut rest: &'a [Token]) -> Result<(Expr, &'a [Token]), TblfmError> {
    let mut args = Vec::new();
    if rest.first() != Some(&Token::RParen) {
        loop {
            let (arg, tail) = parse_additive(rest)?;
            args.push(arg);
            rest = tail;
            if rest.first() != Some(&Token::Comma) {
                break;
            }
            rest = &rest[1..];
        }
    }
    let Some(tail) = rest.strip_prefix(&[Token::RParen]) else {
        return Err(TblfmError::Parse(format!(
            "missing ')' in function call: {name}"
        )));
    };
    let supported = [
        "vsum", "vmean", "vmin", "vmax", "vcount", "abs", "round", "ceil", "floor",
    ];
    if supported.contains(&name) {
        Ok((Expr::FnCall(name.to_owned(), args), tail))
    } else {
        Ok((Expr::Elisp(format!("{name}(...)")), tail))
    }
}
