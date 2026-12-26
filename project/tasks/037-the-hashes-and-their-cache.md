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

# Task: The hashes of a stage and their cache

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-23 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-006](../plans/006-run-provenance.md), Track 2 |

---

## Context

A stage already read every small file before and after its run to find what changed (`src/stage.rs`). It now hashes every
file, link and folder as git does (`src/stage/tree.rs`), takes what it can from a cache (`src/stage/cache.rs`), and
compares after the run by inode, size, `mtime` and `ctime` first. Nothing of it reaches the journal yet.

Done means: the acceptance the plan states for the track, each line with a test in `src/stage/hash_tests.rs`.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The walk, the hashes and the folders | M |
| 2 | P0 | The cache | S |
| 3 | P0 | What the run changed | M |

## Surprises & Discoveries

- Observation: release build, a project of 61,600 files hashes in 2.5 s and then 1.4 s from the cache; one of 152,000 in
  5.4 s and then 2.4 s. The comparison after a run that changed nothing takes 0.4 s and 1.2 to 1.6 s. The cache files are 9
  and 23 MB.
- Observation: hashing what the run changed with the ten seconds of the first reading let a sparse file hold a verdict
  for as long. It has two seconds.
- Observation: the largest `.git` at hand is 112 MB in 324 files, a fraction of a second to hash, so it is hashed.
- Observation: the clone of a project with a file its owner cannot read is refused, before and after this change.
- Ruling: the cache is used only for a project on the volume of the data directory — a disk image can be made with any
  inode and `ctime` — cost if wrong: a project elsewhere, possible on a `hard` disk only, is hashed at every run.
- Ruling: a run that touches a file and leaves its content no longer lists it when it is over the output cap, and one that
  changes such a file through `mmap` now does — the comparison is by content at any size — cost if wrong: none seen.
- Ruling: the caller's `changedFiles` still leaves out a new mode and a link's new target; the journal's record has them
  — the plan leaves the verdict as it is — cost if wrong: a field's meaning changes later.
- Ruling: `queuedMs` of a native run no longer counts the making of the stage, which its document never said it did — cost
  if wrong: smaller numbers than before for the same wait.
- Reviewed: 0e2cd6e, security. Fixed: an unbounded listing, a cut list that did not say so, a `readdir` error taken for
  the end of a folder, survivors of a native run. The three findings on the cache wait for the maintainer.
- Observation: a write through a live mapping moves neither the size, the `mtime` nor the `ctime`, so no metadata tells
  that a cached hash is stale.
- Observation: what a run adds outside its command, release build, version 0.2.0 against this one with and without the cache:
  about 12 s, 1 s and 3.5 s for 29,600 files of 6.4 GB; 12 s, 3.2 s and 4.2 s for 61,600 files of 1 GB; 28 s, 6.7 s and
  9.4 s for 152,000 files of 2.9 GB. The machine was in use. 0.2.0 read on one thread, twice.
- Reviewed: b6c42a5, second pass. Fixed: a `.git` over the listing's bound hid files of the project from the root and said
  nothing; it is now listed last, with a bound of its own.
- Deferred minor: past the listing's bound, 64 MiB of paths, files the run creates are not in `changedFiles`; `truncated` and
  `incomplete` say so.
- Observation: the cache was taken out by the maintainer's decision, with its findings; what is said of it above is history.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file.
