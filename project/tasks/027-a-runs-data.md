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

# Task: A run's data — its time, its command and what it printed

| Field | Value |
|---|---|
| Status | Planned |
| Created | 2026-12-23 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-005](../plans/005-the-app-and-the-store-spike.md), Track 6 |

---

## Context

The app shows how long a live run has left, asks before it stops one, and shows what a finished one printed.
Read "What the app needs from a run" in the plan, up to "Stopping a run". The queue is `crates/core/src/queue.rs`,
its entry `state.rs`, the course of a run `drive.rs`, the journal `journal.rs`, the document `status.rs`.

A slot's file today keeps its content after the run lets go of it, until another run takes that slot. With a
command in it that would leave the command on disk, so this changes.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The entry's new fields, and `--secure` in one place | M |
| 2 | P0 | The moment the command starts | M |
| 3 | P0 | A slot's content goes with the run | S |
| 4 | P0 | The status leaves the command out, and gives 250 to the app | S |
| 5 | P0 | One run, in the core and in the binding | M |

### 1. The fields — P0

`QueueData` gains, each optional and absent when `None`: `timeout_ms`, `started_at` (RFC 3339, as `held_since`),
`argv`, and `argv_cut`, true only when `argv` is not whole. `formatVersion` stays 1.

One function bounds a command: whole items from the first while their JSON, escapes included, fits 8 KiB, the item
that does not fit cut at a character boundary, the rest dropped, and whether anything was. The entry's file
must stay far below the 64 KiB past which a reader, this version's or 0.2.0's, counts the slot as the whole budget.

Whether a run is secure is decided once: `RunContext::mint` takes the entrance's answer and joins the spec's own
`secure`; `journal::record_ended` and the queue entry both read it from the context, and `record_ended` loses its
parameter. The CLI's answer must be known before the context is minted, spec that cannot be read included.

### 2. The start — P0

`Backend::run` gains `started: &dyn Fn()`, called once, when the timeout's clock starts: in the container backend
after a release that succeeded, in the native one after the launcher was spawned. Not called for a run whose
command may or may not have started. `drive` passes a closure that writes `started_at` to the held slot, under
`queue.lock`. The moment is read before the lock is waited for. The wait is 250 ms at most, because the run is
not watched meanwhile; past it the field stays absent. Nothing here can fail the run.

### 3. The slot — P0

A `Slot` that is dropped empties its file while it still holds the slot's lock, under `queue.lock`, waited for 1 s
at most, so that no reader sees a held slot with no content. A run that takes a slot also empties every other
free slot it finds. A crash therefore leaves a command until the next run; say so in the doc comment.

### 4. The status — P0

`status::read` removes `argv` and `argvCut` from holders and waiters, before anything is cut, and does not set
`clipped` for it. It accepts up to 250 runs. `status::output`, which the command and the MCP tool call, keeps
refusing more than 100, and its default stays 20; the help and the tool's schema do not change. The binding's
`status` accepts 250. Measure the read of 250 entries of 8 KiB, and of 250 out of a journal of two 64 MiB files:
time and size.

### 5. One run — P0

The core reads one run by its `localName`: a holder or a waiter of the queue, else its line in either journal
file, else none. A name not of the form `RunContext::mint` gives, or the older one `owner_alive` accepts, is
refused before anything is read. The data directory passes the check `status::read` makes. The journal is read a
line at a time, as `recent` does, and an entry matches by its field and not by its text. Between a run letting go
of its slot and its line being written there is a moment when it is in neither: say so in the doc comment.

The binding gains `run(data_dir, local_name) -> Run?`. `Run` has the same `Entry` the status gives, from the same
code, whose `data_json` holds no output; `argv` and `argv_cut`, bounded by item 1's function, for a live run and
an ended one; `stdout` and `stderr`, each a text and whether it is whole; `changed_files`, each with its path, its
content if it had one, and whether that is whole. Every text is at most 1 MiB, cut at a character boundary, and
all the changed files' contents together at most 4 MiB, with the number left out given. "Not whole" joins this
cut and the run's own, `truncated`. Lenient as `Entry` is: a wrong type makes a field absent.

`Entry` gains `timeout_ms` and `started_at`.

## Acceptance

- The gate of dossier 026, whole, with the XCFramework and the Swift tests.
- The plan's Track 6 acceptance, each clause a test; both backends call `started`, checked in integration tests
  that need no more than the ones there; an entry with none of the new fields, exactly as 0.2.0 writes it, is read
  by the queue, the status and `run`, and counts its own ceiling.
- Class tests: a secret put in `argv` is searched for in every file of the data directory and in the whole status
  document, for each way of asking `--secure` and for none, while the run waits, while it holds and after it
  ends; a command of one huge item, of countless ones, of control characters, of multi-byte characters at the cut.
- The integration suite by target, without `container_service`. The tests that sample free disk space fail when
  anything else writes: run one alone before believing it.

## Limits

- One build directory, `target/`; the disk is nearly full. Delete Swift's `.build` at the end.
- `tests/container_service.rs` with `--features integration` stops every container on the machine: never run it.
- Files: `crates/`, `src/`, `tests/` (new tests; a changed expectation is a ruling in this dossier),
  `AGENTS.md`, this dossier.

## Implementation order

- [ ] Items 1 and 3
- [ ] Item 2
- [ ] Item 4
- [ ] Item 5
- [ ] The acceptance above

## Surprises & Discoveries

- Observation: a released slot keeps its content (`Queue::attempt` truncates only on the way in).
- Ruling: the status document does not carry the command of a live run, not even to the app — one document serves
  the app, the MCP tool and the pane, and the app asks for one run when it needs it — cost if wrong: one field.
- Ruling: `RunContext` carries whether the run is secure — the queue and the journal must never disagree on it —
  cost if wrong: one parameter back.
