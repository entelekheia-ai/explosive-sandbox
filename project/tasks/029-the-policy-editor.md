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

# Task: The policy editor, and the start of the container system

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-23 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-005](../plans/005-the-app-and-the-store-spike.md), Track 4 |

---

## Context

The app only observes so far. This adds the two things it changes: the policy file, and Apple's container system.
The binding already reads and writes the policy (`crates/ffi/src/lib.rs`). What the binary asks of the container
system is `system_running` and `check` in `src/backend/container.rs`, which this task reads and does not edit.

The logic is in part A. Part B, the views, starts when the maintainer has settled the drawing.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| A1 | P0 | `check_policy` in the binding | S |
| A2 | P0 | The draft: the opened text and the edits | M |
| A3 | P0 | The model: open, check, save, and a file changed elsewhere | M |
| A4 | P0 | The container system: its state, and its start | M |
| B1 | P0 | The policy in the settings window | M |
| B2 | P0 | The offer to start the system, in the menu and the window | S |

### A1. Checking without writing — P0

`check_policy(text)` gives the policy with every key, or the refusal `write_policy` would give. The app repeats
none of the core's rules, and shows the core's message through `Shown.plain`.

### A2. The draft — P0

Only a key the user edited changes. A key the file leaves out stays out, one the app does not know survives, and
nothing needs `queue.maxConcurrent`. A value is shown in the file's unit or converted without rounding.

### A3. The model — P0

The core's calls run off the main thread. A save reads the file again and compares its text with the one opened; when
they differ it asks, and it writes over only the text it asked about. A file that is gone or refused is not written.
Edits are never lost to a reload. A file that is not a valid policy is shown with its refusal and no form.

### A4. The container system — P0

The state is not installed, stopped, running or unknown; no answer in time is unknown, never stopped. A start always
says whether the kernel may be downloaded, since `container` asks otherwise and has no one to ask. It succeeded only
when the status, asked again, says that the system runs, and it says so when there is no kernel.

### B1. The policy in the settings — P0

A second tab of the settings window shows every key of the policy but `queue.maxConcurrent`, which Plan-007 replaces.
What the core refuses stands beside the save, which is off until the core accepts the edits. A save that allows more
than the file does asks first, and lists all that it allows; the maintainer asked for this question. One that writes
over a file changed elsewhere asks about that, and then about what it allows more than that file.

The field where an image is typed suggests those on this Mac, in a menu that floats under it while it has the
keyboard, and a click adds one. An image the policy names that is
not there says so, with the command that downloads it: the maintainer found the bare list of names unclear. The app
downloads none.

### B2. The offer — P0

The menu and the history window say that the system is stopped, and offer its start, when the policy lets a run use
`apple-container`. One click starts it. The download of the kernel is a choice of its own, off, and shown
only when no kernel is there.

## Acceptance

The plan's line for Track 4. The live check needs the container system stopped, which ends every container on the
machine: only with the maintainer's word.

## Limits

- Nothing under `src/`, nor the journal.
- Setup, the launchers and stopping a run are Plan-007's.

## Surprises & Discoveries

- Ruling: a policy that is not valid gets no form, only its refusal and a way to open the file — a form over a text
  that repeats a key would silently keep one of the two — cost if wrong: the user mends such a file in an editor.
- Ruling: a save writes the file's keys in sorted order — the policy has no comments, and order means nothing in it —
  cost if wrong: a noisy diff for who keeps the file under version control.
- Ruling: a higher usual value is not listed as allowing more — a run could already ask for it, up to the most — cost
  if wrong: the question leaves out a change someone counts as looser.
- Ruling: the state of the system is asked every ten seconds while the menu or the window is seen, and never
  otherwise — a call of the program costs a process — cost if wrong: the offer comes up to ten seconds late.
- Ruling: edits not saved are lost when the app quits, without a question — cost if wrong: a few fields typed again.
- Reviewed: 8ba90c5..4d11531
- Observation: Swift's `String` equality is by canonical form, so two masks that name different files to the core were
  one to the editor, and one could go with no question. Everything the editor compares is now an `Exact`, by bytes.
- Ruling: a change of the default backend to `macos-native` is asked about, unlike a higher usual value — every run
  that names no backend then gets weaker isolation — cost if wrong: one question more.
- Deferred minor: a `container` killed at its deadline can leave a process it started (`ContainerProgram.ask`).
- Ruling: a file that became one this version cannot read is never written over, not even with a yes — the key of a
  newer version would be lost with it — cost if wrong: the person mends the file by hand before saving here.
- Observation: with `container` 1.8.0 stopped, `container system status` prints that the service is not running and
  not registered, and exits with 1. The app's code read it as stopped, started the system in 0.4 s, and
  `container system status` then said `running`. Run on 2026-12-23 through `ContainerSystem` itself, not by a click.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file.
