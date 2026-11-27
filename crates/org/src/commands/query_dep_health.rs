// Copyright (C) 2026 org-tools contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! `org query dep-health`: read-only audit of `:BLOCKER:` and `:TRIGGER:` health.
//!
//! Every `.org` file of the workspace takes part in resolution; positional paths
//! only limit where findings are reported. Org files are never modified.

use std::path::PathBuf;

use clap::{Args, ValueHint};

use org_tools_core::edna::HealthOptions;
use org_tools_core::export_md::discover_workspace_root;

use super::query::QueryOutputFormat;
use crate::query::dep_health::{audit_workspace, render_human, render_json, render_locators};
use crate::{EXIT_ERROR, EXIT_ISSUES, EXIT_OK};

/// CLI arguments for `org query dep-health`.
#[derive(Args, Debug, Clone)]
pub(crate) struct DepHealthArgs {
    /// Files or directories limiting where findings are reported; resolution still spans the whole workspace.
    #[arg(value_hint = ValueHint::AnyPath)]
    pub(crate) paths: Vec<PathBuf>,
    /// Workspace root resolving dependencies (defaults to `ORG_TOOLS_WORKSPACE` or the discovered project root).
    #[arg(long, value_hint = ValueHint::DirPath)]
    pub(crate) workspace: Option<PathBuf>,
    /// Also report blockers whose target has no `:TRIGGER:` pointing back at the blocked entry.
    #[arg(long, alias = "reciprocal")]
    pub(crate) check_reciprocal: bool,
    /// Output format (`human`, `json`, or `locator` for the distinct finding locators).
    #[arg(long, value_enum, default_value = "human")]
    pub(crate) format: QueryOutputFormat,
}

/// Executes `org query dep-health`, returning `EXIT_ISSUES` when findings exist.
pub(crate) fn run_dep_health(args: DepHealthArgs) -> i32 {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let workspace = discover_workspace_root(args.workspace.as_deref(), &cwd);
    let options = HealthOptions {
        check_reciprocal: args.check_reciprocal,
    };
    match audit_workspace(&workspace, &args.paths, &options) {
        Ok(report) => {
            match args.format {
                QueryOutputFormat::Human => print!("{}", render_human(&report)),
                QueryOutputFormat::Json => println!("{}", render_json(&report)),
                QueryOutputFormat::Locator => print!("{}", render_locators(&report)),
            }
            if report.findings.is_empty() {
                EXIT_OK
            } else {
                EXIT_ISSUES
            }
        }
        Err(msg) => {
            eprintln!("org: {msg}");
            EXIT_ERROR
        }
    }
}
