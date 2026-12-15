// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! `org archive` subcommand arguments and archive mutation handler.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use clap::{Args, ValueHint};

use super::changes::{commit_changes, snapshot, StagedChange};
use org_tools_core::archive::{
    build_archive, find_archivable_entries, insert_archive, parse_archive_target, target_section,
    ArchiveEntry, ArchiveTarget,
};
use org_tools_core::document::OrgDocument;
use org_tools_core::export_md::normalize_workspace_path;
use org_tools_core::files::canonicalize_clean;
use org_tools_core::source::SourceFile;

use super::update::invalidate_warm_workspace_caches;
use super::{output_mutation, MutationDetail, MutationOutputFormat, MutationResult};
use crate::{EXIT_ERROR, EXIT_OK};

// region CLI Types

/// CLI arguments for `org archive`.
#[derive(Args)]
pub(crate) struct ArchiveArgs {
    /// Files or directories to scan.
    #[arg(default_value = ".", value_hint = ValueHint::AnyPath)]
    pub(crate) paths: Vec<PathBuf>,

    /// Archive target (file::heading). Overrides #+ARCHIVE: setting.
    #[arg(long)]
    pub(crate) target: Option<String>,

    /// Filter to entries with these tags.
    #[arg(long, value_delimiter = ',')]
    pub(crate) tags: Vec<String>,

    /// Print what would be archived without writing files.
    #[arg(long)]
    pub(crate) dry_run: bool,

    /// Output format.
    #[arg(long, value_enum, default_value = "human")]
    pub(crate) format: MutationOutputFormat,
}

// endregion

// region Target Resolution

/// Holds one source snapshot and its resolved archive destination.
struct Input {
    /// Preserves the original disk text for validation.
    original: String,
    /// Stores normalized text and the user-facing source path.
    source: SourceFile,
    /// Stores the parsed outline for selection and placement.
    doc: OrgDocument,
    /// Specifies the requested file and optional heading.
    target: ArchiveTarget,
    /// Identifies the canonical source.
    key: PathBuf,
    /// Identifies the canonical destination.
    destination: PathBuf,
}

impl Input {
    /// Resolves the effective target before any source can be modified.
    fn read(path: &Path, args: &ArchiveArgs) -> Result<Self, String> {
        let original = std::fs::read_to_string(path)
            .map_err(|error| format!("error reading {}: {error}", path.display()))?;
        let source = SourceFile::new(path, original.clone());
        let doc = OrgDocument::from_source(&source);
        let spec = args
            .target
            .as_deref()
            .or_else(|| doc.file_keywords.get("ARCHIVE").map(String::as_str))
            .unwrap_or_default();
        let target = parse_archive_target(spec, path);
        let key = canonicalize_clean(path)
            .map_err(|error| format!("error resolving {}: {error}", path.display()))?;
        let dest = target.file.as_deref().unwrap_or(path);
        let destination =
            canonicalize_clean(dest).unwrap_or_else(|_| normalize_workspace_path(dest));
        Ok(Self {
            original,
            source,
            doc,
            target,
            key,
            destination,
        })
    }

    /// Skips the existing destination subtree when archiving within the same file.
    fn entries(&self, tags: &[String]) -> Vec<ArchiveEntry> {
        let mut entries = find_archivable_entries(&self.source, &self.doc, tags);
        if self.destination == self.key {
            if let Some(section) = self
                .target
                .heading
                .as_deref()
                .and_then(|heading| target_section(&self.source, &self.doc, heading))
            {
                entries.retain(|entry| {
                    entry.end_line <= section.start || entry.start_line >= section.end
                });
            }
        }
        entries
    }
}

// endregion

// region Archive Planning

/// Describes one source and the entries moved from it.
struct Move {
    /// Identifies the original file.
    source: PathBuf,
    /// Identifies the destination for reporting.
    destination: PathBuf,
    /// Describes the moved subtrees.
    entries: Vec<ArchiveEntry>,
}

/// Collects changes by destination so each file is replaced at most once.
#[derive(Default)]
struct Plan {
    /// Accumulates shared destinations before removing any source subtrees.
    destinations: BTreeMap<PathBuf, StagedChange>,
    /// Holds same-file edits and cross-file removals.
    sources: Vec<StagedChange>,
    /// Records report details in deterministic input order.
    moves: Vec<Move>,
}

impl Plan {
    /// Resolves all target identities and excludes files used as external destinations.
    fn build(files: &[PathBuf], args: &ArchiveArgs) -> Result<Self, String> {
        let inputs = files
            .iter()
            .map(|path| Input::read(path, args))
            .collect::<Result<Vec<_>, _>>()?;
        let targets: HashSet<_> = inputs
            .iter()
            .filter(|input| input.key != input.destination)
            .map(|input| input.destination.clone())
            .collect();
        let mut plan = Self::default();
        for input in inputs {
            if !targets.contains(&input.key) {
                plan.stage(input, &args.tags)?;
            }
        }
        Ok(plan)
    }

    /// Builds a single replacement when the archive aliases its source.
    fn stage(&mut self, input: Input, tags: &[String]) -> Result<(), String> {
        let entries = input.entries(tags);
        let Some(result) = build_archive(&input.source, &input.doc, &entries, &input.target) else {
            return Ok(());
        };
        let content = if input.key == input.destination {
            let remaining = SourceFile::new(&input.key, result.source_content);
            insert_archive(&remaining, &input.target, &result.archive_content)
        } else {
            self.append(&input, &result.archive_content)?;
            result.source_content
        };
        self.sources.push(StagedChange {
            path: input.key,
            original: Some(input.original),
            content,
        });
        self.moves.push(Move {
            source: input.source.path,
            destination: result.archive_path,
            entries,
        });
        Ok(())
    }

    /// Inserts each source into the latest staged version of its destination.
    fn append(&mut self, input: &Input, rendered: &str) -> Result<(), String> {
        use std::collections::btree_map::Entry;
        let change = match self.destinations.entry(input.destination.clone()) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let original = snapshot(&input.destination)?;
                entry.insert(StagedChange {
                    path: input.destination.clone(),
                    content: original.clone().unwrap_or_default(),
                    original,
                })
            }
        };
        let buffer = SourceFile::new(&change.path, std::mem::take(&mut change.content));
        change.content = insert_archive(&buffer, &input.target, rendered);
        Ok(())
    }

    /// Validates and commits every staged file before reporting successful moves.
    fn execute(self, args: &ArchiveArgs, mutation: &mut MutationResult) -> Result<(), String> {
        let changes: Vec<_> = self
            .destinations
            .into_values()
            .chain(self.sources)
            .collect();
        if !args.dry_run {
            let modified = commit_changes(&changes)?;
            invalidate_warm_workspace_caches(None, &modified);
        }
        mutation.files_modified = changes.len();
        for item in self.moves {
            record_move(item, args, mutation);
        }
        Ok(())
    }
}

// endregion

// region Output Rendering & Entrypoint

/// Prints the human-mode per-file summary for `org archive`.
fn emit_archive_human(
    file: &Path,
    archive_dest: &str,
    archived: usize,
    archivable: &[org_tools_core::archive::ArchiveEntry],
    dry_run: bool,
) {
    let suffix = if archived == 1 { "y" } else { "ies" };
    if dry_run {
        println!(
            "Would archive {archived} entr{suffix} from {} to {archive_dest}",
            file.display()
        );
        for entry in archivable {
            println!("  {} (line {})", entry.title, entry.start_line);
        }
    } else {
        println!(
            "Archived {archived} entr{suffix} from {} to {archive_dest}",
            file.display()
        );
    }
}

/// Records a move only after successful validation or commit.
fn record_move(item: Move, args: &ArchiveArgs, mutation: &mut MutationResult) {
    mutation.entries_affected += item.entries.len();
    let destination = item.destination.display().to_string();
    for entry in &item.entries {
        mutation.details.push(MutationDetail {
            file: item.source.display().to_string(),
            line: entry.start_line,
            action: "archived".to_string(),
            detail: Some(format!("{} -> {destination}", entry.title)),
        });
    }
    if args.format == MutationOutputFormat::Human {
        emit_archive_human(
            &item.source,
            &destination,
            item.entries.len(),
            &item.entries,
            args.dry_run,
        );
    }
}

/// Runs the same archive plan for preview and execution.
pub(crate) fn run_archive(args: ArchiveArgs) -> i32 {
    let started = Instant::now();
    let files = match super::input_files(&args.paths) {
        Ok(files) => files,
        Err(code) => return code,
    };
    let mut mutation = MutationResult::new("archive", args.dry_run);
    if let Err(message) =
        Plan::build(&files, &args).and_then(|plan| plan.execute(&args, &mut mutation))
    {
        eprintln!("org: {message}");
        mutation.errors.push(message);
    }
    mutation.finish(started, files.len());
    if args.format == MutationOutputFormat::Json {
        output_mutation(&mutation, MutationOutputFormat::Json);
    } else if mutation.entries_affected == 0 && mutation.errors.is_empty() {
        println!("No entries to archive");
    }
    if mutation.errors.is_empty() {
        EXIT_OK
    } else {
        EXIT_ERROR
    }
}

// endregion
