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

# Task: The measurement behind the run's file hashes

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-23 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-006](../plans/006-run-provenance.md), Track 1 |

---

## Context

Times what the plan chose before anything is built, with a throwaway program over clones made by `clonefile`: a walk
that reads every entry's metadata, a SHA-256 of every regular file on one and on eight threads, the members built and
digested with `ref-id` 0.8, and the journal line they make. The numbers go into the plan and into ADR-0002.

Done means: the walk budget and the rule for a file changed during the hashing are fixed from the numbers, and the ADR
states them.

### The numbers

Apple M4 Pro, 12 cores, 24 GB, macOS 27.3, one run each. "First" is the first read after the clone, with the system's
file cache in whatever state it was, so a truly cold disk can be slower.

| | This repository with its build output | A project with its dependencies | A larger one |
|---|---|---|---|
| Regular files | 5,839 | 61,592 | 152,986 |
| Size | 1.4 GB | 1.0 GB | 2.9 GB |
| Clone | 0.05 s | 0.84 s | 2.4 s |
| Metadata walk, first / again | 0.07 / 0.03 s | 0.68 / 0.33 s | 1.3 / 0.66 s |
| Metadata of the original, a second walk | 0.05 s | 0.60 s | not measured |
| Hash, 8 threads, first / again | 0.53 / 0.17 s | 1.7 / 0.78 s | 4.2 / 1.9 s |
| Hash, 1 thread, again | 1.2 s | 1.7 s | 9.3 s |
| Files the `folder` locator refuses | 0 | 25,314 (41%) | 22,720 (15%) |
| Journal line with every file | 1.1 MB | 11 MB | 27 MB |

The last row of the two large projects is their file count times the 177 bytes measured per accepted file. Members,
digest and validation together took under a second for the largest.

The composition of the commit and what differs from it was measured later the same day; its numbers are in
[ADR-0002](../adr/0002-the-commit-and-what-differs-from-it.md).

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The measurement | S |
| 2 | P0 | ADR-0002, from the maintainer's answers | S |

## Surprises & Discoveries

- Observation: two versions of a one-line file, `1.0.1` and `1.0.2`, given the same mtime with `os.utime`, have the same
  path, size and mtime and different hashes. Files that Cargo unpacks carry a fixed date in 2006, so this happens
  without anyone meaning it.
- Observation: `clonefile` keeps the mtime and gives each clone a new inode and ctime, so the ctime worth comparing is
  the original's.
- Observation: a write through `mmap` by a process that then exits changed the content and the ctime and left the mtime
  as it was, also after `sync`. Today's comparison of a file larger than the output cap, by size and mtime
  (`Entry::Large` in `src/stage.rs`), misses such a write.
- Observation: `ref_id::covers(queue id, journal id)` is true with `state=none` kept beside `over=` and false without it.
- Observation: `ref:unknown:explosive-sandbox:inline-files` is well formed and cannot be a folder's identifier.
- Ruling: the hashing gets a budget of its own, ten seconds and a million entries, and keeps what it hashed when it
  runs out — two seconds, the container's walk budget, is under the first pass of both large projects, which would then
  never get a root — cost if wrong: a first run of a very large project waits up to ten seconds.
- Ruling: a hash is stored only when the original's ctime is over a second older than the start of the clone, in place of
  the racy-mtime margin — a file changed around the clone is read again next time — cost if wrong: one extra read.
- Ruling: the hashing has thirty seconds in place of ten, and composing the members five of its own, counted from when the
  hashing is done — with two busy loops for each core and no cache, the project of 152,000 files took 5.2 to 7.4 s to hash and
  0.2 to 0.3 s to compose, and one twice its size would have been near ten — cost if wrong: a larger project waits up to
  thirty seconds before its run; version 0.2.0 had no limit, and took about 24 s there.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file.
