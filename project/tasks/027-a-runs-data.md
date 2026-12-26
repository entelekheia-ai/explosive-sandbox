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
| Status | In Progress |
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

- [x] Items 1 and 3
- [x] Item 2
- [x] Item 4
- [x] Item 5
- [x] The acceptance above

## Surprises & Discoveries

- Observation: a released slot keeps its content (`Queue::attempt` truncates only on the way in).
- Ruling: the status document does not carry the command of a live run, not even to the app — one document serves
  the app, the MCP tool and the pane, and the app asks for one run when it needs it — cost if wrong: one field.
- Ruling: `RunContext` carries whether the run is secure — the queue and the journal must never disagree on it —
  cost if wrong: one parameter back.
- Ruling: in `tests/mcp_bounds.rs`, `a_cancelled_run_queued_behind_a_held_slot_never_takes_it` kills the holder
  where it let it end by itself — it reads the holder's entry in the free slot as the proof that nobody took the
  slot, and only a killed holder still leaves one; what it asserts is the same — cost if wrong: one test's
  set-up.
- Ruling: the changed expectation is one, in `drive.rs`: `a_cancelled_run_leaves_the_queue_and_never_takes_the_slot`
  reads the slot before the holder lets go of it and not after, since a released slot is now empty; what it
  asserts is the same — cost if wrong: one line moved.
- Ruling: a slot whose run ended while another process held `queue.lock` for over 1 s keeps its content and is
  released — emptied without the lock it could be seen held and empty, which counts as the whole budget — cost
  if wrong: the command stays until the next run takes a slot, as after a crash.
- Ruling: the slot is unlocked explicitly, inside the lock on the queue, and so is every lock of the queue — a
  child process being started can hold a copy of the descriptor, and a slot that is empty and still locked
  counts as the whole budget — cost if wrong: one call each.
- Ruling: the run that takes a slot empties every free `slot-<n>` file present and not only those under
  `maxConcurrent` — a cap lowered since would leave a command there for good — cost if wrong: one listing.
- Ruling: `startedAt` is written in place, the bytes past the old end first, and the old entry is put back on an
  error — a full disk would otherwise leave the slot unreadable — cost if wrong: one function.
- Ruling: the timeout's clock is read before `started` is called, so the 250 ms count against the timeout —
  otherwise a run could last longer than its limit — cost if wrong: the order of two lines in each backend.
- Ruling: `QueueEntry::of_run` makes the entry with the command, and `waiting` stays as it was for the hidden
  `queue-hold` — cost if wrong: one function.
- Ruling: the item of a command that is cut to nothing is left out, `argvCut` saying so — an empty item would be
  an argument nobody gave — cost if wrong: one condition.
- Ruling: a run's name with a `+` in it is refused, and `owner_alive` no longer accepts it — the number parsers
  take a sign, and no version wrote one — cost if wrong: one condition.
- Ruling: `stdout` and `stderr` are absent, not empty, for a run that has not ended and for one stored with
  `--secure` — an empty whole text would say that nothing was printed — cost if wrong: one condition.
- Ruling: a changed file whose content does not fit in what is left of the 4 MiB is left out and counted, and a
  later one that fits is still given; the paths together are at most 1 MiB, and a file past that is left out
  too — countless empty files would otherwise have no bound — cost if wrong: one condition.
- Ruling: a `truncated` that is missing or is no boolean makes its text not whole — "whole" is a claim — cost if
  wrong: one comparison.
- Ruling: the record of a text is `RunText` in the binding, and not `Text` — SwiftUI has a `Text` — cost if
  wrong: one name.
- Ruling: new fixtures and tests are in files of their own, and the fixtures there were stay as 0.2.0 writes
  them, which the tests of an entry without the new fields read — cost if wrong: two files.
- Observation: 0.2.0's `status` passes on every field of a live entry, so over a shared data directory it shows
  the command of a live run this version started without `--secure`. Seen with the released binary; nothing on
  this side can change it but leaving the command out of the file.
- Observation: `Queue::attempt` waits for `queue.lock` with no limit, whatever the run's deadline says, as it
  did before this task: a process stopped while it holds that lock stops every run that asks for a slot. So does
  `queue::snapshot`, and with it the binding's `status` and `run`.
- Observation: a run killed while it waits leaves its command in `queue/waiting/` until the next admission, as a
  killed holder does in its slot; a run ended by Ctrl-C counts as killed.
- Observation: no test fails when `Slot::drop` releases the slot a moment after the queue's lock instead of
  before: the window is two system calls. The comment there holds the order.
- Checked against the released 0.2.0 over one data directory: it counted a new holder by its own ceiling, took
  slots beside it, and this version read its holders. Help texts, the tools' list and every schema but
  `queue-entry` are the same as before the task.
- Observation: in Swift, `run` inside a class with a `run` of its own, an `XCTestCase` for one, has to be written
  `ExplosiveSandboxCore.run`.
- Measured, release build, a read of 250 runs, three times each: 250 entries of 8 KiB, 6 to 7 ms; out of two
  files of 64 MiB with 128 lines each, 326 to 328 ms and 109 MB resident; with 1000 lines each, 148 to 155 ms and
  26 MB. The document is 2.0 MB as JSON in all three. The read of one run that is not there, which goes through
  both files, took 0.8 ms, 239 ms and 216 ms, in 3 MB.
- Observation: in a whole run of the binary's integration tests, the two container tests that sample the whole
  disk (a deleted but open file, a gigabyte into `/work`) fail in some runs: in 3 of 6 on the code before this
  task. Alone each passed. Once `hdiutil create` failed in `the_next_container_stage_detaches_a_dead_runs_image`,
  which passed alone too.
- Measured: `cargo test --workspace` went from 329 tests to 358, the Swift package from 8 to 11.
- Reviewed: 6d0e434..0f42989, security, on the strongest model: no BLOCKER, no MAJOR, one MINOR and three NOTE.
  Forty seconds of 8 processes with 210 kills, 129 stops and 165 runs of 0.2.0 broke no rule of the queue.
- Ruling: a run holds a lock on its waiting file while it waits, and a file with `timeoutMs` and no lock is
  a dead run's, whatever its pid says (finding 1: with the pid in use again, after a restart for one, the command
  stayed for good and the status showed a run that was not there) — a lock needs no process start time, which the
  portable core cannot read — cost if wrong: one function.
- Ruling: a changed file counts for 32 bytes of path at least (finding 3: files with no path had no bound) — cost
  if wrong: one constant.
- Observation: an admission by 0.2.0 empties only the slot it takes, so a killed run's command can outlive it
  (finding 2); the head of `queue.rs` says so.
- Deferred minor: the journal's readers take a line whole, whatever its length (finding 4): 1 GiB in one line took
  1 GiB of memory. No workload can write there, and it was so before this task.
- Measured, after the review's fixes: 360 tests in the workspace, 11 in Swift; the integration targets but
  `container_service` passed, except the two that sample the whole disk, which passed twice each alone.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file.
