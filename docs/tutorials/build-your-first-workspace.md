<!--
Copyright (C) 2026 org-tools contributors
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Build Your First Multi-Vault Workspace

## Overview

**What you will learn:**

- How to scaffold a multi-vault `~/org/` directory separating `work/` and `private/` domains.
- How to configure `.org-tools.toml`, ignore `.cache/org-cache.db`, and seed the five base GTD files.
- How to capture your first inbox task, project file, fleeting thought, and permanent Zettel.

In this lesson, you will build a complete, working `org-tools` workspace from scratch.
By the end, you will have clean vaults for tasks and permanent notes verified by `org fmt check`.
To understand why `org-tools` uses this directory layout, read [Workspace & Multi-Vault Design](../explanation/workspace-and-vault-design.md).

## Prerequisites

- `org` installed on your `PATH` (complete [Your First Five Minutes](getting-started.md) first).
- Git installed if you plan to version-control your workspace.

## Steps

1. Create the root workspace folder along with the core subdirectories for `work` and `private` vaults.

```sh
mkdir -p ~/org/work/{gtd/projects,fleeting,zettel,daily,tech,howto,people,places}
mkdir -p ~/org/private/{gtd/projects,fleeting,zettel,daily}
cd ~/org
```

2. Ignore the disposable SQLite cache directory so binary index files never enter Git commits.

```sh
printf ".cache/\n*.db-wal\n*.db-shm\n" > ~/org/.gitignore
```

3. Create `~/org/.org-tools.toml` to register both vaults and enable Zettelkasten hygiene rules.

```toml
[roam]
default_directory = "work"
log_to_daily = true

[roam.directories]
work = "./work"
private = "./private"

[lint]
enable = ["W038", "W039"]

[lint.zettel]
forbid_tasks = true
```

4. Seed the five base GTD files in `work/gtd/` and synchronize their `:agenda:` filetags.

```sh
for f in inbox gtd projects habits calendar; do
  printf "#+title: %s\n#+filetags: :agenda:\n" "$f" > "work/gtd/${f}.org"
done
org roam sync-agenda-tags --roam-dir work
```

5. Capture your first inbox task, dedicated project file, fleeting thought, and permanent Zettel.

```sh
org roam gtd inbox "Review Q4 latency numbers" --context @office --effort 0:30
org roam gtd project "Zero-Downtime Auth Migration" --next-action "Draft rollout checklist"
org fleeting capture "SQLite WAL avoids reader locks" --body "Readers never block writers."
org roam capture -t zettel --title "Write-Ahead Logging Concurrency" --no-edit
```

6. Verify formatting, link integrity, and Zettelkasten task hygiene across the entire workspace.

```sh
org fmt check ~/org
org next --roam-dir work
```

## Expected Outcome

`org fmt check ~/org` exits with code `0`, confirming aligned drawers, valid `:ID:` links, and zero tasks inside `zettel/`.
`org next --roam-dir work` lists your actionable work tasks grouped by owning project without mixing in `private/` items.

## Next Steps

- Learn the design principles behind this layout in [Workspace & Multi-Vault Design](../explanation/workspace-and-vault-design.md).
- Run a full weekly GTD workflow with [Manage Tasks with GTD](../how-to/manage-tasks-with-gtd.md).
- Refine your fleeting queue into permanent notes with [Build a Zettelkasten](../how-to/build-a-zettelkasten.md).
