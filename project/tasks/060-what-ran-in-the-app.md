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

# Task: What ran, in the app, and the app's memory

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-27 |
| Author | Danilo Borges |
| Issue | pending |
| Plan | [Plan-007](../plans/007-the-app-is-the-package.md), Track 6 |

---

## Context

The track is "The certificate, and the app's memory" in the plan. Its design is in "The certificate" and at the end of "What the sandbox uses", and its
acceptance is the track's own text. It settles the plan's "Carried" item for Track 6, on characters that reverse the direction of text.

It writes `crates/ffi/src/`, the app (`apps/macos/SandboxKit`, `apps/macos/App`) and `docs/reference/`. In the core only what the binding cannot take
from what is there.

Gate: that of [Track 4](./058-admission-and-usage.md).

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The binding gives what ran, the answers kept for it, and which one stands | M |
| 2 | P0 | "What ran" in a run's view, and the result alone in the lists | L |
| 3 | P0 | Verify and Verify again, the notice before the first use, offline | M |
| 4 | P0 | What a run that has no answer, or can have none, says | S |
| 5 | P0 | What the app's memory holds, and the least that brings it near 25 MB with no window open | M |
| 6 | P0 | The acceptance over real runs | M |
| 7 | P0 | A review of Tracks 5 and 6, with the security lens | M |

## Decided for it

**What the app shows is the core's word.** Which answer stands is `Verification::standing`, and why a run can have none is told by the core too. The app
makes no judgement of its own: `verified` is on the screen only when a kept answer that stands says it.

**The words.** What happened and what ran are two parts. Before an answer, "not checked yet", with no colour. After one, `result` in the words of
`docs/reference/verify.md`, its reasons first with their count and places, then one line for each package manager with what vouches for how many: `signed`,
`published`, `git-commit`, `locked`, `none`, `contradicted`. A manager, a step, a result or a reason that the app does not know is shown by its name with a neutral mark. So a
package manager that a later version adds needs no change here.

**What it lets through is said beside "verified"**, not under it: excepted files, test files, packages outside the lockfile, no registry asked and why. A
declaration of the run, when the record of one is there, is a line with its date and the file. The app writes none: that is a public text, and the command's.

**Verify** starts `explosive-sandbox verify` over the run's own commit and folder through `Program`, one at a time for a run, with a way to stop it. It uses the
network by a person's click, unless the policy says never. Before the first time, and until the person answered once, it says what is sent and where, with
the choice to stay offline; the choice is kept, can be changed beside the button, and is not the policy's.

**Untrusted text**: names, paths, the summary and refusals go through `Exact` or `Shown`, as everywhere in the app.

**Memory** is `phys_footprint` of the Release app: started and never looked at; after the menu was opened and closed; after the history window was opened on a
run with 1 MB of output and closed. The aim is 25 MB in each. What it is made of is found with `footprint`, `vmmap` and `heap` before anything is changed, and a
change that gains less than 1 MB is not made.

## Implementation order

- [ ] P0 — items 1 to 4
- [ ] P0 — item 5
- [ ] P0 — item 6
- [ ] P0 — item 7

## Surprises & Discoveries

- *(none yet)*
