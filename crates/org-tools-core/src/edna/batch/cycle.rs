// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Combined-graph `:BLOCKER:` cycle detection for `org update dep batch`.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;

use crate::document::OrgDocument;
use crate::edna::eval::EdnaContext;
use crate::edna::graph::{collect_resolved_targets, GraphNode};
use crate::edna::parser::parse_edna;
use crate::files::canonicalize_clean;
use crate::source::SourceFile;

use super::plan::ResolvedEdge;
use super::resolve::{EndpointKey, WorkspaceSnapshot};
use super::stage::StagedFile;
use super::{BatchDiagnostic, ERR_DEPENDENCY_CYCLE};

/// Validates that the combined workspace `:BLOCKER:` graph contains no cycles involving proposed edges.
pub(crate) fn validate_combined_cycles(
    snapshot: &WorkspaceSnapshot,
    staged: &BTreeMap<PathBuf, StagedFile>,
    resolved_edges: &[ResolvedEdge],
    diagnostics: &mut Vec<BatchDiagnostic>,
) {
    let docs: Vec<OrgDocument> = staged
        .iter()
        .map(|(path, sf)| {
            OrgDocument::from_source(&SourceFile::new(path.clone(), sf.current_content.clone()))
        })
        .collect();
    let doc_refs: Vec<&OrgDocument> = docs.iter().collect();
    let adj = build_combined_adjacency(&doc_refs);

    for edge in resolved_edges {
        let blocker_node = GraphNode {
            file: edge.blocker_key.file.clone(),
            entry_idx: edge.blocker_key.entry_idx,
        };
        let blocked_node = GraphNode {
            file: edge.blocked_key.file.clone(),
            entry_idx: edge.blocked_key.entry_idx,
        };
        if let Some(mut path) = shortest_path(&adj, &blocker_node, &blocked_node) {
            path.insert(0, blocked_node);
            let locators: Vec<String> = path
                .iter()
                .map(|n| {
                    snapshot.actionable_locator(&EndpointKey {
                        file: n.file.clone(),
                        entry_idx: n.entry_idx,
                    })
                })
                .collect();
            diagnostics.push(BatchDiagnostic {
                code: ERR_DEPENDENCY_CYCLE.to_string(),
                message: format!(
                    "edges[{}] introduces a circular :BLOCKER: cycle: {}",
                    edge.edge_index,
                    locators.join(" -> ")
                ),
                edge_index: Some(edge.edge_index),
                endpoint_role: None,
                locator: Some(edge.blocked_raw.clone()),
                workspace: Some(snapshot.root.display().to_string()),
                cycle_path: Some(locators),
            });
            break;
        }
    }
}

/// Builds the directed `dependent -> [blocker, ...]` adjacency map across `all_docs`.
fn build_combined_adjacency(all_docs: &[&OrgDocument]) -> HashMap<GraphNode, Vec<GraphNode>> {
    let mut edges: HashMap<GraphNode, Vec<GraphNode>> = HashMap::new();
    for &doc in all_docs {
        for idx in 0..doc.entries.len() {
            let Some(raw_blocker) = doc.property(idx, "BLOCKER") else {
                continue;
            };
            let (exprs, _) = parse_edna(raw_blocker);
            if exprs.is_empty() {
                continue;
            }
            let ctx = EdnaContext {
                all_docs,
                doc,
                entry_idx: idx,
            };
            let src_node = GraphNode::from_doc(doc, idx);
            let entry_adj = edges.entry(src_node).or_default();
            for target in collect_resolved_targets(&exprs, &ctx) {
                let file = canonicalize_clean(&target.file).unwrap_or_else(|_| target.file.clone());
                let dst = GraphNode {
                    file,
                    entry_idx: target.entry_idx,
                };
                if !entry_adj.contains(&dst) {
                    entry_adj.push(dst);
                }
            }
        }
    }
    edges
}

/// Finds the shortest non-empty directed path from `start` to `goal` in `edges`.
fn shortest_path(
    edges: &HashMap<GraphNode, Vec<GraphNode>>,
    start: &GraphNode,
    goal: &GraphNode,
) -> Option<Vec<GraphNode>> {
    let first = edges.get(start)?;
    let mut queue = VecDeque::new();
    let mut parent: HashMap<GraphNode, GraphNode> = HashMap::new();
    let mut visited: HashSet<GraphNode> = HashSet::new();

    for next in first {
        if next == goal {
            return Some(vec![start.clone(), goal.clone()]);
        }
        if visited.insert(next.clone()) {
            parent.insert(next.clone(), start.clone());
            queue.push_back(next.clone());
        }
    }
    while let Some(curr) = queue.pop_front() {
        let Some(neighbors) = edges.get(&curr) else {
            continue;
        };
        for next in neighbors {
            if next == goal {
                return Some(unwind_bfs_path(start, curr, goal, &parent));
            }
            if visited.insert(next.clone()) {
                parent.insert(next.clone(), curr.clone());
                queue.push_back(next.clone());
            }
        }
    }
    None
}

/// Reconstructs the shortest BFS path `start -> ... -> curr -> goal`.
fn unwind_bfs_path(
    start: &GraphNode,
    curr: GraphNode,
    goal: &GraphNode,
    parent: &HashMap<GraphNode, GraphNode>,
) -> Vec<GraphNode> {
    let mut chain = vec![goal.clone(), curr.clone()];
    let mut walk = curr;
    while let Some(prev) = parent.get(&walk) {
        chain.push(prev.clone());
        if prev == start {
            break;
        }
        walk = prev.clone();
    }
    chain.reverse();
    chain
}
