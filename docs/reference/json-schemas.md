<!--
Copyright (C) 2026 org-tools contributors
SPDX-License-Identifier: GPL-3.0-or-later
-->

# JSON Schema Catalog

This page lists every embedded JSON Schema Draft 2020-12 contract (`additionalProperties: false`) shipped inside the `org` binary.
For step-by-step validation workflows, see [Export and Validate JSON Schemas](../how-to/validate-json-schemas.md).

## Registered Schemas (`org schema --list`)

Every schema declares `"$schema": "https://json-schema.org/draft/2020-12/schema"` and validates the matching `--format json` CLI output:

| Canonical Name       | Accepted Aliases         | Repository Schema File                        | Matching Command Output                     |
| -------------------- | ------------------------ | --------------------------------------------- | ------------------------------------------- |
| `diagnostic`         | `fmt`, `diagnostics`     | `schemas/org-fmt-output.schema.json`          | `org fmt check --format json`               |
| `query`              | `entry`, `entries`       | `schemas/org-query-output.schema.json`        | `org query search\|next\|inbox\|waiting`    |
| `agenda`             | `org-agenda-output`      | `schemas/org-agenda-output.schema.json`       | `org query agenda --format json`            |
| `columns`            | `org-columns-output`     | `schemas/org-columns-output.schema.json`      | `org query columns --format json`           |
| `show`               | `org-show-output`        | `schemas/org-show-output.schema.json`         | `org show --format json`                    |
| `blocked`            | `org-blocked-output`     | `schemas/org-blocked-output.schema.json`      | `org query blocked --format json`           |
| `stuck`              | `org-stuck-output`       | `schemas/org-stuck-output.schema.json`        | `org query stuck --format json`             |
| `deps`               | `dependencies`           | `schemas/org-deps-output.schema.json`         | `org query deps --format json`              |
| `why-blocked`        | `org-why-blocked-output` | `schemas/org-why-blocked-output.schema.json`  | `org query why-blocked --format json`       |
| `dep-health`         | `org-dep-health-output`  | `schemas/org-dep-health-output.schema.json`   | `org query dep-health --format json`        |
| `clock-report`       | `clock_report`           | `schemas/org-clock-report-output.schema.json` | `org clock report --format json`            |
| `clock-status`       | `clock_status`           | `schemas/org-clock-status-output.schema.json` | `org clock status --format json`            |
| `mutation`           | `update`, `archive`      | `schemas/org-mutation-output.schema.json`     | `org update *`, `org refile`, `org archive` |
| `jscalendar`         | `jscal`                  | `schemas/org-jscalendar-output.schema.json`   | `org export jscal`                          |
| `roam`               | `org-roam-output`        | `schemas/org-roam-output.schema.json`         | `org roam node\|backlinks\|links\|graph`    |
| `fleeting`           | `org-fleeting-output`    | `schemas/org-fleeting-output.schema.json`     | `org roam fleeting\|capture --format json`  |
| `dep-batch-input`    | `org-dep-batch-input`    | `schemas/org-dep-batch-input.schema.json`     | `org update dep batch --input <FILE\|->`    |
| `dep-batch-output`   | `org-dep-batch-output`   | `schemas/org-dep-batch-output.schema.json`    | `org update dep batch --format json`        |
| `gtd-clarify-input`  | `org-gtd-clarify-input`  | `schemas/org-gtd-clarify-input.schema.json`   | `org roam gtd clarify --input <FILE\|->`    |
| `gtd-clarify-output` | `org-gtd-clarify-output` | `schemas/org-gtd-clarify-output.schema.json`  | `org roam gtd clarify --format json`        |

`dep-batch-input` accepts optional `tasks` and a `request_id`. Tasks are created under existing destinations and addressed from edges as `alias:<name>`. `dep-batch-output` adds the `aliases` mapping, per-task `tasks` results, and the effective `request_id`.

## Inspection Commands

| Command                                | Purpose                                                                 |
| -------------------------------------- | ----------------------------------------------------------------------- |
| `org schema --list`                    | Print all registered schema names, file paths, and descriptions.        |
| `org schema --list --format json`      | Emit the schema catalog as a JSON array for scripting.                  |
| `org schema <NAME>`                    | Print the JSON Schema Draft 2020-12 document to `stdout`.               |
| `org schema <NAME> --output <PATH>`    | Write the schema to `<PATH>`, creating parent directories automatically. |
