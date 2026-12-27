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

# Task: How many runs at once, and what they use

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-27 |
| Author | Danilo Borges |
| Issue | pending |
| Plan | [Plan-007](../plans/007-the-app-is-the-package.md), Track 4 |

---

## Context

The track is "Admission and usage" in the plan; its design is in "How many runs at once" and "What the sandbox uses", and its acceptance is the
track's own text.

It writes `crates/core/src/policy.rs`, `queue.rs`, `drive.rs`, `state.rs`, `status.rs`, `backend.rs`, `src/run.rs`, `src/setup.rs`,
`src/backend/`, a new module of the binary that reads the machine, `crates/ffi/src/`, their tests and `docs/reference/`. In the app and in the
plugin only what the new form of a value needs to go on working: what is drawn of it is Track 5's.

Gate: that of [Track 1](./055-one-executable.md), with the Swift packages' tests and `claude plugin test` over the app's plugin.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | A working day's readings of memory and pressure, one a minute | S |
| 2 | P0 | The machine's numbers, read by the binary and handed to the core | S |
| 3 | P0 | `queue.maxConcurrent` optional, and the rule of admission | L |
| 4 | P0 | The native lock taken before the slot | M |
| 5 | P0 | What a waiting run waits for, and the refusal of one that waited too long | S |
| 6 | P0 | The usage of a run: its cost measured, the sample published, the status document | L |
| 7 | P0 | The acceptance, over real runs | M |
| 8 | P1 | A review with the security lens, with Track 5's | S |

## Decided for it

**The policy.** `queue.maxConcurrent` absent is the rule. A number is a limit below the rule, and zero is refused as before. The default policy
omits it; `memoryBudgetMiB` stays 4096. An existing file is not written.

**The rule**, evaluated under the queue's lock with one reading of the machine:

1. With no slot held, a run enters unless pressure is critical (4). Its ceiling is compared with the budget without the headroom, so that what an
   older policy admitted still enters.
2. With one or more held, another enters when pressure is normal (1), and the available memory covers its ceiling and what the ones at work may
   still take, with 128 MiB for each virtual machine, and leaves a tenth of the machine. What a run at work already uses is no longer
   available, so it is not asked for twice when its usage is known, and is asked for whole when it is not.
3. Never more than four, nor than half the processors, one at the least; nor past `maxConcurrent`; nor past the budget, in which each virtual machine
   counts its headroom.

A machine whose numbers cannot be read admits one run at a time.

**The status document**, still of version 1, since fields are only added and `heldMiB` counts what it always meant, what is reserved:

- `budget.maxConcurrent` stays a number: the most that can be at work now by rule 3 and the policy. `budget.automatic` is `true` when the policy
  gives none.
- `machine`: `memoryMiB`, `availableMiB`, `pressure` (`normal`, `warning`, `critical`) and `roomFor`, how many more runs of the default ceiling would
  enter now. Absent when it cannot be read.
- On a holder, `usage`: `memoryMiB` of the workload, absent for a backend that cannot tell; `hostMiB`, the footprint on the Mac; and `at`. Absent
  when there is no sample, or it is older than ten seconds.
- On a waiter, `waitsFor`: `slot`, `budget`, `memory`, `pressure` or `native`.

**The sample** is one file for a run in a folder beside the queue, written by rename, of the user alone, bounded when it is read, and removed with the
run or by the sweep of a dead one. It is text of ours alone: no word of the project is in it.

**Usage must fit in the 5% of a core** that an idle run may use. The `container exec` for each sample is measured first; past the limit, one `exec`
that stays and prints the value takes its place, and past that too the workload's number is left out and that is said here.

## Implementation order

- [ ] P0 — items 1 and 2
- [ ] P0 — items 3, 4 and 5
- [ ] P0 — item 6
- [ ] P0 — item 7
- [ ] P1 — item 8

## Surprises & Discoveries

- *(none yet)*
