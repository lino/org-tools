<!--
Copyright (C) 2026 org-tools contributors
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Changelog

All notable changes to `org-tools` are documented in this file.
Historical releases (`0.1.0` through `0.3.0`) summarize major capabilities at a high level, while releases from `0.4.0` onward record detailed user-visible changes.

## [Unreleased]

### Fixed

- `org archive` now plans all moves before writing. It excludes shared destinations from source scans, combines same-file moves into a single replacement, reuses existing destination headings, and preserves relative subtree levels and literal blocks. Subsequent runs skip subtrees carrying `:ARCHIVE_TIME:`.
- Archive, calculation, refile, clock and GTD clarification check file snapshots before replacing files and report failures during rollback. Formatting, property, tag and single-file state edits also reject stale snapshots. Rollback preserves the original line endings. Archive cache updates cover destinations as well as sources.
- `org update calc` now preserves the newline before `#+TBLFM:`, edits only target cells, and ignores formulas inside literal blocks. Headerless tables include the first row. A formula error prevents writes across the entire batch. Numeric identifiers, currency strings, indentation and unrelated cells retain their original spelling.
- Formatting protects all seven literal block families, including trailing whitespace. Mixed-case delimiters match, unrelated end markers no longer close a block, and unfinished blocks remain protected through the end of the document.
- Formatting and dependency audits now exit with code 2 for incomplete required inputs. A failed workspace read no longer produces a clean dependency report. Overlapping inputs are deduplicated.
- `org fmt check --format json` now writes one array across all files, including `[]` for clean checks. With `--fix`, progress goes to stderr and JSON reports the remaining diagnostics. Use `org fmt format` for formatted text on stdin.

### Changed

- Local verification and Linux CI use the same `mise run verify` task with Rust 1.99.0.

## [0.4.0] — 2026-11-27

### Added

- **`org query dep-health`**: Read-only workspace audit of `:BLOCKER:` and `:TRIGGER:` health with `org query dep-health [PATHS...] --workspace <vault> [--check-reciprocal] [--format human|json|locator]`.
  - Reuses the `why-blocked` expression diagnostics and finder resolver across every `.org` file, and reports `dangling-reference`, `ambiguous-reference`, `duplicate-id`, `cycle`, and `unsupported-expression` findings with property, file, line, and locator in stable sorted JSON; cycles are detected independent of TODO state.
  - Positional paths only limit where findings are reported; resolution still spans the whole workspace, and a cycle is reported when any member is in scope.
  - `--check-reciprocal` (alias `--reciprocal`) opts in to `missing-reciprocal` findings for blockers whose target has no `:TRIGGER:` pointing back; it is off by default.
  - Never writes Org files; exits `0` without findings, `1` with findings, and `2` for an invalid workspace or path.
  - Published `dep-health` (`schemas/org-dep-health-output.schema.json`) via `org schema`; shell completions, manpage, and usage docs cover the new subcommand.
- **`org query why-blocked`**: Explain why one entry is blocked with `org query why-blocked <locator> --workspace <vault> [--format human|json|locator]`.
  - Walks the `:BLOCKER:` chain across every `.org` file in the workspace and returns ordered prerequisite paths (direct blocker first) plus the first actionable leaves; completed prerequisites are omitted.
  - Reports missing IDs, ambiguous IDs, dependency cycles, and unsupported expressions as distinct diagnostics (`missing-id`, `ambiguous-id`, `cycle`, `unsupported-expression`) carrying the locator, file, and line of the entry that holds the offending `:BLOCKER:`.
  - Leaves trigger evaluation and TODO transitions unchanged.
- **`org_query_why_blocked` MCP tool**: The MCP server now exposes 17 tools; the new read-only tool returns the same structured result as the CLI (plus `telemetry`) and is confined to the session workspace.
- **`org query blocked --workspace`**: Resolves dependencies across the whole workspace with the same evaluation as `why-blocked`; positional paths only filter which blocked entries are displayed, so a blocker outside the display scope still resolves.
- **JSON Schema**: Published `why-blocked` (`schemas/org-why-blocked-output.schema.json`) via `org schema`; shell completions, manpage, and usage docs cover the new subcommand.
- **`org update dep batch`**: Batch-wire multiple symmetric `org-edna` `:BLOCKER:` and `:TRIGGER:` dependencies in one workspace invocation (`--workspace`, `--input <file|->`, `--dry-run`, `--format human|json`, `--no-cache`).
  - Loads the workspace snapshot once, resolves all heading locator forms (`id:`, `::#custom-id`, `::*/outline`, `::line`) against the original snapshot, and enforces workspace boundaries.
  - Mints missing heading RFC 9562 UUIDv4 `:ID:` properties in memory and reuses them across edges.
  - Rejects missing, ambiguous, file-node, duplicate-ID, self-dependency, trigger-state-conflict, and combined-graph cycle inputs with zero file or cache writes and indexed diagnostics (`edges[i].blocker` / `edges[i].blocked`).
  - Verifies disk snapshots before per-file atomic replacement, reports partial writes (`written_paths` / `pending_paths`), refreshes `WorkspaceCache` via write-through sync with separate cache-failure reporting, and exports bounded-label OpenTelemetry OTLP/HTTP metrics when `OTEL_EXPORTER_OTLP_ENDPOINT` is configured.
- **`org roam gtd clarify`**: Clarify inbox entries with `org roam gtd clarify [LOCATOR] [--state <KW>] [--scheduled <SPEC>] [--deadline <SPEC>] [--property KEY=VALUE]... [--to <DEST>] [--as-root] [--no-agenda-sync] [--workspace <DIR>] [--dry-run] [--format human|json]`, reusing the set-state, planning, set-property, and refile behavior.
  - `--input <file|->` accepts a strict JSON request (`items[].locator|state|scheduled|deadline|properties|to|as_root`) so one invocation can refile several inbox entries to different destinations with distinct states, dates, and properties.
  - Locators piped on stdin share the flag edits and destination; the single-locator form works without `--input`.
  - Stages every item in memory in order (later items see earlier refiles) and replaces files only when all items validate; any missing locator, invalid edit, or unresolvable destination yields exit code `2` with zero writes, and write failures restore already-written files.
  - Returns per-item status (`applied`, `planned`, `unchanged`, `rejected`, `skipped`), stable `final_locator` values (`id:` when available), file and line, `files_written`, `files_planned`, and indexed diagnostics; `--dry-run` reports the plan without writing.
- **JSON Schemas**: Published `gtd-clarify-input` (`schemas/org-gtd-clarify-input.schema.json`) and `gtd-clarify-output` (`schemas/org-gtd-clarify-output.schema.json`) via `org schema`; shell completions, manpage, and usage docs cover `org roam gtd clarify`.
- **Collector-Optional OpenTelemetry OTLP/HTTP Metrics**: Replaced local Prometheus `.prom` textfile dumps in `org lsp` and `org update dep batch` with official Rust OpenTelemetry OTLP/HTTP (`/v1/metrics`) instruments (`orgfmt.lsp.*` and `orgfmt.dep_batch.*`) carrying UCUM units and bounded attributes. Telemetry exists to measure operational and test performance and stays private by default: when `OTEL_EXPORTER_OTLP_ENDPOINT` is unset or `OTEL_SDK_DISABLED=true`, export auto-disables with zero files or network connections.
- **JSON Schemas**: Published `dep-batch-input` (`schemas/org-dep-batch-input.schema.json`) and `dep-batch-output` (`schemas/org-dep-batch-output.schema.json`) via `org schema`.
- **`org update dep batch` task creation**: A request may now declare `tasks` (`alias`, `destination`, `title`, optional `keyword`, `tags`, `id`) that are created as the last child of an existing destination heading, plus an optional `request_id`; edge endpoints may reference them as `alias:<name>`.
  - Stages created headings into one derived snapshot so new headings, `:ID:` values, edges, trigger states, and the combined `:BLOCKER:` graph are validated together; duplicate or malformed aliases (`DUPLICATE_ALIAS`, `INVALID_TASK`), unknown aliases (`UNKNOWN_ALIAS`), unresolved destinations, and cycles reject the request with zero writes. Edge-only requests are unchanged.
  - Returns the alias-to-ID mapping (`aliases`) and per-task `tasks` results (`created` or `reused`, `id`, `locator`, `file`, `line`, `provisional` under `--dry-run`) alongside the effective `request_id`.
  - Makes exact retries idempotent: created headings persist `:BATCH_REQUEST:` and `:BATCH_ALIAS:`, and a caller-provided task `id` reuses its heading, so a repeated request reports `noop` without duplicate headings or edges.
  - Updated the `dep-batch-input` and `dep-batch-output` JSON Schemas, usage guide, architecture notes, manpage, and how-to examples.
- **Documentation & Navigation**: Reorganized the Zensical documentation site into Tutorials, How-to Guides, Reference, and Explanation with top-level `navigation.tabs`, added configuration and directory-structure guides, and added this changelog.

### Fixed

- **UTF-8 Keyword Boundary Panics**: Replaced byte-offset `&str` slicing with byte-safe ASCII prefix matching (`starts_with_ascii_ci` / `after_ascii`) across 10 lint rules (`duplicate_name`, `invalid_babel_call`, `invalid_image_alignment`, `invalid_table_formula`, `missing_export_backend`, `missing_src_language`, `non_existent_setupfile`, `obsolete_include_markup`, `suspicious_language`, `unknown_options_item`) plus `gtd_roam` and `include` parsing, preventing panics when multibyte UTF-8 characters straddle keyword offsets (thanks to [@dasTholo](https://github.com/dasTholo) for identifying and fixing the lint-rule panics in a fork).
- **Windows & Rust 1.100 Portability**: Added `USERPROFILE` fallback when expanding `~/` and `HOME` on Windows, emitted RFC 8089 `file:///C:/` URIs in LSP, gated Unix shell syntax probes on Windows, calibrated Windows NTFS cold-rebuild CI test ceilings, and resolved Rust 1.100 clippy lints.

## [0.3.0] — 2026-11-12

### Added

- **Built-in Language Server Protocol (`org lsp`)**: UTF-16 document store, live diagnostics, formatting, code actions, document and workspace symbols, links, go-to-definition, backlink references, folding, context-aware completion, hover previews, workspace rename, and semantic tokens.
- **Dynamic Shell Completions (`org complete`, `org --completions`)**: SQLite-backed workspace-aware completions for Bash, Zsh, and Fish.
- **Multi-Directory `org-roam` Vaults, GTD & Fleeting Notes**: Multi-directory vault support, `org next` action navigator, `org roam gtd`, hierarchical capture templates (`org roam capture`), and Luhmann fleeting note queue (`org fleeting`).
- **Incremental Cache, Vault-Wide Link Validation & Scope Evaluator**: Auto-incremental BLAKE3 `WorkspaceCache` with write-through sync, file/heading `org update add-id`, `--id-scope` vault link validation, level-0 file nodes with FTS5 BM25 search, composable `:SCOPE:` filtering, `org --version`, Unix manpages (`man 1 org`, `man 5 org-tools.toml`), and Zensical documentation.

### Fixed

- Normalized CRLF and CR line endings to LF on read and atomic write, and fixed `W023` file-link splitting and `W004` inline-verbatim suppression.

## [0.2.0] — 2026-11-08

### Added

- **Zero-Emacs MCP Server & SQLite Cache**: Built-in `org mcp` stdio JSON-RPC 2.0 server and incremental SQLite + FTS5 workspace cache.
- **Agenda, Planning, Clocking & Refiling**: Multi-day `org query agenda` with repeaters and `org-habit` graphs, `set-scheduled` / `set-deadline`, `:LOGBOOK:` state logging, active `org clock in|out|cancel` with effort variance, `org refile`, `org query columns`, and cross-file `#+INCLUDE:` expansion (`E003`).
- **`org-roam` v2 & `org-edna` Graphs**: `org roam node|backlinks|links|graph`, cross-file `:TRIGGER:` cascades, `org update dep add|remove`, `org show`, and Mermaid-aware `org export md`.
- **Distribution**: GoReleaser v2 multi-architecture release archives, `.deb`/`.rpm` packages, Homebrew Cask tap, and GHCR container runtime.

## [0.1.4] — 2026-03-22

### Added

- Initial stabilization releases (`0.1.0` through `0.1.4`) shipping the standalone pure-Rust `org` CLI with `org fmt` (9 format rules and 30+ lint rules with protected block regions), `org query`, `org update`, `org clock`, `org archive`, `org export` (iCalendar / JSCalendar), and `#+TBLFM:` table evaluation.
