---
vibe-ops-template: task@3
---

<!--
 Copyright (c) 2026 Danilo Borges (https://github.com/daniloborges)

 Licensed under the Apache License, Version 2.0 (the "License");
 you may not use this file except in compliance with the License.
 You may obtain a copy of the License at

 https://www.apache.org/licenses/LICENSE-2.0
-->

# Task: The container says which project it runs

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-23 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-006](../plans/006-run-provenance.md), the container's labels |

---

## Context

`container run` gets two labels of our own beside the three Orchard reads (`src/backend/container.rs`). The project's
name is the project's own claim: it reaches the command line only as the locator of the run's identifier, which the
scheme's `folder` pattern has checked, and never as a path on the host.

Done means: a run's container carries both, a run with no project name says so without naming a folder, and a declared
name with `=`, a comma, a space or a leading `-` changes no other argument.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | `local.explosive-sandbox.project`, or `.unnamed` with the case, and `.memory-mib` | S |

## Surprises & Discoveries

- Observation: the strings of Orchard 2.8.0's binary name four labels: `com.orchard.sandbox`, its `.owner` and
  `.network`, and `com.orchard.model.endpoint`. It gives ours no meaning of its own, so nothing here says that it
  groups by them.
- Ruling: our labels are under `local.explosive-sandbox.`, the prefix ADR-0001 gave the launchers — `com.orchard.` is
  another product's — cost if wrong: a rename, since no container outlives its run.
- Ruling: a run with no project name gets the key `unnamed` in place of `project` — a folder can be called
  `inline-files` — cost if wrong: a reader looks up two keys.
- Observation: `container` 1.8.0 takes a label value of 2,100 bytes, over the longest name and path a project can supply.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file.
