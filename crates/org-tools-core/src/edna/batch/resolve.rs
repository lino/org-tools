// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later
// fritz: allow-file-length=520 reason="Cohesive single-snapshot workspace loader and strict heading locator resolver"

//! Single-snapshot workspace loader and strict heading endpoint resolver for
//! `org update dep batch`.

use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};

use crate::document::OrgDocument;
use crate::files::{canonicalize_clean, collect_org_files};
use crate::locator::OrgLocator;
use crate::source::SourceFile;

use super::{
    workspace_rel_path, BatchDiagnostic, EndpointRole, ERR_AMBIGUOUS_ENDPOINT, ERR_DUPLICATE_ID,
    ERR_FILE_NODE_NOT_ALLOWED, ERR_INVALID_LOCATOR, ERR_OUTSIDE_WORKSPACE, ERR_UNRESOLVED_ENDPOINT,
};

// region Snapshot Types

/// Canonical identity of a resolved heading inside a [`WorkspaceSnapshot`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct EndpointKey {
    /// Canonical file path inside the workspace.
    pub(crate) file: PathBuf,
    /// Zero-based heading index in the original snapshot's [`OrgDocument::entries`].
    pub(crate) entry_idx: usize,
}

/// Single file captured in the immutable initial workspace snapshot.
pub(crate) struct SnapshotFile {
    /// Text read from disk, which commits verify is still current before replacing.
    pub(crate) origin: String,
    /// Working text, equal to `origin` unless created tasks were staged into it.
    pub(crate) content: String,
    /// Parsed [`OrgDocument`] built from `content`.
    pub(crate) doc: OrgDocument,
}

/// Immutable single-load snapshot of all `.org` files under `--workspace`.
pub(crate) struct WorkspaceSnapshot {
    /// Canonical workspace root directory.
    pub(crate) root: PathBuf,
    /// Canonical path -> snapshot file in deterministic sorted order.
    pub(crate) files: BTreeMap<PathBuf, SnapshotFile>,
    /// Lowercase `:ID:` value -> all matching `(file, optional heading idx)` locations.
    /// `None` entry index denotes a level-0 file `:ID:` node.
    pub(crate) id_index: HashMap<String, Vec<(PathBuf, Option<usize>)>>,
}

/// Context passed when building an endpoint resolution diagnostic.
pub(crate) struct EndpointCtx<'a> {
    /// Request field path quoted in diagnostics (for example `edges[1].blocker`).
    pub(crate) field: String,
    /// Zero-based edge index when the endpoint belongs to an edge.
    pub(crate) edge_index: Option<usize>,
    /// Endpoint role when the endpoint belongs to an edge.
    pub(crate) role: Option<EndpointRole>,
    /// Original raw locator string.
    pub(crate) raw: &'a str,
}

impl<'a> EndpointCtx<'a> {
    /// Builds the context for the `role` endpoint of `edges[edge_index]`.
    pub(crate) fn edge(edge_index: usize, role: EndpointRole, raw: &'a str) -> Self {
        Self {
            field: format!("edges[{edge_index}].{}", role.field_name()),
            edge_index: Some(edge_index),
            role: Some(role),
            raw,
        }
    }

    /// Builds the context for the `destination` of `tasks[task_index]`.
    pub(crate) fn task_destination(task_index: usize, raw: &'a str) -> Self {
        Self {
            field: format!("tasks[{task_index}].destination"),
            edge_index: None,
            role: None,
            raw,
        }
    }
}

// endregion

// region Snapshot Construction

impl WorkspaceSnapshot {
    /// Loads every `.org` file under `workspace` once into an indexed snapshot.
    pub(crate) fn load(workspace: &Path) -> Result<Self, String> {
        let root = canonicalize_clean(workspace)
            .map_err(|e| format!("unable to resolve workspace {}: {e}", workspace.display()))?;
        if !root.is_dir() {
            return Err(format!("workspace is not a directory: {}", root.display()));
        }
        let paths = collect_org_files(std::slice::from_ref(&root));
        let mut files = BTreeMap::new();
        let mut id_index: HashMap<String, Vec<(PathBuf, Option<usize>)>> = HashMap::new();

        for path in paths {
            let canon = canonicalize_clean(&path).unwrap_or(path);
            let Ok(content) = std::fs::read_to_string(&canon) else {
                continue;
            };
            let doc = OrgDocument::from_source(&SourceFile::new(canon.clone(), content.clone()));
            index_document_ids(&canon, &doc, &mut id_index);
            files.insert(
                canon,
                SnapshotFile {
                    origin: content.clone(),
                    content,
                    doc,
                },
            );
        }

        Ok(Self {
            root,
            files,
            id_index,
        })
    }

    /// Returns the existing `:ID:` property of heading `key`, if present and non-empty.
    pub(crate) fn existing_id(&self, key: &EndpointKey) -> Option<String> {
        let sf = self.files.get(&key.file)?;
        sf.doc
            .property(key.entry_idx, "ID")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    /// Formats an actionable heading locator (`<rel_file>::*/<outline_path>`) for `key`.
    pub(crate) fn actionable_locator(&self, key: &EndpointKey) -> String {
        let rel = workspace_rel_path(&self.root, &key.file);
        let Some(sf) = self.files.get(&key.file) else {
            return rel;
        };
        let olp = sf.doc.outline_path(key.entry_idx);
        if olp.is_empty() {
            let line = sf
                .doc
                .entries
                .get(key.entry_idx)
                .map_or(1, |e| e.heading_line);
            format!("{rel}::{line}")
        } else {
            format!("{rel}::*/{}", olp.join("/"))
        }
    }

    /// Returns the original 1-based heading line number of `key`.
    pub(crate) fn original_line(&self, key: &EndpointKey) -> usize {
        self.files
            .get(&key.file)
            .and_then(|sf| sf.doc.entries.get(key.entry_idx))
            .map_or(1, |e| e.heading_line)
    }

    /// Resolves a raw endpoint locator strictly within this snapshot.
    pub(crate) fn resolve_endpoint(
        &self,
        ctx: &EndpointCtx<'_>,
    ) -> Result<EndpointKey, Box<BatchDiagnostic>> {
        let parsed = OrgLocator::parse(ctx.raw).map_err(|e| {
            self.make_diag(
                ctx,
                ERR_INVALID_LOCATOR,
                format!("{} has invalid locator '{}': {e}", ctx.field, ctx.raw),
            )
        })?;

        let key = match parsed {
            OrgLocator::Id(ref id) => self.resolve_id(ctx, id)?,
            OrgLocator::CustomId {
                ref file,
                ref custom_id,
            } => self.resolve_custom_id(ctx, file, custom_id)?,
            OrgLocator::OutlinePath { ref file, ref path } => {
                self.resolve_outline_path(ctx, file, path)?
            }
            OrgLocator::LineRef { ref file, line } => self.resolve_line_ref(ctx, file, line)?,
        };

        self.verify_heading_id_unique(ctx, &key)?;
        Ok(key)
    }
}

/// Indexes all file-level and heading `:ID:` values in `doc` into `id_index`.
pub(crate) fn index_document_ids(
    file: &Path,
    doc: &OrgDocument,
    id_index: &mut HashMap<String, Vec<(PathBuf, Option<usize>)>>,
) {
    if let Some(fid) = doc.file_id().map(str::trim).filter(|s| !s.is_empty()) {
        id_index
            .entry(fid.to_lowercase())
            .or_default()
            .push((file.to_path_buf(), None));
    }
    for idx in 0..doc.entries.len() {
        if let Some(id) = doc
            .property(idx, "ID")
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            id_index
                .entry(id.to_lowercase())
                .or_default()
                .push((file.to_path_buf(), Some(idx)));
        }
    }
}

// endregion

// region Strict Locator Resolvers

impl WorkspaceSnapshot {
    /// Resolves an `id:<uuid>` locator, rejecting missing, duplicate, or file-level matches.
    fn resolve_id(
        &self,
        ctx: &EndpointCtx<'_>,
        id: &str,
    ) -> Result<EndpointKey, Box<BatchDiagnostic>> {
        let matches = self
            .id_index
            .get(&id.to_lowercase())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if matches.is_empty() {
            return Err(self.make_diag(
                ctx,
                ERR_UNRESOLVED_ENDPOINT,
                format!(
                    "{} unresolved locator '{}' in workspace {}",
                    ctx.field,
                    ctx.raw,
                    self.root.display()
                ),
            ));
        }
        if matches.len() > 1 {
            return Err(self.make_diag(
                ctx,
                ERR_DUPLICATE_ID,
                format!(
                    "{} matched duplicate :ID: '{}' ({} occurrences) in workspace {}",
                    ctx.field,
                    id,
                    matches.len(),
                    self.root.display()
                ),
            ));
        }
        let (file, entry_opt) = &matches[0];
        let Some(entry_idx) = *entry_opt else {
            return Err(self.make_diag(
                ctx,
                ERR_FILE_NODE_NOT_ALLOWED,
                format!(
                    "{} locator '{}' targets a file-level node instead of a heading",
                    ctx.field, ctx.raw
                ),
            ));
        };
        Ok(EndpointKey {
            file: file.clone(),
            entry_idx,
        })
    }

    /// Resolves a file path relative to `--workspace` and verifies it stays within `--workspace`.
    fn resolve_file_in_workspace(
        &self,
        ctx: &EndpointCtx<'_>,
        raw_file: &Path,
    ) -> Result<PathBuf, Box<BatchDiagnostic>> {
        let candidate = if raw_file.is_absolute() {
            raw_file.to_path_buf()
        } else {
            self.root.join(raw_file)
        };
        let normalized = lexical_normalize(&candidate);
        let canon = canonicalize_clean(&candidate).unwrap_or(normalized);
        if !canon.starts_with(&self.root) {
            return Err(self.make_diag(
                ctx,
                ERR_OUTSIDE_WORKSPACE,
                format!(
                    "{} locator '{}' resolves outside workspace {}",
                    ctx.field,
                    ctx.raw,
                    self.root.display()
                ),
            ));
        }
        if !self.files.contains_key(&canon) {
            return Err(self.make_diag(
                ctx,
                ERR_UNRESOLVED_ENDPOINT,
                format!(
                    "{} unresolved file for locator '{}' in workspace {}",
                    ctx.field,
                    ctx.raw,
                    self.root.display()
                ),
            ));
        }
        Ok(canon)
    }

    /// Resolves `<file>::#<custom-id>`, rejecting missing or ambiguous custom IDs.
    fn resolve_custom_id(
        &self,
        ctx: &EndpointCtx<'_>,
        raw_file: &Path,
        custom_id: &str,
    ) -> Result<EndpointKey, Box<BatchDiagnostic>> {
        let file = self.resolve_file_in_workspace(ctx, raw_file)?;
        let doc = &self.files[&file].doc;
        let matches: Vec<usize> = (0..doc.entries.len())
            .filter(|&i| {
                doc.property(i, "CUSTOM_ID")
                    .is_some_and(|v| v.trim() == custom_id)
            })
            .collect();
        self.select_unique_match(ctx, file, &matches)
    }

    /// Resolves `<file>::*/<path>`, rejecting missing or ambiguous outline paths.
    fn resolve_outline_path(
        &self,
        ctx: &EndpointCtx<'_>,
        raw_file: &Path,
        path: &[String],
    ) -> Result<EndpointKey, Box<BatchDiagnostic>> {
        let file = self.resolve_file_in_workspace(ctx, raw_file)?;
        let doc = &self.files[&file].doc;
        let mut current: Vec<usize> = (0..doc.entries.len())
            .filter(|&i| doc.entries[i].parent.is_none())
            .collect();
        for (depth, seg) in path.iter().enumerate() {
            let seg_lower = seg.to_lowercase();
            let matched: Vec<usize> = current
                .into_iter()
                .filter(|&idx| doc.entries[idx].title.to_lowercase() == seg_lower)
                .collect();
            if matched.is_empty() {
                return self.select_unique_match(ctx, file, &[]);
            }
            if depth + 1 == path.len() {
                return self.select_unique_match(ctx, file, &matched);
            }
            current = matched
                .into_iter()
                .flat_map(|idx| doc.entries[idx].children.iter().copied())
                .collect();
        }
        self.select_unique_match(ctx, file, &[])
    }

    /// Resolves `<file>::<line>` against the original snapshot line numbers.
    fn resolve_line_ref(
        &self,
        ctx: &EndpointCtx<'_>,
        raw_file: &Path,
        line: usize,
    ) -> Result<EndpointKey, Box<BatchDiagnostic>> {
        let file = self.resolve_file_in_workspace(ctx, raw_file)?;
        let sf = &self.files[&file];
        let total_lines = sf.content.lines().count().max(1);
        if line > total_lines {
            return Err(self.make_diag(
                ctx,
                ERR_UNRESOLVED_ENDPOINT,
                format!(
                    "{} line {} out of range for locator '{}' in workspace {}",
                    ctx.field,
                    line,
                    ctx.raw,
                    self.root.display()
                ),
            ));
        }
        let best = sf
            .doc
            .entries
            .iter()
            .enumerate()
            .take_while(|(_, entry)| entry.heading_line <= line)
            .map(|(idx, _)| idx)
            .last();
        let Some(entry_idx) = best else {
            return Err(self.make_diag(
                ctx,
                ERR_FILE_NODE_NOT_ALLOWED,
                format!(
                    "{} locator '{}' targets lines before the first heading (file node)",
                    ctx.field, ctx.raw
                ),
            ));
        };
        Ok(EndpointKey { file, entry_idx })
    }

    /// Selects a single heading from `matches` or emits an unresolved/ambiguous diagnostic.
    fn select_unique_match(
        &self,
        ctx: &EndpointCtx<'_>,
        file: PathBuf,
        matches: &[usize],
    ) -> Result<EndpointKey, Box<BatchDiagnostic>> {
        match matches {
            [] => Err(self.make_diag(
                ctx,
                ERR_UNRESOLVED_ENDPOINT,
                format!(
                    "{} unresolved locator '{}' in workspace {}",
                    ctx.field,
                    ctx.raw,
                    self.root.display()
                ),
            )),
            [only] => Ok(EndpointKey {
                file,
                entry_idx: *only,
            }),
            many => Err(self.make_diag(
                ctx,
                ERR_AMBIGUOUS_ENDPOINT,
                format!(
                    "{} ambiguous locator '{}' matched {} headings in workspace {}",
                    ctx.field,
                    ctx.raw,
                    many.len(),
                    self.root.display()
                ),
            )),
        }
    }

    /// Rejects a resolved heading whose existing `:ID:` appears more than once in the workspace.
    fn verify_heading_id_unique(
        &self,
        ctx: &EndpointCtx<'_>,
        key: &EndpointKey,
    ) -> Result<(), Box<BatchDiagnostic>> {
        let Some(id) = self.existing_id(key) else {
            return Ok(());
        };
        let count = self.id_index.get(&id.to_lowercase()).map_or(0, Vec::len);
        if count > 1 {
            return Err(self.make_diag(
                ctx,
                ERR_DUPLICATE_ID,
                format!(
                    "{} resolved to heading with duplicate :ID: '{}' ({} occurrences) in workspace {}",
                    ctx.field,
                    id,
                    count,
                    self.root.display()
                ),
            ));
        }
        Ok(())
    }

    /// Builds a structured [`BatchDiagnostic`] for an endpoint failure.
    fn make_diag(
        &self,
        ctx: &EndpointCtx<'_>,
        code: &str,
        message: String,
    ) -> Box<BatchDiagnostic> {
        Box::new(BatchDiagnostic {
            code: code.to_string(),
            message,
            edge_index: ctx.edge_index,
            endpoint_role: ctx.role,
            locator: Some(ctx.raw.to_string()),
            workspace: Some(self.root.display().to_string()),
            cycle_path: None,
        })
    }
}

/// Lexically normalizes `.` and `..` components without requiring the path to exist on disk.
fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

// endregion
