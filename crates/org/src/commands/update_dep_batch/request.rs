// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Strict JSON request parsing for `org update dep batch`: optional new tasks
//! with request-local aliases, plus dependency edges referencing them.

use std::fs;
use std::io::Read as _;

use serde::Deserialize;

use org_tools_core::edna::batch::{
    BatchEdgeInput, BatchRequestInput, BatchTaskInput, DEFAULT_BATCH_TRIGGER_STATE,
    DEFAULT_TASK_KEYWORD,
};

/// Strict JSON request root payload for `org update dep batch`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchRequestJson {
    /// Optional stable identity that lets an exact retry reuse created tasks.
    #[serde(default)]
    request_id: Option<String>,
    /// Task headings to create under existing destinations.
    #[serde(default)]
    tasks: Vec<BatchTaskJson>,
    /// Dependency edges to validate and wire (endpoints may be `alias:<name>`).
    #[serde(default)]
    edges: Vec<BatchEdgeJson>,
}

/// Strict JSON task object within [`BatchRequestJson::tasks`].
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchTaskJson {
    /// Request-local alias referenced by edges as `alias:<name>`.
    alias: String,
    /// Heading locator of the existing parent the task is created under.
    destination: String,
    /// Heading title of the new task.
    title: String,
    /// TODO keyword of the new task (defaults to `"TODO"`).
    #[serde(default = "default_task_keyword")]
    keyword: String,
    /// Tags attached to the new heading.
    #[serde(default)]
    tags: Vec<String>,
    /// Optional caller-provided stable `:ID:` for retry-safe reuse.
    #[serde(default)]
    id: Option<String>,
}

/// Strict JSON edge object within [`BatchRequestJson::edges`].
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchEdgeJson {
    /// Heading locator (or `alias:<name>`) for the upstream prerequisite.
    blocker: String,
    /// Heading locator (or `alias:<name>`) for the downstream dependent.
    blocked: String,
    /// Optional downstream TODO state triggered on completion (defaults to `"NEXT"`).
    #[serde(default = "default_trigger_state")]
    trigger_state: String,
}

/// Returns the default trigger state (`"NEXT"`) for deserialized batch edges.
fn default_trigger_state() -> String {
    DEFAULT_BATCH_TRIGGER_STATE.to_string()
}

/// Returns the default TODO keyword (`"TODO"`) for deserialized batch tasks.
fn default_task_keyword() -> String {
    DEFAULT_TASK_KEYWORD.to_string()
}

/// Reads and strictly parses the JSON request from `--input <file|->`.
pub(super) fn read_batch_request(input: &str) -> Result<BatchRequestInput, String> {
    let raw = if input == "-" {
        let mut buf = String::new();
        std::io::stdin()
            .lock()
            .read_to_string(&mut buf)
            .map_err(|e| format!("unable to read stdin: {e}"))?;
        buf
    } else {
        fs::read_to_string(input)
            .map_err(|e| format!("unable to read input file '{input}': {e}"))?
    };
    let parsed: BatchRequestJson =
        serde_json::from_str(&raw).map_err(|e| format!("invalid batch JSON input: {e}"))?;
    Ok(BatchRequestInput {
        request_id: parsed.request_id,
        tasks: parsed.tasks.into_iter().map(into_task_input).collect(),
        edges: parsed.edges.into_iter().map(into_edge_input).collect(),
    })
}

/// Converts a parsed JSON task into the core [`BatchTaskInput`].
fn into_task_input(task: BatchTaskJson) -> BatchTaskInput {
    BatchTaskInput {
        alias: task.alias,
        destination: task.destination,
        title: task.title,
        keyword: task.keyword,
        tags: task.tags,
        id: task.id,
    }
}

/// Converts a parsed JSON edge into the core [`BatchEdgeInput`].
fn into_edge_input(edge: BatchEdgeJson) -> BatchEdgeInput {
    BatchEdgeInput {
        blocker: edge.blocker,
        blocked: edge.blocked,
        trigger_state: edge.trigger_state,
    }
}
