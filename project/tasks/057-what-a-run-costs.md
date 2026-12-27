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

# Task: What a run costs

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-27 |
| Author | Danilo Borges |
| Issue | pending |
| Plan | [Plan-007](../plans/007-the-app-is-the-package.md), Track 3 |

---

## Context

The track is "What a run costs" in the plan; its design is in "The cost of a run", and its acceptance is the track's own text. It settles the
plan's "Carried" items for Track 3. The watch over the disk is done (`Pace`, `src/backend/container.rs`) and is not touched.

It writes `src/stage.rs`, `src/run.rs`, `src/request.rs`, `src/lib.rs`, `src/backend/container.rs`, `src/packages/npm.rs`,
`crates/core/src/journal.rs`, `crates/core/src/data.rs`, their tests, and what `docs/reference/` says of the data directory. Not the app,
not the plugins, not the queue.

Gate: that of [Track 2](./056-a-process-per-run.md).

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The baseline, measured before any change: the time to the answer on a project of some 17,000 files, by step | S |
| 2 | P0 | The trash: a stage that ended is renamed into it, and a process of low priority empties it after the answer | L |
| 3 | P0 | One probe before the queue, the second only after a wait, with `image ls -q` | S |
| 4 | P0 | The journal read from its end, and no line taken whole whatever its length | M |
| 5 | P0 | A link of `node_modules` that leads to another version than the lockfile's leaves a doubt | M |
| 6 | P1 | The cost of the check of `container`'s signature, measured, and run beside other work where that skips nothing | S |
| 7 | P0 | The acceptance's measurements, and the ten minutes of four runs in a loop | S |
| 8 | P0 | The security review on the strongest model | M |

## Decided for it

- **The order at the end of a run**: its virtual machine or processes are gone, its image is detached, the stage is renamed, the slot is released,
  the line is written, the answer printed, and only then the process that deletes is started.
- **The trash is `work/trash/` in the data directory**, of the user alone, on the volume of the stages. A stage goes in under its run's name.
- **Only the directory this run made is renamed.** The entry is compared, device and inode, with the descriptor held since it was created. When they
  differ, when the rename fails, or when four stages are there already, the run deletes its own through its descriptors, as before, and
  before it releases the slot. A stage whose machine may still run is kept where it is, as before.
- **The process that deletes** is this executable with a hidden command, in a session of its own, at the lowest priority, with no standard input, output or
  error open to the caller's. It takes one lock with no wait: when another holds it, it ends. It deletes one stage after another until the
  trash is empty, with the helpers of `src/stage.rs` that follow no link, and ends. It is started by a run that put something there or that found something
  there, never by `status` or by a command that only reads.
- **The trash holds only what may be deleted.** Nothing reads from it and no path in it is ever given to a run.
- **A journal's line has a bound for a reader** of what the writer can write, never less; a longer one is passed over, and memory never holds more than
  the bound.

## Implementation order

- [ ] P0 — items 1, 3 and 4
- [ ] P0 — item 2
- [ ] P0 — items 5 and 6
- [ ] P0 — items 7 and 8

## Surprises & Discoveries

- *(none yet)*
