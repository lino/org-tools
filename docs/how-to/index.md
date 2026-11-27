<!--
Copyright (C) 2026 org-tools contributors
SPDX-License-Identifier: GPL-3.0-or-later
-->

# How-to Guides

## Overview

**What you will learn:**

- Which goal-oriented guide solves your immediate usage, workflow, integration, or operational task.
- How to navigate guides across Core Usage, Workflows & Integrations, and Operations.

How-to guides are practical, goal-oriented recipes for users who already know what they want to achieve.
Each guide walks directly through prerequisites, numbered steps, verifiable output, power-user options, and troubleshooting.
If you are brand new to `org-tools`, start with the [Tutorials](../tutorials/index.md).

## Core Usage

| Guide                                                                    | Goal                                                                                     |
| ------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------- |
| [Install and Verify `org`](install-org.md)                               | Install via Homebrew, `.deb`, `.rpm`, Winget, Scoop, tarballs, Cargo, or `mise`.         |
| [Configure `.org-tools.toml`](configure-org-tools.md)                    | Layer global, workspace, and per-vault formatting, lint, and capture settings.           |
| [Format and Lint Org Files](format-and-lint-files.md)                    | Auto-fix formatting (`F001..F009`) and enforce lint rules (`E*`, `W*`, `I*`).            |
| [Query Tasks and Build Agendas](query-and-build-agendas.md)              | Search headings, inspect GTD views, project multi-day agendas, and evaluate columns.     |
| [Update, Clock, and Export](update-clock-and-export.md)                  | Mutate TODO states, planning dates, clocks, refiles, archives, iCal, and Markdown.       |
| [Script Pipelines and Completions](script-and-automate.md)               | Chain `OrgLocator` pipes, branch on exit codes `0..3`, and enable dynamic completions.   |
| [Export and Validate JSON Schemas](validate-json-schemas.md)             | Export embedded Draft 2020-12 JSON Schemas and validate `--format json` payloads.        |

## Workflows & Integrations

| Guide                                                                    | Goal                                                                                     |
| ------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------- |
| [Manage Tasks with GTD](manage-tasks-with-gtd.md)                        | Run multi-vault inbox captures, project nodes, `org next`, and weekly reviews.           |
| [Build a Zettelkasten](build-a-zettelkasten.md)                          | Capture Luhmann fleeting thoughts, promote to permanent notes, and inspect backlinks.    |
| [Connect AI Assistants (MCP)](connect-ai-assistants-mcp.md)              | Connect Antigravity, Claude, Cursor, or Zed to the confined 16-tool MCP server.          |
| [Configure Editors (LSP)](configure-editors-lsp.md)                      | Wire Neovim, Helix, VS Code, Zed, or Emacs `eglot` to `org lsp`.                         |
| [Automate Checks in CI](automate-in-ci.md)                               | Gate pull requests with GitHub Actions, pre-commit hooks, and Zensical exports.          |

## Operations

| Guide                                                                    | Goal                                                                                     |
| ------------------------------------------------------------------------ | ---------------------------------------------------------------------------------------- |
| [Run in Rootless Containers](run-in-containers.md)                       | Execute `org`, `org mcp`, and `org lsp` inside zero-network Docker or Podman images.     |
| [Cut a Release and Update Homebrew Tap](release-and-homebrew-tap.md)     | Run GoReleaser v2, verify SHA-256 digests, and publish `lino/homebrew-tap`.              |
| [Monitor Metrics and Troubleshoot](monitor-metrics-and-troubleshoot.md)  | Scrape Prometheus metrics, query JSONL telemetry, and resolve operational alerts.        |
