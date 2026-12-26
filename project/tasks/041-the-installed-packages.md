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
- Reviewed: 1b0a425 with 7333ab7, 722cc08 and 6f23e01, security and product claims. Fixed: code beside the packages passed
  over, a `.git` in a package in no hash, the memory an archive could take, archives read otherwise than npm reads them,
  commands whose first line npm rewrites, names and versions that are none, the doubts left out of the answer's summary,
  the tree's hash in a `secure` line, and a cancelled run that waited.
- Observation: after the fixes the 1,050, 911 and 712 packages confirmed before in three projects still are, and none turned
  altered; one more project has 20 altered, each by a `.DS_Store`.
- Observation: a `node_modules` that a package publishes among its own files, as `resolve` does in its tests, counts as its files now; one it
  bundles at its root, as one archive in 817 did, leaves what is in it without proof.
- Observation: which files are let through is one list, `TOLERATED` in `src/packages.rs`: `.DS_Store` with the eight bytes that
  all forty looked at on this machine start with.
- Observation: the settings recorded are those of the project's `.npmrc` files at the moment of the run; the user's own are
  not looked at.
- Observation: the two tests of the `soft` disk that sample the free space of the whole machine fail in most full runs here,
  and so do those of 0.2.0: in four alternate rounds of the container tests alone 2 of 0.2.0's failed and 3 of these. With
  nothing else running the one of a gigabyte passed six times in six, the free space down by 207 to 259 MB.
- Reviewed: b39b5d9 and 478dbb8, security. Fixed: by one rule, a file that is neither the commit's nor a package's under a
  name or a link that was not thought of; a link that goes up again after a name; workspaces the lockfile does not have; the
  cost of names in an archive, of links and of a lockfile; archives and settings npm reads otherwise; and what an entry of
  another version says of packages.
- Reviewed: 16041ab..df5a730, 7fd5c1d..e8d5474, with the security lens, on the strongest model.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file.
