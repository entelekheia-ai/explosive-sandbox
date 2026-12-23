---
vibe-ops-template: adr@2
---

<!--
 Copyright (c) 2026 Danilo Borges (https://github.com/daniloborges)

 Licensed under the Apache License, Version 2.0 (the "License");
 you may not use this file except in compliance with the License.
 You may obtain a copy of the License at

 https://www.apache.org/licenses/LICENSE-2.0
-->

# ADR-0002: A run's content is recorded as a commit and what differs from it

| Field | Value |
|---|---|
| Status | Proposed |
| Date | 2026-12-23 |
| Deciders | Danilo Borges |

---

## Context

The journal's line for a run says which project was read, not which content. A check is worth as much as the statement
of what it ran on, so the line must fix every byte the run started from, stay small enough to keep a history, and cost
little: the project is cloned whole, dependencies and build output included, at every run. The project is untrusted,
its `.git` too, so no `git` may run on the host. Once journals exist the form is hard to change.

Measured on an Apple M4 Pro with 12 cores, one run each, on clones of three projects:

| | A Rust repository with its build output | A project with its dependencies | A larger one |
|---|---|---|---|
| Files, size | 14,760, 3.5 GB | 61,814, 1.0 GB | 153,168, 2.9 GB |
| Metadata of every file | 0.11 s | 0.63 s | 2.4 s |
| Hash of every file, 8 threads | 1.4 s | 1.8 s | 4.4 s |
| Compare with the commit | 1 ms | 1 ms | 2 ms |
| Members, `.git` among them | 5 | 397 | 1,316 |
| The list in the journal's line | 0.6 KB | 56 KB | 191 KB |
| The same with a member per file | 2.6 MB | 11 MB | 27 MB |

The last row is the file count times the 177 bytes measured per member. The journal keeps two files of 64 MiB.
With lines of 191 KB, 250 runs are there just after a rotation, and are read in 33 ms.

## Decision

We will record the content as a list whose first member is the commit the project is at and whose others are what
differs from it, and put the list's digest in the identifier as `over=sha256:`, with the list in `sets.over`.

- Every file of the stage is hashed as git hashes a blob, and every folder as a tree, with SHA-1 and collision
  detection. The commit's trees are read in this process, each object is hashed again, and both are compared.
- A file that differs or is not tracked, a tracked path that is absent, a folder with nothing tracked in it, and an
  installed package have a member each. Files and folders are frozen by their SWHID.
- A hash is reused while the original file's path, device, inode, size, mtime and ctime are the same, and stored only
  when that ctime is over a second older than the clone.
- A stage that was not read whole has `over=unknown`, never a digest over a part.

## Options considered

- **Option A — the file names, or a diff alone** — small; rejected because names do not fix content and a diff means
  nothing without its base.
- **Option B — a member per file with its SHA-256** — the finest answer to what differed; rejected for its size: a line
  of 27 MB leaves about four runs of history for every project together.
- **Option C — that list in a file of its own, the root in the line** — keeps the detail; rejected because it needs a
  second store with a limit of its own, and an old run loses its list.
- **Option D (chosen) — the commit and what differs** — the commit already fixes the files that match it.
- **A cache by path, size and mtime** — rejected on evidence: installers give files a fixed date, so two versions of a
  one-line file had all three equal, and a write through `mmap` changed a file and left its mtime.

## Consequences

- In a folder or a package that is one member, a later comparison says that it changed and not which file did.
- To list what a run read by file, the repository must still have the commit.
- The strength is that of git's SHA-1 with collision detection. A repository of SHA-256 gets no commit member until
  the scheme has a form for it.
- The root does not cover the project's `.git`, although the run can read it: a `git status` changes the index, and the
  same code would have two roots. Its hash is recorded apart.
- A repository that borrows objects from another through `alternates` gets no commit member.

## Related

- [Plan-006](../plans/006-run-provenance.md) — the design in full.
