// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! `org query why-blocked` and workspace-aware `org query blocked`.
//!
//! Both commands evaluate `:BLOCKER:` dependencies across every `.org` file of
//! the workspace; positional display paths of `blocked` only filter what is shown.

use std::path::PathBuf;

use clap::{Args, ValueHint};

use org_tools_core::document::OrgDocument;
use org_tools_core::export_md::discover_workspace_root;
use org_tools_core::locator::OrgLocator;

use super::query::{collect_predicate_matches, QueryOutputFormat};
use super::query_gtd::{emit_blocked, run_blocked, GtdViewArgs};
use crate::query::why_blocked::{
    display_filters, explain_locator, in_display_scope, load_workspace_docs, render_human,
    render_json, render_locators,
};
use crate::{date, query, EXIT_ERROR, EXIT_ISSUES, EXIT_OK};

/// CLI arguments for `org query blocked`, optionally resolving across a workspace.
#[derive(Args, Debug, Clone)]
pub(crate) struct BlockedArgs {
    /// Shared GTD view arguments (display paths, roam vaults, format, limit).
    #[command(flatten)]
    pub(crate) view: GtdViewArgs,
    /// Workspace root used to resolve dependencies; positional paths then only filter output.
    #[arg(long, value_hint = ValueHint::DirPath)]
    pub(crate) workspace: Option<PathBuf>,
}

/// CLI arguments for `org query why-blocked`.
#[derive(Args, Debug, Clone)]
pub(crate) struct WhyBlockedArgs {
    /// Locator of the entry to explain (`id:<uuid>`, `<file>::#<custom-id>`, `<file>::*/Path`, `<file>::<line>`).
    pub(crate) locator: String,
    /// Workspace root resolving prerequisites (defaults to `ORG_TOOLS_WORKSPACE` or the discovered project root).
    #[arg(long, value_hint = ValueHint::DirPath)]
    pub(crate) workspace: Option<PathBuf>,
    /// Output format (`human`, `json`, or `locator` for the actionable leaves).
    #[arg(long, value_enum, default_value = "human")]
    pub(crate) format: QueryOutputFormat,
}

/// Dispatches `org query blocked` to the classic scan or the workspace-aware evaluation.
pub(crate) fn run_blocked_command(args: BlockedArgs) -> i32 {
    match args.workspace {
        Some(ws) => run_blocked_in_workspace(&args.view, &ws),
        None => run_blocked(args.view),
    }
}

/// Executes `org query blocked --workspace`, resolving across the workspace and filtering output.
fn run_blocked_in_workspace(view: &GtdViewArgs, workspace: &std::path::Path) -> i32 {
    let outcome = load_workspace_docs(workspace)
        .and_then(|docs| display_filters(&view.paths, workspace).map(|f| (docs, f)));
    let (docs, filters) = match outcome {
        Ok(pair) => pair,
        Err(msg) => {
            eprintln!("org: {msg}");
            return EXIT_ERROR;
        }
    };
    let doc_refs: Vec<&OrgDocument> = docs.iter().collect();
    let mut matches = collect_predicate_matches(
        &query::parser::Predicate::Blocked,
        &docs,
        &doc_refs,
        date::current_date(),
        None,
    );
    matches.retain(|m| in_display_scope(m.doc, &filters));
    if let Some(n) = view.limit {
        matches.truncate(n);
    }
    if matches.is_empty() {
        eprintln!("org: no blocked entries found");
        return EXIT_ISSUES;
    }
    emit_blocked(&matches, &doc_refs, view.format);
    EXIT_OK
}

/// Executes `org query why-blocked <locator> --workspace <vault>`.
pub(crate) fn run_why_blocked(args: WhyBlockedArgs) -> i32 {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let workspace = discover_workspace_root(args.workspace.as_deref(), &cwd);
    let result = OrgLocator::parse(&args.locator)
        .map_err(|e| e.to_string())
        .and_then(|loc| {
            let docs = load_workspace_docs(&workspace)?;
            explain_locator(&docs, &workspace, &loc)
        });
    match result {
        Ok(expl) => {
            match args.format {
                QueryOutputFormat::Human => print!("{}", render_human(&expl)),
                QueryOutputFormat::Json => println!("{}", render_json(&expl)),
                QueryOutputFormat::Locator => print!("{}", render_locators(&expl)),
            }
            EXIT_OK
        }
        Err(msg) => {
            eprintln!("org: {msg}");
            EXIT_ERROR
        }
    }
}
