<!--
Copyright (C) 2026 org-tools contributors
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Workspace & Multi-Vault Design

## Overview

**What you will learn:**

- Why `org-tools` separates life domains into independent vaults and splits tasks from permanent notes.
- How the four core subdirectories (`gtd/`, `fleeting/`, `zettel/`, `daily/`) and companion folders work together.
- How dynamic `:agenda:` filetags and four-stage owning project resolution keep large vaults fast.

`org-tools` works on any standalone `.org` file out of the box.
However, its capture, GTD, fleeting-note, and agenda commands are built around an opinionated multi-vault layout.
Adopting this structure separates actionable commitments from evergreen knowledge so neither system clutters the other.
To build this layout step by step, follow [Build Your First Multi-Vault Workspace](../tutorials/build-your-first-workspace.md).

## Why Separate Vaults and Subdirectories

Storing every meeting note, half-formed idea, active task, and concept note in one flat folder creates friction.
Queries slow down, private errands leak into work reviews, and permanent notes turn into stale task graveyards.

`org-tools` solves these problems through two structural boundaries:

- **Multi-Vault Isolation (`work/` vs `private/`)**: Each domain lives in its own directory with an independent `.cache/org-cache.db` SQLite index and Git history.
- **Role-Specific Subdirectories**: Intake (`fleeting/`), commitments (`gtd/`), permanent concepts (`zettel/`), and time logs (`daily/`) stay cleanly separated inside each vault.

```mermaid
flowchart LR
    Spark["Raw Thought or Task"] --> Fleeting["fleeting/ (Unrefined Queue)"]
    Spark --> Inbox["gtd/inbox.org (Task Landing Pad)"]
    Fleeting -- "org fleeting to-zettel" --> Zettel["zettel/ (Permanent Concepts)"]
    Fleeting -- "org fleeting to-task" --> Inbox
    Inbox -- "org refile" --> Projects["gtd/projects/ & gtd/gtd.org"]
    Projects -- "org archive" --> Archive["*.org_archive (Completed History)"]
    Fleeting -. "log_to_daily = true" .-> Daily["daily/YYYY-MM-DD.org"]
```

## Canonical Directory Layout

Every vault follows the same predictable directory tree configured in [`.org-tools.toml`](../reference/configuration.md):

```text
~/org/
├── .org-tools.toml                # Shared workspace rules & [roam.directories]
├── work/                          # Work domain vault (--roam-dir work)
│   ├── .org-tools.toml            # Optional work-only overrides
│   ├── .cache/org-cache.db        # Disposable SQLite WAL + FTS5 index (git-ignored)
│   ├── gtd/                       # Actionable GTD system (gtd_subdir)
│   │   ├── inbox.org              # Unclarified task capture pad (:agenda:)
│   │   ├── gtd.org                # Single-step next actions & waiting items (:agenda:)
│   │   ├── projects.org           # Outline-based multi-step projects (:agenda:)
│   │   ├── habits.org             # Recurring org-habit routines (:agenda:)
│   │   ├── calendar.org           # Fixed-date appointments (:agenda:)
│   │   └── projects/              # One-file-per-project roam nodes (-t project)
│   ├── fleeting/                  # Luhmann intake queue (fleeting_subdir)
│   ├── zettel/                    # Permanent atomic concept notes (zettel_subdir)
│   ├── daily/                     # Date-stamped daily journals (daily_subdir)
│   ├── tech/                      # Architecture & debugging notes (-t technical)
│   ├── howto/                     # Step-by-step operational recipes (-t howto)
│   ├── people/                    # Contact & stakeholder notes (-t person)
│   └── places/                    # Location reference notes (-t place)
└── private/                       # Personal domain vault (--roam-dir private)
    └── gtd/ fleeting/ zettel/ daily/ ...
```

| Path                        | Built-In Role & Lifecycle                                                                                 |
| --------------------------- | --------------------------------------------------------------------------------------------------------- |
| `gtd/inbox.org`             | Receives quick tasks from `org roam gtd inbox` and `org roam capture -t inbox` before clarification.      |
| `gtd/gtd.org`               | Holds clarified single-action `NEXT` and `WAITING` tasks that do not belong to a larger project.          |
| `gtd/projects.org`          | Stores compact multi-step projects as level-1 headings when a full project file is unnecessary.           |
| `gtd/habits.org`            | Tracks recurring routines carrying `:STYLE: habit` and `.+1d` or `+1w` repeaters.                         |
| `gtd/calendar.org`          | Records hard date-specific commitments and milestones projected onto `org query agenda`.                  |
| `gtd/projects/<slug>.org`   | Dedicated `org-roam` v2 project nodes (`:TYPE: project`) for larger initiatives with notes and links.     |
| `fleeting/<ts>-<slug>.org`  | Temporary Luhmann scratchpad (`:STATUS: unrefined`) refined into `zettel/`, `gtd/inbox.org`, or trash.    |
| `zettel/<slug>.org`         | Evergreen atomic concept notes (`:TYPE: concept`) linked via `[[id:<uuid>][Title]]` without active tasks. |
| `daily/YYYY-MM-DD.org`      | Chronological journal notes and optional automatic capture logs (`log_to_daily = true`).                  |
| `tech/`, `howto/`           | Practical engineering notes (`-t technical`) and repeatable procedures (`-t howto`).                      |
| `people/`, `places/`        | Reference nodes for colleagues (`-t person`, useful for `WAITING` tasks) and locations (`-t place`).      |

## Dynamic `:agenda:` Filetag Lifecycle

Scanning every permanent note during daily agenda generation wastes I/O as a vault grows to thousands of files.
Instead, `org-tools` tags only files containing active commitments with `#+filetags: :agenda:`.

All `org` mutation commands (`org update`, `org roam gtd`, `org fleeting`, `org refile`, `org archive`) update `:agenda:` filetags automatically.
The five base GTD files (`inbox.org`, `gtd.org`, `projects.org`, `habits.org`, `calendar.org`) retain `:agenda:` permanently even when empty.
Every other file gains `#+filetags: :agenda:` when an active task appears and drops `:agenda:` once all tasks finish.
If an external editor modifies files directly, run `org roam sync-agenda-tags` to reconcile filetags across the vault.

## Four-Stage Owning Project Resolution

When `org next` groups or filters tasks by `--project`, it resolves each task's owning project in four stages:

1. **Explicit Property**: Checks `:PROJECT:` (supporting `[[id:<uuid>][Title]]` links) or `:PROJECT_ID:` on the task or its ancestors.
2. **Ancestor Project Heading**: Checks parent headings carrying the `PROJECT` keyword, `:project:` tag, `:TYPE: project`, or level-1 position inside `projects.org`.
3. **Enclosing Project File Node**: Checks whether the file carries `:TYPE: project`, `#+filetags: :project:`, or lives inside `gtd/projects/`.
4. **Category Fallback**: Falls back to inherited `:CATEGORY:`, buffer `#+CATEGORY:`, or the filename stem.
