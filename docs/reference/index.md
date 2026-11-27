<!--
Copyright (C) 2026 org-tools contributors
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Reference

## Overview

**What you will learn:**

- Where to look up exact `org` subcommands, flags, exit codes, and rule identifiers.
- Where to find every `.org-tools.toml` key, environment variable, JSON Schema, and domain term.

Reference pages provide accurate, structured technical facts for fast lookup while you work.
They describe the machinery directly without tutorial walkthroughs or opinionated workflows.
For step-by-step instructions, see [How-to Guides](../how-to/index.md).

## Reference Catalog

| Reference Page                                          | Contents                                                                                      |
| ------------------------------------------------------- | --------------------------------------------------------------------------------------------- |
| [CLI & Rule Reference](cli-and-rules.md)                | Every `org` subcommand, global flag, exit code (`0..3`), format rule, and lint rule.          |
| [Configuration Reference](configuration.md)             | All `.org-tools.toml` tables, keys, defaults, built-in templates, `${...}` vars, and env vars.|
| [JSON Schema Catalog](json-schemas.md)                  | All 16 embedded JSON Schema Draft 2020-12 contracts (`org schema --list`).                    |
| [Glossary & Abbreviations](glossary.md)                 | Alphabetical definitions and expansions for every Org-mode and protocol acronym.              |
| [Changelog](changelog.md)                               | Release history and detailed summary of user-visible changes per version.                     |

## Native Terminal Documentation

`org-tools` also ships native reference documentation directly in your terminal:

- Run `org --help` or `org <subcommand> --help` for live flag summaries.
- Run `man 1 org` for the complete Unix command manual page.
- Run `man 5 org-tools.toml` for the configuration file manual page.
- Run `org schema --list` to inspect embedded JSON Schema contracts.
