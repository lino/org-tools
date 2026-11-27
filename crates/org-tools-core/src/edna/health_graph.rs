// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! State-independent `:BLOCKER:` graph for the dependency-health audit: cycle
//! components (iterative Tarjan) and reciprocal `:TRIGGER:` checks.
//!
//! Edges come from the same finder resolver as blocked-task evaluation, so a cycle
//! is reported even when every member is already completed.
//!
//! Spec: <https://www.nongnu.org/org-edna-el/>

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::Path;

use crate::document::OrgDocument;
use crate::locator::{locator_for_entry, FILE_NODE_ENTRY_INDEX};

use super::eval::EdnaContext;
use super::explain::CYCLE_ARROW;
use super::graph::collect_resolved_targets;
use super::health::{anchor_for, HealthFinding, HealthKind, BLOCKER_PROPERTY, TRIGGER_PROPERTY};
use super::parser::parse_edna;

/// `(document index, entry index)` identity of a graph node.
pub(super) type Node = (usize, usize);

// region Graph

/// Blocker adjacency (`dependent -> [blocker, ...]`) over every workspace entry.
pub(super) struct Graph<'a> {
    /// Documents backing the node indices.
    docs: &'a [&'a OrgDocument],
    /// Document index by file path.
    by_file: HashMap<&'a Path, usize>,
    /// Sorted, deduplicated blocker edges per dependent entry.
    edges: BTreeMap<Node, Vec<Node>>,
}

impl<'a> Graph<'a> {
    /// Builds the blocker graph across `docs`.
    pub(super) fn build(docs: &'a [&'a OrgDocument]) -> Self {
        let by_file = docs
            .iter()
            .enumerate()
            .map(|(i, d)| (d.file.as_path(), i))
            .collect();
        let mut graph = Self {
            docs,
            by_file,
            edges: BTreeMap::new(),
        };
        for (doc_idx, doc) in docs.iter().enumerate() {
            for entry_idx in 0..doc.entries.len() {
                let mut targets = graph.targets_of((doc_idx, entry_idx), BLOCKER_PROPERTY);
                if doc.property(entry_idx, BLOCKER_PROPERTY).is_some() {
                    targets.sort_unstable();
                    graph.edges.insert((doc_idx, entry_idx), targets);
                }
            }
        }
        graph
    }

    /// Resolves the entry targets of `node`'s `property` expression.
    fn targets_of(&self, node: Node, property: &str) -> Vec<Node> {
        let doc = self.docs[node.0];
        let Some(raw) = doc.property(node.1, property) else {
            return Vec::new();
        };
        let (exprs, _) = parse_edna(raw);
        let ctx = EdnaContext {
            all_docs: self.docs,
            doc,
            entry_idx: node.1,
        };
        collect_resolved_targets(&exprs, &ctx)
            .iter()
            .filter(|t| t.entry_idx != FILE_NODE_ENTRY_INDEX)
            .filter_map(|t| {
                let doc_idx = *self.by_file.get(t.file.as_path())?;
                Some((doc_idx, t.entry_idx))
            })
            .collect()
    }

    /// Returns the blocker successors of `node`.
    fn successors(&self, node: Node) -> &[Node] {
        self.edges.get(&node).map_or(&[][..], Vec::as_slice)
    }

    /// Returns the locator string of `node`.
    fn locator(&self, node: Node) -> String {
        locator_for_entry(self.docs[node.0], node.1).to_string()
    }
}

// endregion

// region Components

/// Iterative Tarjan strongly-connected-component search state.
struct Tarjan<'g> {
    /// Graph edges.
    edges: &'g BTreeMap<Node, Vec<Node>>,
    /// Next discovery index.
    counter: usize,
    /// Discovery index per visited node.
    index: HashMap<Node, usize>,
    /// Lowest reachable discovery index per node.
    low: HashMap<Node, usize>,
    /// Nodes of the component under construction.
    stack: Vec<Node>,
    /// Membership test for `stack`.
    on_stack: HashSet<Node>,
    /// Completed components.
    found: Vec<Vec<Node>>,
}

impl Tarjan<'_> {
    /// Marks `node` discovered.
    fn enter(&mut self, node: Node) {
        self.index.insert(node, self.counter);
        self.low.insert(node, self.counter);
        self.counter += 1;
        self.stack.push(node);
        self.on_stack.insert(node);
    }

    /// Lowers the low-link of `node` to at most `value`.
    fn lower(&mut self, node: Node, value: usize) {
        let low = self.low.entry(node).or_insert(value);
        *low = (*low).min(value);
    }

    /// Closes `node`, emitting its component when it is a component root.
    fn leave(&mut self, node: Node) {
        if self.low.get(&node) != self.index.get(&node) {
            return;
        }
        let mut component = Vec::new();
        while let Some(member) = self.stack.pop() {
            self.on_stack.remove(&member);
            component.push(member);
            if member == node {
                break;
            }
        }
        self.found.push(component);
    }

    /// Runs the depth-first search from `root` without recursion.
    fn run(&mut self, root: Node) {
        self.enter(root);
        let mut work = vec![(root, 0usize)];
        while let Some(&(node, next)) = work.last() {
            let successors = self.edges.get(&node).map_or(&[][..], Vec::as_slice);
            let Some(&child) = successors.get(next) else {
                work.pop();
                self.leave(node);
                if let Some(&(parent, _)) = work.last() {
                    let low = self.low.get(&node).copied().unwrap_or(usize::MAX);
                    self.lower(parent, low);
                }
                continue;
            };
            if let Some(top) = work.last_mut() {
                top.1 += 1;
            }
            if !self.index.contains_key(&child) {
                self.enter(child);
                work.push((child, 0));
            } else if self.on_stack.contains(&child) {
                let seen = self.index.get(&child).copied().unwrap_or(usize::MAX);
                self.lower(node, seen);
            }
        }
    }
}

impl Graph<'_> {
    /// Returns every strongly connected component of the blocker graph.
    fn components(&self) -> Vec<Vec<Node>> {
        let mut state = Tarjan {
            edges: &self.edges,
            counter: 0,
            index: HashMap::new(),
            low: HashMap::new(),
            stack: Vec::new(),
            on_stack: HashSet::new(),
            found: Vec::new(),
        };
        for &root in self.edges.keys() {
            if !state.index.contains_key(&root) {
                state.run(root);
            }
        }
        state.found
    }

    /// Finds the shortest closed walk from `start` back to `start` inside `members`.
    fn cycle_path(&self, start: Node, members: &HashSet<Node>) -> Vec<Node> {
        let mut parent: HashMap<Node, Node> = HashMap::new();
        let mut queue = VecDeque::from([start]);
        while let Some(current) = queue.pop_front() {
            for &next in self
                .successors(current)
                .iter()
                .filter(|n| members.contains(n))
            {
                if next == start {
                    return close_walk(start, current, &parent);
                }
                if let std::collections::hash_map::Entry::Vacant(slot) = parent.entry(next) {
                    slot.insert(current);
                    queue.push_back(next);
                }
            }
        }
        vec![start, start]
    }
}

/// Rebuilds `start -> ... -> last -> start` from BFS `parent` links.
fn close_walk(start: Node, last: Node, parent: &HashMap<Node, Node>) -> Vec<Node> {
    let mut walk = vec![last];
    while let Some(&current) = walk.last() {
        match parent.get(&current) {
            Some(&previous) if current != start => walk.push(previous),
            _ => break,
        }
    }
    walk.reverse();
    if walk.first() != Some(&start) {
        walk.insert(0, start);
    }
    walk.push(start);
    walk
}

// endregion

// region Findings

/// Reports one finding per blocker cycle having at least one in-scope member.
pub(super) fn cycle_findings(graph: &Graph<'_>, scope: &[bool]) -> Vec<HealthFinding> {
    let mut out = Vec::new();
    for mut component in graph.components() {
        component.sort_unstable();
        let looped = component.len() > 1 || graph.successors(component[0]).contains(&component[0]);
        let Some(&anchor) = component.iter().find(|n| scope[n.0]).filter(|_| looped) else {
            continue;
        };
        let members: HashSet<Node> = component.iter().copied().collect();
        let walk: Vec<String> = graph
            .cycle_path(anchor, &members)
            .into_iter()
            .map(|n| graph.locator(n))
            .collect();
        let at = anchor_for(graph.docs[anchor.0], anchor.1);
        let message = format!("dependency cycle among {} entries", component.len());
        let kind = HealthKind::Cycle;
        out.push(HealthFinding::at(
            kind,
            BLOCKER_PROPERTY,
            &at,
            message,
            walk.join(CYCLE_ARROW),
        ));
    }
    out
}

/// Reports in-scope blockers whose target has no `:TRIGGER:` resolving back to the dependent.
pub(super) fn reciprocal_findings(graph: &Graph<'_>, scope: &[bool]) -> Vec<HealthFinding> {
    let mut triggers: HashMap<Node, Vec<Node>> = HashMap::new();
    let mut out = Vec::new();
    for (&source, targets) in graph.edges.iter().filter(|(n, _)| scope[n.0]) {
        for &target in targets {
            let back = triggers
                .entry(target)
                .or_insert_with(|| graph.targets_of(target, TRIGGER_PROPERTY));
            if back.contains(&source) {
                continue;
            }
            let at = anchor_for(graph.docs[source.0], source.1);
            let blocker = graph.locator(target);
            let message = format!("blocker {blocker} has no :TRIGGER: back to this entry");
            out.push(HealthFinding::at(
                HealthKind::MissingReciprocal,
                BLOCKER_PROPERTY,
                &at,
                message,
                blocker,
            ));
        }
    }
    out
}

// endregion
