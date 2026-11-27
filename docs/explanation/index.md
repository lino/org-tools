<!--
Copyright (C) 2026 org-tools contributors
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Explanation

## Overview

**What you will learn:**

- Why `org-tools` is architected around pure-Rust line scanning, multi-vault separation, and layered configuration.
- Where to read the 12-section `arc42` architecture dossier and Architecture Decision Records (ADRs).

Explanation pages clarify background, design rationale, and architectural trade-offs.
Read these pages when you want a deeper mental model of how `org-tools` works rather than step-by-step instructions.
For practical procedures, see [How-to Guides](../how-to/index.md).

## Conceptual & Architectural Guides

| Topic                                                             | What It Explains                                                                                |
| ----------------------------------------------------------------- | ----------------------------------------------------------------------------------------------- |
| [Workspace & Multi-Vault Design](workspace-and-vault-design.md)   | Why vaults separate life domains, how subdirectories work, and 4-stage project resolution.      |
| [Configuration Layering & Scope](configuration-layering.md)       | Why defaults match Emacs, how 6 config layers merge, and how paths and landscapes resolve.      |
| [System Architecture (`arc42`)](architecture.md)                  | The 12-section `arc42` architecture dossier with context, building-block, runtime, and deploy.  |
| [Architecture Decisions (ADRs)](architecture-decisions.md)        | Context, choices, and trade-offs for `ADR-0001` through `ADR-0010`.                             |
