<!--
Copyright (C) 2026 org-tools contributors
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Configure `.org-tools.toml`

## Overview

**What you will learn:**

- How to create personal defaults in `~/.config/org-tools/config.toml`.
- How to configure shared formatting, lint hygiene, and named vaults in workspace `.org-tools.toml`.
- How to add per-vault overrides and verify merged capture templates.

Adding `.org-tools.toml` unlocks team formatting rules, named multi-vault routing, custom TODO workflows, and authoring hygiene checks.
To understand how the six configuration layers merge and expand paths, read [Configuration Layering & Scope](../explanation/configuration-layering.md).
For every available table, key, type, and default value, see the [Configuration Reference](../reference/configuration.md).

## Prerequisites

- `org` installed on your `PATH` (see [Your First Five Minutes](../tutorials/getting-started.md)).
- Optional: A multi-vault workspace (see [Build Your First Multi-Vault Workspace](../tutorials/build-your-first-workspace.md)).

## Steps

1. Create an optional global user configuration at `~/.config/org-tools/config.toml` for machine-specific preferences such as your preferred editor.

```sh
mkdir -p ~/.config/org-tools
cat > ~/.config/org-tools/config.toml << 'TOML'
[roam]
editor = "nvim"
TOML
```

2. Create `.org-tools.toml` at your workspace root (`~/org/.org-tools.toml`) to define formatting, lint hygiene, deadlines, and named vaults.

```toml
[format]
blank_lines = true
max_consecutive_blank_lines = 1
heading_blank_lines = true

[lint]
enable = ["W038", "W039", "I008"]
id_scope = "vault"

[lint.zettel]
forbid_tasks = true

[lint.authoring]
forbid_ephemeral_headers = true
max_table_cell_chars = 120

[agenda]
deadline_warning_days = 10

[todo]
sequences = ["TODO(t) NEXT(n) WAITING(w) | DONE(d) CANCELLED(c)"]

[roam]
default_directory = "work"
log_to_daily = true

[roam.directories]
work = "./work"
private = "./private"
```

3. Add an optional per-vault override in `~/org/work/.org-tools.toml` when one vault needs custom workflow states or capture templates.

```toml
[todo]
sequences = [
  "TODO NEXT WAITING | DONE CANCELLED",
  "DRAFT REVIEW | APPROVED REJECTED",
]

[capture.templates.adr]
description = "Architecture decision record"
keys = "a"
kind = "file"
target = "tech/adr-${slug}.org"
roam_type = "technical"
filetags = ["adr", "architecture"]
body = "* Context\n${body}\n\n* Decision\n\n* Consequences\n"
```

4. Inspect the merged capture templates and provenance layers (`builtin`, `global`, `workspace`, `vault`) for your `work` vault.

```sh
org roam capture --roam-dir work --list-templates --format json
```

5. Validate your `.org` files against the active configuration rules.

```sh
org fmt check ~/org
```

## Expected Outcome

`org roam capture --roam-dir work --list-templates --format json` shows all 10 built-in templates alongside `adr` tagged with `"source_layer": "vault"`.
`org fmt check ~/org` enforces single blank lines, heading spacing, Zettelkasten task hygiene, and vault-wide `:ID:` link resolution.

## Power-User & Scripting Options

Override configuration files cleanly in CI pipelines or isolated scripts without modifying files on disk:

```sh
# Pin an explicit configuration file for a single CI check, bypassing ancestor discovery
org --config ./ci/strict-org-tools.toml fmt check .

# Override configured roam directories dynamically via environment variable
ORG_ROAM_DIRECTORIES="work=/tmp/work_vault,private=/tmp/priv_vault" org next --roam-dir work
```

??? info "Deep Dive: Path Expansion and Table Merge Rules"

    Relative paths inside `[roam.directories]`, `default_directory`, and `body_file` always resolve against the directory of the `.org-tools.toml` file that declared them.
    Paths starting with `~/`, `$HOME/`, or `${HOME}/` expand against `$HOME` (falling back to `$USERPROFILE` on Windows).
    During hierarchical merging, nested tables merge key by key except `directories`, where a closer layer's `[roam.directories]` replaces parent vault maps cleanly.

## Troubleshooting

| Symptom                                              | Cause                                                           | Fix                                                                               |
| ---------------------------------------------------- | --------------------------------------------------------------- | --------------------------------------------------------------------------------- |
| `error parsing .../.org-tools.toml` (exit code `2`)  | Syntax error or wrong value type in TOML file                   | Check the reported line against the [Configuration Reference](../reference/configuration.md) |
| Custom `[todo]` state is ignored in a specific file  | That `.org` file defines its own `#+TODO:` or `#+SETUPFILE:`    | Add the state to the file's `#+TODO:` line, which overrides `[todo]` fallback     |
| Global `config.toml` is not picked up                | `$XDG_CONFIG_HOME` points to a custom directory                 | Place `org-tools/config.toml` inside `$XDG_CONFIG_HOME` or set `ORG_TOOLS_CONFIG` |
| Relative vault path points to the wrong subfolder    | Path was written relative to `cwd` instead of the config folder | Anchor relative paths in `.org-tools.toml` to the directory containing that file  |
