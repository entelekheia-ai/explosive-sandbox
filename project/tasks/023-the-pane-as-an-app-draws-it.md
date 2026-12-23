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

# Task: The pane as an app draws it

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-22 |
| Author | Danilo Borges |
| Issue | none — the plan tracks it |
| Plan | [Plan-004](../plans/004-the-status-command-and-the-pane.md), Track 4 |

---

## Context

Track 4 of Plan-004 gives the pane a drawing of its own outside the terminal. At the end the maintainer has
approved it in the desktop app, the terminal draws what it drew before, and tests cover both.

Files owned: `hooks/pane.tsx`, `hooks/pane.test.tsx`, and the lines about the pane in `README.md`.

Gate: `claude plugin test .`, `claude plugin validate .`, `./scripts/check.sh`.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The drawing | S |
| 2 | P0 | The maintainer's approval in the desktop app | S |

### 1. The drawing — P0

**What:** `drawApp` in `hooks/pane.tsx`, for every surface but the terminal.
**Change:** a card for what runs now, with the burst when it runs alone; the slots, one by one up to twelve; the
waiters, longest wait first; a line for each run that ended, and a second one when it did not end well.

### 2. The maintainer's approval — P0

**What:** the pane in the desktop app, light and dark, at the sidebar's width.

## Implementation order

- [x] P0 — the drawing
- [x] P0 — the maintainer's approval in the desktop app, on 2026-12-22

## Surprises & Discoveries

- Observation: `elapsedMs` counts from the moment a run was handed over, so for a holder it holds the wait too.
  The entry's `heldSince` and the document's `takenAt` tell the two apart, and `endedAt` says how long ago a run
  ended, with no change to the document.
- Observation: `open` with an `orchard://container/` address opens one more Orchard window at each click, and for a
  container that is gone Orchard shows another one. Both are Orchard 2.8.0's; the button is only on a run that
  holds a slot, and the pane is at most two seconds old.
- Ruling: the button is drawn only when `/Applications/Orchard.app` exists, and only for a container name of the
  form this binary gives — an entry is a file other processes write, and its text goes into an address — cost if
  wrong: an Orchard installed elsewhere has no button.
- Ruling: the burst is a constant in the module, drawn again as vectors, and not the icon's picture — the picture is
  over 100 KB and has its own ground — cost if wrong: a change of the icon has to be repeated here.
- Reviewed: ecb0b54, with the security lens on the text of a run. No BLOCKER, two SHOULD-FIX, four NOTE; the
  terminal's drawing was found unchanged. Fixed: tests for the burst, for the button of each of several runs and for
  the level past twelve slots; a duration that is null; a held time shown without `elapsedMs`; a budget that is no
  number is no document.
- Deferred minor: for a moment after a run takes its slot its container is not created yet, and the button then leads
  Orchard to an address it does not know.
- Deferred minor: a native run that waits for the lock of native runs shows that wait as running time.
