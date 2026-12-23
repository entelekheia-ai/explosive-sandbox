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
a bare number, counts as the ceiling it is. Reads of a slot or waiting file are bounded (64 KiB).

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

- [x] P0 — the slot file
- [x] P0 — the waiting files
- [x] P0 — the snapshot
- [x] P0 — two-process tests in `tests/queue.rs`: a holder and a waiter seen on disk and by `snapshot`;
      the waiter's file gone when admitted, timed out and cancelled; a killed holder is no holder; a killed
      waiter's file is swept by the next admission (partial: see the first ruling)

## Surprises & Discoveries

Reviewed: `c3c9c79..571d9d7`, queue and project name.

Ruling: a held slot with a bare number counts as that ceiling, where this dossier first had it count as the whole budget — the review measured a run that fits waiting about 2 s behind a 0.1.2 holder — none found: 0.1.2 writes the same number it admits by.

Deferred minor: a 0.1.2 run still waits behind a slot this version holds, and is refused if its deadline passes; only 0.1.2 could change that, and it ends when every process is updated.

Deferred minor: `snapshot` gives a slot held by 0.1.2 as a holder with no entry, though admission reads its bare number, so a reader can only count it as the whole budget; accepted, because it lasts while a 0.1.2 process shares the queue.

Deferred minor: `snapshot` shows a dead run as waiting while another process has its pid, until the next admission after that process ends; admission is unaffected.

Ruling: `tests/queue.rs` covers what two processes show on disk (holder, waiter, admitted, killed holder, killed waiter swept); `snapshot`, timeout and cancel are unit tests in `src/queue.rs` — the crate has no library target, and `queue-hold` passes no deadline and no cancel, in `src/main.rs`, which this track does not own — if wrong, `snapshot` is never exercised across processes until `queue-hold` or a later command reaches it.

Ruling: `queue::snapshot` returns `Snapshot { holders: Vec<Option<StoredEntry>>, waiters: Vec<StoredEntry> }`, holders in slot order, waiters by local name — the dossier names no type and the local name must not be parsed for a time — Plan-004 would change the type to get slot numbers or arrival order.

Ruling: a waiting file that does not parse, or is over 64 KiB, is not a waiter; a `waiting/` that is absent means no waiters, but one that is a link or open to others makes `snapshot` return `Io` — an empty list would claim nobody waits — a reader fails where it could have shown holders only.

Ruling: an entry the `ref:` scheme refuses makes `acquire` return `Io(InvalidData)` instead of writing the slot — such a record is never stored, and a slot without it would block the whole budget — unreachable with a minted `RunContext`; if it happens the run is refused.

Ruling: the temporary file is `<localName>.json.tmp`, and nothing is written for an entry whose `localName` is not shaped as a local name — the sweep must attribute a temporary file, and no other string becomes a path — none for minted names.

Ruling: the waiting directory is opened with `open_queue_dir` on its path, after the queue directory passed the same check, and its names are listed with `stage::names_in`; files are opened, renamed and unlinked through the descriptor — the `openat` helpers in `src/stage.rs` are private — only this user could swap `queue/` between the two opens.

Ruling: neither the write of a waiting file nor the sweep holds the mutex (rename is atomic, a dead pid writes nothing); the run's own waiting file is removed under it, after the slot write, so `snapshot` never sees one run twice — a snapshot between a sweep and its admission is unaffected because it filters dead pids — if wrong, a snapshot shows a stale or doubled waiter, never a wrong admission.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file.
