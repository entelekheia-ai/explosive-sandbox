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

# Task: The run-state contract — RunContext, the two entries, their schema and fixtures

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-22 |
| Author | Danilo Borges |
| Issue | none — the plan tracks it |
| Plan | [Plan-003](../plans/003-the-run-state-format.md), Track 1 |

---

## Context

Track 1 of Plan-003 freezes the format Tracks 2 and 3 write, and Plans 004 to 006 read. At the end, the
fixtures validate against the printed schemas in a round-trip test, every fixture is an envelope
`validate_envelope` admits, and the stage directory of a real run is its `data.localName`.

Files owned: `Cargo.toml`, `Cargo.lock`, `src/context.rs`, `src/project_name.rs`, `src/state.rs`,
`src/run.rs`, `src/main.rs`, `src/mcp.rs`, the signature of `src/queue.rs`, `tests/fixtures/run-state/`.

Gate: `cargo test`, `cargo test --features integration`, `cargo clippy --all-targets --features
integration -- -D warnings`, `cargo fmt --check`, `./scripts/check.sh`.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The identifier, the types, the schema and the fixtures | M |

### 1. The identifier, the types, the schema and the fixtures — P0

**What:** `RunContext::mint` at the three entrances; `QueueEntry` and `JournalEntry` as envelopes; the two
schema documents; fixtures for every verdict kind and every case with no project name.
**Why:** the queue, the journal and their readers are built against it.
**Change:** as in the plan's Design.

## Implementation order

- [x] P0 — `RunContext`, minted at the CLI, the MCP server and `queue-hold`
- [x] P0 — the types, the schema documents and the fixtures
- [x] P0 — the queue takes the entry, so Track 2 changes no signature

## Surprises & Discoveries

- Ruling: an entry on disk is read as an envelope with opaque `data`, never into the types it was written
  from, and its schema is open at every depth — two versions of the binary can share a data directory, and
  a refused entry would count as the whole budget or drop a journal line — cost if wrong: a misspelt field
  is ignored, not reported.
- Ruling: a spec the CLI cannot deserialise, malformed or with an unknown field, is `unreadable-spec` and
  its entry has no `argv` — nothing in it can be trusted to mean what the caller meant — cost if wrong: the
  journal line of such a refusal does not show the command.
- Ruling: `queue-hold` mints as `unreadable-spec`, and names `apple-container` as its backend — it is a
  hidden test command with no spec — cost if wrong: none outside the tests.
- Ruling: the repository is looked for upwards from the project, as git does, so a project inside a
  repository that covers a whole home directory is named by that repository — cost if wrong: its name
  carries the path below that repository.
- Ruling: `toml` is a new dependency, parse only — a hand-written reader of `Cargo.toml` would be a second
  grammar to keep right on untrusted input — cost if wrong: one dependency to drop.
- Observation: `owner_alive` read only the old `r<pid>-<nanos hex>-<counter>` form. With the new local name
  it would have answered `None` and the orphan sweep would have stopped silently. It reads both forms, so
  stages left by version 0.1.2 are still removed.
- Deferred minor: a repository whose name starts with a dot, such as `.github`, is refused by the scheme's
  `folder` pattern, so it falls back to the manifest and then to `unnamed-project`.
- Reviewed: 4c29986..c3c9c79, on Opus with the security lens. One BLOCKER, three SHOULD-FIX, five NOTE.
  Fixed: a later version's field or enum value inside the embedded verdict made the entry unreadable (1, 2);
  an untrusted project could supply an identifier of 2 MB (3); a `.git` file could name the run after any
  repository (5); an unterminated quote was accepted (9); the ordering of `when` was not tested (7). The
  pending-cap refusal went to [016](./016-the-journal.md) (8).
- Ruling: the plan's promise about tokens in a remote covers its user-info only — one written in the path
  cannot be detected — cost if wrong: such a token is recorded in the identifier.
- Ruling: a repository made with `--separate-git-dir`, or a worktree moved by hand, is not believed and
  falls back to the manifest — its directory does not name it back — cost if wrong: two names for one
  project.
- Deferred minor: Plan-006 says its journal identifier drops `state=none`, and then the queue's identifier
  does not cover it (`covers` is false; keeping `state=none` beside `over=` gives true). Nothing changes
  here; Plan-006 has to keep it.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file.
