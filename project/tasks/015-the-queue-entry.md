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

# Task: The queue entry — the slot file, the waiting files and the snapshot

| Field | Value |
|---|---|
| Status | Planned |
| Created | 2026-12-22 |
| Author | Danilo Borges |
| Issue | none — the plan tracks it |
| Plan | [Plan-003](../plans/003-the-run-state-format.md), Track 2 |

---

## Context

Track 2 of Plan-003, over the contract of [014](./014-the-run-state-contract.md). `Queue::acquire_unless`
already takes the run's `QueueEntry` and still writes only the ceiling as text. The plan's section "The
queue entry" is the spec.

Files owned: `src/queue.rs`, `tests/queue.rs`. The one other edit allowed is `src/run.rs`'s test
`a_cancelled_run_leaves_the_queue_and_never_takes_the_slot`, which reads the slot file as text, and the
`expect(dead_code)` on `Envelope::to_line` in `src/state.rs`, which must go once the queue calls it.

Gate: `cargo test`, `cargo clippy --all-targets --features integration -- -D warnings`,
`cargo fmt --check` and `./scripts/check.sh`; the caller runs `cargo test --features integration`.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The slot file is the queue entry | S |
| 2 | P0 | The waiting files and their sweep | M |
| 3 | P0 | `queue::snapshot` | M |

### 1. The slot file is the queue entry — P0

**What:** the slot holds `QueueEntry::to_line` with `heldSince` set; admission reads the slot as a
`StoredEntry` and takes only `data.ceilingMiB`, so an entry of a later version still counts what it holds.
**Why:** a held slot says who holds it.
**Change:** an entry that does not parse still counts as the whole budget. The text a 0.1.2 binary writes,
a bare number, is such an entry. Reads of a slot or waiting file are bounded (64 KiB).

### 2. The waiting files and their sweep — P0

**What:** before its first attempt a run writes its entry, without `heldSince`, to
`queue/waiting/<localName>.json`, through a temporary file and a rename; the file goes on every exit —
admitted, timed out, cancelled, an I/O error. An admission removes waiting files whose `pid` is dead.
**Why:** a waiter is visible, and a dead one is not.
**Change:** the directory is 0700, opened as `open_queue_dir` opens the queue, and every file in it is
reached through its descriptor, following no link. A temporary file a dead process left is swept too. The
sweep removes only names shaped as a local name; a live pid keeps its file. `NeverFits` leaves no file. A
waiting file that cannot be written does not refuse the run: the file is a description, the lock is the
truth.

### 3. `queue::snapshot` — P0

**What:** `queue::snapshot(dir)` returns the holders and the waiters under the mutex, as the plan says. A
held slot whose entry does not parse is still reported as held, with no entry. Holders and waiters are
`StoredEntry` values, passed on with every field.
**Why:** Plan-004 reads it.
**Change:** it looks at every `slot-<n>` file present, takes no policy, creates nothing when the queue
directory does not exist, and releases each lock it takes before it returns.

## Implementation order

- [ ] P0 — the slot file
- [ ] P0 — the waiting files
- [ ] P0 — the snapshot
- [ ] P0 — two-process tests in `tests/queue.rs`: a holder and a waiter seen on disk and by `snapshot`;
      the waiter's file gone when admitted, timed out and cancelled; a killed holder is no holder; a killed
      waiter's file is swept by the next admission

## Surprises & Discoveries
