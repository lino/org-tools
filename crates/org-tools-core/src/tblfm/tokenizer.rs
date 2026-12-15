// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Splits arithmetic expressions into formula tokens.

use super::TblfmError;

/// Represents one lexical unit of an Org formula.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Token {
    /// Holds a literal number.
    Number(f64),
    /// Holds a single cell reference.
    CellRef(String),
    /// Holds the endpoints of a range.
    Range(String, String),
    /// Names a function or constant.
    Ident(String),
    /// Opens a group.
    LParen,
    /// Closes a group.
    RParen,
    /// Separates arguments.
    Comma,
    /// Adds two operands.
    Plus,
    /// Subtracts or negates an operand.
    Minus,
    /// Multiplies two operands.
    Star,
    /// Divides two operands.
    Slash,
    /// Computes a remainder.
    Percent,
}

/// Recognizes one punctuation or arithmetic token.
fn symbol(ch: char) -> Result<Token, TblfmError> {
    match ch {
        '(' => Ok(Token::LParen),
        ')' => Ok(Token::RParen),
        ',' => Ok(Token::Comma),
        '+' => Ok(Token::Plus),
        '-' => Ok(Token::Minus),
        '*' => Ok(Token::Star),
        '/' => Ok(Token::Slash),
        '%' => Ok(Token::Percent),
        _ => Err(TblfmError::Parse(format!("unexpected character: '{ch}'"))),
    }
}

/// Reads a single reference or a pair separated by a range operator.
fn reference(chars: &[char], i: &mut usize) -> Token {
    let first = read_cell_ref(chars, i);
    if chars[*i..].starts_with(&['.', '.']) {
        *i += 2;
        Token::Range(first, read_cell_ref(chars, i))
    } else {
        Token::CellRef(first)
    }
}

/// Converts an expression into tokens for the recursive descent parser.
pub(super) fn tokenize_expr(s: &str) -> Result<Vec<Token>, TblfmError> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let start = i;
        let token = match chars[i] {
            ' ' | '\t' => {
                i += 1;
                continue;
            }
            '@' | '$' => reference(&chars, &mut i),
            c if c.is_ascii_digit() || (c == '-' && tokens.is_empty()) => {
                i += 1;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                    i += 1;
                }
                let text: String = chars[start..i].iter().collect();
                Token::Number(
                    text.parse()
                        .map_err(|_| TblfmError::Parse(format!("invalid number: {text}")))?,
                )
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                Token::Ident(chars[start..i].iter().collect())
            }
            c => {
                i += 1;
                symbol(c)?
            }
        };
        tokens.push(token);
    }
    Ok(tokens)
}

/// Read a cell reference from the character stream.
fn read_cell_ref(chars: &[char], i: &mut usize) -> String {
    let start = *i;
    // May start with @ and/or $.
    if *i < chars.len() && chars[*i] == '@' {
        *i += 1;
        // Row part: digits, >, <, I, V, X, +, -, #
        while *i < chars.len()
            && (chars[*i].is_ascii_alphanumeric()
                || matches!(chars[*i], '>' | '<' | '+' | '-' | '#'))
        {
            *i += 1;
        }
    }
    if *i < chars.len() && chars[*i] == '$' {
        *i += 1;
        // Column part: digits, >, <, alphanumeric, _
        while *i < chars.len()
            && (chars[*i].is_ascii_alphanumeric() || matches!(chars[*i], '>' | '<' | '_' | '#'))
        {
            *i += 1;
        }
    }
    chars[start..*i].iter().collect()
}
