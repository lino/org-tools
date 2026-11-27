// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! In-memory staging overlay for `org roam gtd clarify`: reads Org files lazily, accumulates
//! edits and refiles in memory, and exposes the changed buffers so a batch commits atomically.

use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use org_tools_core::document::OrgDocument;
use org_tools_core::files::{canonicalize_clean, collect_org_files};
use org_tools_core::gtd_roam::{
    is_plain_org_path_target, is_same_org_file, parse_flexible_locator,
    resolve_flexible_in_document,
};
use org_tools_core::locator::{resolve_in_document, OrgLocator, ResolvedEntry};
use org_tools_core::refile::{
    refile_cross_file, refile_same_file, RefileDestination, RefileOptions, RefileOutcome,
};
use org_tools_core::source::SourceFile;

use crate::commands::refile::sync_refile_agenda_tags;
use crate::commands::roam::{open_roam_backend, RoamScopeArgs};

// region Staged Workspace

/// Copy-on-write view over Org files: disk contents plus staged in-memory replacements.
pub(super) struct Stage {
    /// Ordered roots scanned for `id:` locators and fileless shorthands.
    search_paths: Vec<PathBuf>,
    /// Lazily collected `.org` files below [`Stage::search_paths`].
    files: OnceCell<Vec<PathBuf>>,
    /// First-read disk contents keyed by canonical path (used for diffing and rollback).
    originals: BTreeMap<PathBuf, String>,
    /// Staged replacement contents keyed by canonical path.
    buffers: BTreeMap<PathBuf, String>,
}

/// One staged file whose content differs from disk.
pub(super) struct StagedChange {
    /// Canonical file path.
    pub(super) path: PathBuf,
    /// Staged replacement content.
    pub(super) content: String,
    /// Original on-disk content.
    pub(super) original: String,
}

impl Stage {
    /// Creates an empty stage scanning `search_paths` for locator targets.
    pub(super) fn new(search_paths: Vec<PathBuf>) -> Self {
        Self {
            search_paths,
            files: OnceCell::new(),
            originals: BTreeMap::new(),
            buffers: BTreeMap::new(),
        }
    }

    /// Returns the canonical map key for `path`, falling back to `path` itself.
    fn key(path: &Path) -> PathBuf {
        canonicalize_clean(path).unwrap_or_else(|_| path.to_path_buf())
    }

    /// Reads `path` from the staged buffers, falling back to (and caching) the disk content.
    pub(super) fn read(&mut self, path: &Path) -> Result<String, String> {
        let key = Self::key(path);
        if let Some(staged) = self.buffers.get(&key) {
            return Ok(staged.clone());
        }
        if let Some(orig) = self.originals.get(&key) {
            return Ok(orig.clone());
        }
        let text = std::fs::read_to_string(&key)
            .map_err(|e| format!("error reading {}: {e}", path.display()))?;
        self.originals.insert(key, text.clone());
        Ok(text)
    }

    /// Stages `content` as the new state of `path`.
    pub(super) fn put(&mut self, path: &Path, content: String) {
        self.buffers.insert(Self::key(path), content);
    }

    /// Parses the staged state of `path` into a [`SourceFile`] and [`OrgDocument`].
    pub(super) fn doc(&mut self, path: &Path) -> Result<(SourceFile, OrgDocument), String> {
        let content = self.read(path)?;
        let source = SourceFile::new(Self::key(path), content);
        let doc = OrgDocument::from_source(&source);
        Ok((source, doc))
    }

    /// Clones the staged buffers so a failed item can be rolled back.
    pub(super) fn checkpoint(&self) -> BTreeMap<PathBuf, String> {
        self.buffers.clone()
    }

    /// Restores staged buffers captured by [`Stage::checkpoint`].
    pub(super) fn restore(&mut self, snapshot: BTreeMap<PathBuf, String>) {
        self.buffers = snapshot;
    }

    /// Lists staged files whose content differs from disk, in path order.
    pub(super) fn changes(&self) -> Vec<StagedChange> {
        self.buffers
            .iter()
            .filter_map(|(path, content)| {
                let original = self.originals.get(path)?;
                (original != content).then(|| StagedChange {
                    path: path.clone(),
                    content: content.clone(),
                    original: original.clone(),
                })
            })
            .collect()
    }

    /// Returns every `.org` file below the search roots (collected once).
    fn org_files(&self) -> Vec<PathBuf> {
        self.files
            .get_or_init(|| collect_org_files(&self.search_paths))
            .clone()
    }
}

// endregion

// region Locator Resolution

impl Stage {
    /// Resolves an `id:` locator across all staged and on-disk files.
    fn resolve_id(&mut self, loc: &OrgLocator, id: &str) -> Result<ResolvedEntry, String> {
        for file in self.org_files() {
            let Ok(content) = self.read(&file) else {
                continue;
            };
            if !content.contains(id) {
                continue;
            }
            let (_, doc) = self.doc(&file)?;
            if let Ok(mut res) = resolve_in_document(loc, &doc) {
                res.file = Self::key(&file);
                return Ok(res);
            }
        }
        Err(format!("entry not found: id:{id}"))
    }

    /// Resolves a file-scoped locator inside its staged document.
    fn resolve_scoped(&mut self, loc: &OrgLocator, file: &Path) -> Result<ResolvedEntry, String> {
        if !file.is_file() && !self.buffers.contains_key(&Self::key(file)) {
            return Err(format!("file not found: {}", file.display()));
        }
        let (_, doc) = self.doc(file)?;
        let mut res = resolve_flexible_in_document(loc, &doc)?;
        res.file = Self::key(file);
        Ok(res)
    }

    /// Resolves `raw` (`id:`, `<file>::#custom`, `<file>::*/Path`, `<file>::<line>`, or shorthand).
    pub(super) fn resolve(
        &mut self,
        raw: &str,
        preferred: Option<&Path>,
    ) -> Result<ResolvedEntry, String> {
        if let Ok(loc) = parse_flexible_locator(raw, preferred) {
            return match &loc {
                OrgLocator::Id(id) => self.resolve_id(&loc, id),
                OrgLocator::CustomId { file, .. }
                | OrgLocator::OutlinePath { file, .. }
                | OrgLocator::LineRef { file, .. } => self.resolve_scoped(&loc, file),
            };
        }
        for file in self.org_files() {
            let Ok(loc) = parse_flexible_locator(raw, Some(&file)) else {
                continue;
            };
            if let Ok(res) = self.resolve_scoped(&loc, &file) {
                return Ok(res);
            }
        }
        Err(format!("entry not found: {}", raw.trim()))
    }
}

// endregion

// region Destination Resolution & Refile

/// Resolves a plain `.org` destination path relative to the cwd or `workspace`.
fn resolve_plain_destination(to: &str, workspace: Option<&Path>) -> Result<PathBuf, String> {
    let mut candidate = PathBuf::from(to.trim());
    if !candidate.is_file() {
        if let Some(joined) = workspace.map(|ws| ws.join(&candidate)) {
            candidate = if joined.is_file() { joined } else { candidate };
        }
    }
    if candidate.is_file() {
        Ok(candidate)
    } else {
        Err(format!("destination file not found: {}", to.trim()))
    }
}

impl Stage {
    /// Resolves `to` against `org-roam` titles, aliases, or `:ID:` values using the staged files.
    fn resolve_roam_destination(
        &mut self,
        to: &str,
        as_root: bool,
        workspace: Option<&Path>,
        no_cache: bool,
    ) -> Option<(PathBuf, RefileDestination)> {
        let scope = RoamScopeArgs {
            paths: Vec::new(),
            workspace: workspace.map(Path::to_path_buf),
            roam_dir: Vec::new(),
        };
        let ws = open_roam_backend(&scope, no_cache).ok()?;
        let node = ws.resolve(to.trim()).ok()?.into_iter().next()?;
        let file = PathBuf::from(&node.file);
        if node.level == 0 || as_root {
            return Some((file, RefileDestination::FileRoot));
        }
        let (_, doc) = self.doc(&file).ok()?;
        let idx = doc
            .find_by_id(&node.id)
            .or_else(|| doc.entries.iter().position(|e| e.heading_line == node.line))?;
        Some((file, RefileDestination::UnderEntry(idx)))
    }

    /// Resolves `to` into `(destination_file, placement)` against the staged state.
    pub(super) fn resolve_destination(
        &mut self,
        to: &str,
        as_root: bool,
        source_file: &Path,
        workspace: Option<&Path>,
        no_cache: bool,
    ) -> Result<(PathBuf, RefileDestination), String> {
        if is_plain_org_path_target(to) {
            return Ok((
                resolve_plain_destination(to, workspace)?,
                RefileDestination::FileRoot,
            ));
        }
        if let Ok(res) = self.resolve(to, Some(source_file)) {
            let dest = if res.is_file_node() || as_root {
                RefileDestination::FileRoot
            } else {
                RefileDestination::UnderEntry(res.entry_index)
            };
            return Ok((res.file, dest));
        }
        self.resolve_roam_destination(to, as_root, workspace, no_cache)
            .ok_or_else(|| format!("entry not found: {}", to.trim()))
    }

    /// Computes the refile of `src` to `dest_file` in memory and stages both resulting buffers.
    pub(super) fn refile(
        &mut self,
        src: &ResolvedEntry,
        dest_file: &Path,
        dest: RefileDestination,
        opts: RefileOptions,
        agenda_sync: bool,
        workspace: Option<&Path>,
    ) -> Result<RefileOutcome, String> {
        let (src_sf, src_doc) = self.doc(&src.file)?;
        let mut outcome = if is_same_org_file(&src.file, dest_file) {
            refile_same_file(&src_sf, &src_doc, src.entry_index, dest, opts)?
        } else {
            let (dest_sf, dest_doc) = self.doc(dest_file)?;
            refile_cross_file(
                &src_sf,
                &src_doc,
                src.entry_index,
                &dest_sf,
                &dest_doc,
                dest,
                opts,
            )?
        };
        if agenda_sync {
            sync_refile_agenda_tags(&src.file, dest_file, &mut outcome, workspace);
        }
        self.put(dest_file, outcome.dest_content.clone());
        if !outcome.same_file {
            self.put(&src.file, outcome.source_content.clone());
        }
        Ok(outcome)
    }
}

// endregion
