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

# Task: The journal — record, rotation, recent and --secure

| Field | Value |
|---|---|
| Status | Planned |
| Created | 2026-12-22 |
| Author | Danilo Borges |
| Issue | none — the plan tracks it |
| Plan | [Plan-003](../plans/003-the-run-state-format.md), Track 3 |

---

## Context

Track 3 of Plan-003, over the contract of [014](./014-the-run-state-contract.md). The plan's section "The
journal" is the spec.

Files owned: `src/journal.rs` (new), `src/main.rs`, `src/mcp.rs`, `src/data.rs`, the journal half of
`src/state.rs`, `tests/journal.rs` (new), `tests/fixtures/run-state/journal-*.json`, `README.md`,
`AGENTS.md`. Track 2 owns `src/queue.rs` and runs at the same time in another worktree.

Gate: `cargo test`, `cargo clippy --all-targets --features integration -- -D warnings`,
`cargo fmt --check` and `./scripts/check.sh`; the caller runs `cargo test --features integration`.
A security review on the strongest model reads the track before it merges.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | `journal::record`, the rotation and `journal::recent` | M |
| 2 | P0 | The calls at both entrances | S |
| 3 | P0 | `--secure` | S |
| 4 | P1 | The measurement, and the documents | S |

### 1. `journal::record`, the rotation and `journal::recent` — P0

**What:** one line per run in `<data>/journal/runs.jsonl`, at most two files.
**Why:** nothing records a run after it ends.
**Change:** `data::check_private` holds before anything is written. The directory is 0700 and the files
0600, opened through the directory's descriptor with `O_NOFOLLOW`, with the ownership and mode check the
queue directory has (reuse it, do not copy it). The lock covers the count, the rotation and the append. The rotation comes
first, when the file has 1000 lines or the line would take it past 64 MiB, so a file exceeds that size only
when a single line does. A file whose last line was cut by a crash gets a newline before the append.
`recent` returns `StoredEntry` values, newest first across both files, skips a line that is not an
envelope, and creates nothing.

### 2. The calls at both entrances — P0

**What:** every verdict `run` and `sandbox_run` return is recorded, the pending-cap refusal and the
unreadable spec included. A failure to record goes to stderr and changes neither the verdict nor the exit
code.
**Why:** `src/run.rs` has no single return.
**Change:** in `sandbox_run` the mint and the record run on a blocking thread, for the pending-cap refusal
too. Those refusals go one at a time, behind an async lock taken before the thread: a blocking thread for
each would undo the cap that refused them.

### 3. `--secure` — P0

**What:** a flag on `run` and on `mcp`; `JournalData` gains `omitted`, absent without the flag.
**Why:** the maintainer wants everything or nothing, with no redaction.
**Change:** as the plan's section says; one more fixture shows it.

### 4. The measurement, and the documents — P1

**What:** the size in bytes of a real line at the truncation limits, default and maximum, plain text and
worst-case escaping, written here. `README.md` documents the journal, what it stores and `--secure`; the
source-of-truth table in `AGENTS.md` gains the journal's row.
**Why:** the plan asks for the number, and a user must know that output is written to disk.

## Implementation order

- [ ] P0 — `src/journal.rs`
- [ ] P0 — the entrances
- [ ] P0 — `--secure`
- [ ] P1 — the measurement and the documents

## Surprises & Discoveries

- Ruling: `--secure` is a flag of the two commands, not a field of the run spec — the maintainer asked for a
  flag, and a field would change the published spec — cost if wrong: an MCP client cannot ask for it on one
  run.
- Ruling: `--secure` keeps the project's path and identifier — they say which project ran, and hold nothing
  the caller typed as a command — cost if wrong: a path that is itself sensitive is recorded.
