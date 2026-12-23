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

# Task: The installed packages against the published ones

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-23 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-006](../plans/006-run-provenance.md), Packages |

---

## Context

`src/packages.rs` compares every installed npm package with its published archive, from npm's own cache. The plan's "The
members and the root" has the forms, and its Decision Log whose decision each part is.

Done means: the acceptance the plan states, with the tests in `src/packages/tests.rs`, `src/compose/tests.rs` and
`src/verify/tests.rs`.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The published archive, from a cache that is checked | M |
| 2 | P0 | The comparison, its list and the doubts | M |
| 3 | P0 | The members, the journal, `verify` and the status | M |

## Surprises & Discoveries

- Observation: a project held checkouts of itself with a lockfile each. Asking only the root's lockfile confirmed 118
  packages of 777; asking the nearest one, 711.
- Observation: with all 286 packages of a project altered in 60 files each, the lists took 61 KB, cut, the counts were
  whole, and the comparison added a quarter of a second.
- Ruling: a name that starts with a dot in `node_modules`, `.bin` for one, is no package — npm takes no such name — cost if
  wrong: such a folder is a `kind=dir` member.
- Ruling: what a mask removed makes a package altered, and its difference says `masked` — it is not what was published
  — cost if wrong: a policy with such a mask never verifies a project with that package.
- Ruling: only the hash of the archive's name goes into a doubt, never the address the lockfile gives — an address can hold
  a token — cost if wrong: the reader opens the lockfile.
