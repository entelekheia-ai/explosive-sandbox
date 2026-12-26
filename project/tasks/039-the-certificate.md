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

# Task: The certificate in the journal

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-23 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-006](../plans/006-run-provenance.md), Track 3 and the runs with no project name |

---

## Context

The members and the hashes of a stage reach the journal's line: `over=` in the identifier, `sets.over`, and `stageMs`,
`files` and `changed` in `data` (`crates/core/src/state.rs`). A run with no project name is
`ref:unknown:explosive-sandbox:<case>`.

Done means: `tests/provenance.rs` passes on both backends, and every example under `tests/fixtures/run-state` holds.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The types, and what `--secure` leaves out | M |
| 2 | P0 | The way from the stage to the journal | S |
| 3 | P0 | The status, without names of files | S |

## Surprises & Discoveries

- Ruling: the status document leaves out `sets` and the list of changed files of a run that ended, and does not call
  that clipped — a model reads the view, and the workload chooses the names — cost if wrong: a reader of the status that
  wants them asks for the run.
- Ruling: the status still shows `inline-files` as the project of such a run, without the prefix — the app and the pane
  see no change — cost if wrong: none.
- Observation: the binary of 0.2.0 reads the new lines, the unnamed form included.
- Reviewed: cf942a0, security and product claims. Fixed: the hash of a worktree's `.git` file in a `secure` line, and names a
  later version could add to `files` and `changed` in the status.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file.
