<!--
Copyright (C) 2026 org-tools contributors
SPDX-License-Identifier: GPL-3.0-or-later
-->

# `org-tools` Documentation

## Overview

**What you will learn:**

- What the standalone `org` Command-Line Interface (CLI) does for Org-mode workspaces without requiring Emacs.
- How this documentation is organized into the four Diátaxis quadrants: Tutorials, How-to Guides, Reference, and Explanation.
- Where to start based on whether you are learning, solving a task, looking up a fact, or studying design trade-offs.

`org-tools` provides a single, pure-Rust binary (`org`) for linting, formatting, querying, updating, clocking, and exporting `.org` files.
It runs in milliseconds on local workstations, inside Continuous Integration (CI) pipelines, and inside isolated containers.
Every rule and mutator follows the authoritative Org-mode specification while keeping literal code blocks safe.

## Navigate by Diátaxis Quadrant

This documentation follows the [Diátaxis](https://diataxis.fr/) framework, separating learning, task execution, factual lookup, and conceptual understanding:

| Quadrant                              | Orientation   | When to Read It                                                                                         |
| ------------------------------------- | ------------- | ------------------------------------------------------------------------------------------------------- |
| [Tutorials](tutorials/index.md)       | Learning      | You are new to `org-tools` and want a guided, step-by-step lesson with concrete milestones.             |
| [How-to Guides](how-to/index.md)      | Task          | You have a specific goal, such as setting up GTD, Zettelkasten, MCP, LSP, CI, containers, or releases.  |
| [Reference](reference/index.md)       | Information   | You need exact CLI flags, exit codes, rule IDs, `.org-tools.toml` keys, JSON schemas, or glossary terms. |
| [Explanation](explanation/index.md)   | Understanding | You want to understand multi-vault design, config layering, `arc42` architecture, or design decisions.  |

## Core Capabilities at a Glance

- **Format and Lint (`org fmt`)**: Auto-fix 9 formatting rules (`F001..F009`) and check 38 lint rules (`E*`, `W*`, `I*`) while preserving literal blocks.
- **Query and Agenda (`org query`)**: Search headings, project multi-day timelines with `org-habit` graphs, and evaluate `#+COLUMNS:` rollups.
- **GTD Action Navigation (`org next`, `org roam gtd`)**: Pick immediate next actions across multi-vault directories and capture unclarified inbox items.
- **Zettelkasten and Fleeting Notes (`org fleeting`, `org roam`, `org show`)**: Process Luhmann fleeting queues, capture concept notes, and inspect backlinks.
- **Safe Mutations (`org update`, `org refile`, `org clock`, `org archive`)**: Transition TODO states, mint deterministic UUIDv5 IDs, and track effort clocks.
- **Built-In MCP & LSP Servers (`org mcp`, `org lsp`)**: Expose 17 confined MCP tools and a Language Server Protocol server over `stdio`.

??? info "How It Works"

    `org` combines formatting, querying, knowledge graphs, and editor protocols into a single native binary.
    The tool requires zero external database servers, background processes, or runtime interpreters.
    All operations run against local `.org` files and an incremental SQLite cache located at `.cache/org-cache.db`.

## Quick Paths by Goal

- **New to `org-tools`?**: Start with [Your First Five Minutes](tutorials/getting-started.md) or [Build Your First Multi-Vault Workspace](tutorials/build-your-first-workspace.md).
- **Solve a task right now**: Browse [Install and Verify `org`](how-to/install-org.md), [Manage Tasks with GTD](how-to/manage-tasks-with-gtd.md), or [Connect AI Assistants (MCP)](how-to/connect-ai-assistants-mcp.md).
- **Look up an option or rule**: Open the [CLI & Rule Reference](reference/cli-and-rules.md), [Configuration Reference](reference/configuration.md), or [Glossary](reference/glossary.md).
- **Understand the architecture**: Read [Workspace & Multi-Vault Design](explanation/workspace-and-vault-design.md) and [System Architecture (`arc42`)](explanation/architecture.md).
