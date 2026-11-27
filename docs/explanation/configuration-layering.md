<!--
Copyright (C) 2026 org-tools contributors
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Configuration Layering & Scope Resolution

## Overview

**What you will learn:**

- Why `org-tools` ships conservative Emacs-compatible defaults and what problems `.org-tools.toml` solves.
- How global, workspace, per-vault, environment, and CLI settings merge from general to specific.
- How relative paths expand and how multi-vault scoping and landscapes partition large repositories.

`org-tools` requires zero configuration to format, lint, query, or update standard Org-mode files.
Out of the box, every rule mirrors vanilla Emacs Org-mode so running `org` never imposes unexpected style rewrites.
Adding `.org-tools.toml` unlocks opinionated team formatting, named multi-vault routing, custom TODO workflows, and authoring hygiene checks.
For step-by-step setup instructions, see [Configure `.org-tools.toml`](../how-to/configure-org-tools.md).

## Why Configure `org-tools`

Declarative `.org-tools.toml` files solve four recurring pain points across editors, terminals, and CI pipelines:

- **Consistent Formatting Across Tools**: Every contributor, Language Server (`org lsp`), Model Context Protocol client (`org mcp`), and CI check shares identical rules.
- **Zero-Path Vault Switching**: Registering `[roam.directories]` once lets you run `org next --roam-dir work` from anywhere instead of typing long paths.
- **Stricter Knowledge Hygiene**: Opt-in lint rules (`W038`, `W039`, `I008`) prevent tasks inside Zettelkasten notes, noisy `#+DATE:` headers, and oversized table cells.
- **Custom Workflows Without Emacs**: Fallback `[todo]` sequences, `[capture.templates.<name>]` scaffolds, and `[landscapes.<slug>]` filters adapt `org` to your domain.

## How Configuration Layers Merge

`org-tools` resolves settings hierarchically from general defaults down to specific overrides.
Later layers overwrite scalar settings from earlier layers while preserving unrelated tables.

```mermaid
flowchart LR
    Defaults["1. Built-In Defaults"] --> Global["2. Global Config (org-tools/config.toml)"]
    Global --> Workspace["3. Ancestor .org-tools.toml Chain"]
    Workspace --> Vault["4. Vault <roam_dir>/.org-tools.toml"]
    Vault --> Env["5. Environment Variables"]
    Env --> CLI["6. CLI Flags (--config, --roam-dir)"]
```

| Layer | Source                                                                       | Typical Use                                                       |
| ----- | ---------------------------------------------------------------------------- | ----------------------------------------------------------------- |
| `1`   | Built-in Emacs-compatible defaults                                           | Safe zero-config operation on any `.org` file.                    |
| `2`   | `$ORG_TOOLS_CONFIG` or `$XDG_CONFIG_HOME/org-tools/config.toml`              | Personal `editor` command and personal formatting preferences.    |
| `3`   | Ancestor `.org-tools.toml` files (merged from outermost to current folder)   | Shared `[roam.directories]`, `[format]`, `[lint]`, `[landscapes]`.|
| `4`   | Per-vault `<roam_dir>/.org-tools.toml`                                       | Vault-specific `[todo]` sequences or capture templates.           |
| `5`   | Runtime environment variables (`ORG_ROAM_DIRECTORIES`, `ORG_TAG_COLUMN`)     | CI runner overrides, container mounts, and shell profiles.        |
| `6`   | Command-line flags (`--config`, `--roam-dir`, `--id-scope`, `--no-cache`)    | One-off command overrides (`--config` replaces layers `2..4`).    |

## Path Expansion and Table Merge Rules

Relative paths inside `[roam.directories]`, `default_directory`, and `body_file` always resolve against the directory of the `.org-tools.toml` file that declared them.
This ensures moving your terminal working directory never breaks vault lookups.

Paths starting with `~/`, `$HOME/`, or `${HOME}/` expand against `$HOME` (falling back to `$USERPROFILE` on Windows).
During hierarchical merging, nested tables merge key by key except `directories`, where a closer layer's `[roam.directories]` replaces parent vault maps cleanly.

## Multi-Vault Scoping and Landscape Architecture

`[roam.directories]` binds named vault slugs to distinct file paths so commands like `org next --roam-dir work` never mix private tasks.
The `[lint] id_scope` setting controls cross-file `[[id:...]]` (`W037`) and `org-edna` `ids(...)` (`W036`) link resolution boundaries (`vault`, `roam-dir`, `dir`, or `file`).
For monorepos, `[landscapes.<slug>]` and `[projects.<slug>]` partition notes into scoped engineering domains evaluated by `--for-project` and `--for-landscape`.

For every available table, key, type, and default value, see the [Configuration Reference](../reference/configuration.md) and [Workspace & Multi-Vault Design](workspace-and-vault-design.md).
