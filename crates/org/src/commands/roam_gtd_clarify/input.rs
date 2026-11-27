// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Input parsing for `org roam gtd clarify`: strict `--input` JSON and flag/stdin item builders.

use std::io::{IsTerminal, Read as _};

use org_tools_core::gtd_roam::ClarifyEdits;
use org_tools_core::property::parse_key_value_pairs;

use super::model::*;
use super::RoamGtdClarifyArgs;
use crate::commands::update::read_stdin_targets;

/// Reads the raw JSON request text from a file or stdin.
pub(super) fn read_input_text(input: &str) -> Result<String, String> {
    if input == STDIN_MARKER {
        let mut buf = String::new();
        std::io::stdin()
            .lock()
            .read_to_string(&mut buf)
            .map_err(|e| format!("unable to read stdin: {e}"))?;
        return Ok(buf);
    }
    std::fs::read_to_string(input).map_err(|e| format!("unable to read input file '{input}': {e}"))
}

/// Converts a JSON item into a [`ClarifyItem`].
pub(super) fn item_from_json(raw: ClarifyItemJson) -> ClarifyItem {
    ClarifyItem {
        locator: raw.locator,
        edits: ClarifyEdits {
            state: raw.state,
            scheduled: raw.scheduled,
            deadline: raw.deadline,
            properties: raw.properties.into_iter().collect(),
        },
        to: raw.to,
        as_root: raw.as_root,
    }
}

/// Strictly parses the `--input` request into items.
pub(super) fn parse_request(raw: &str) -> Result<Vec<ClarifyItem>, String> {
    let parsed: ClarifyRequestJson =
        serde_json::from_str(raw).map_err(|e| format!("invalid clarify JSON input: {e}"))?;
    if parsed.items.is_empty() {
        return Err("clarify request must contain at least one item".to_string());
    }
    Ok(parsed.items.into_iter().map(item_from_json).collect())
}

/// Builds one item per locator sharing the edits given on the command line.
pub(super) fn items_from_flags(args: &RoamGtdClarifyArgs) -> Result<Vec<ClarifyItem>, String> {
    let locators = match &args.locator {
        Some(loc) => vec![loc.clone()],
        None if !std::io::stdin().is_terminal() => read_stdin_targets()?,
        None => Vec::new(),
    };
    if locators.is_empty() {
        return Err("missing locator (specify <LOCATOR>, --input, or pipe locators)".to_string());
    }
    let edits = ClarifyEdits {
        state: args.state.clone(),
        scheduled: args.scheduled.clone(),
        deadline: args.deadline.clone(),
        properties: parse_key_value_pairs(&args.property)?,
    };
    Ok(locators
        .into_iter()
        .map(|locator| ClarifyItem {
            locator,
            edits: edits.clone(),
            to: args.to.clone(),
            as_root: args.as_root,
        })
        .collect())
}

/// Builds the item list from `--input` or from flags and locators.
pub(super) fn build_items(args: &RoamGtdClarifyArgs) -> Result<Vec<ClarifyItem>, String> {
    match &args.input {
        Some(input) => parse_request(&read_input_text(input)?),
        None => items_from_flags(args),
    }
}
