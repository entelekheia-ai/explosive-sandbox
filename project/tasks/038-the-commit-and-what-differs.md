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

# Task: The commit and what differs from it

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-23 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-006](../plans/006-run-provenance.md), Composition |

---

## Context

`src/repo.rs` reads the commit the project is at, and its trees, from a hostile repository. `src/compose.rs` compares them
with the hashes of the stage and writes the members and the root. "The members and the root" in the plan has the forms.

Done means: the acceptance the plan states, each line with a test in `src/compose/tests.rs`.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The reader | M |
| 2 | P0 | The members | M |

## Surprises & Discoveries

- Ruling: `gix-pack` and a reader of our own in place of `gix` — the plan's Decision Log has why — cost if wrong: some
  400 lines go away.
- Ruling: an alternate store is not followed — it is a path of the repository's choosing — cost if wrong: a clone made
  with `--shared` or `--reference` has no commit member.
- Ruling: the repository is given two seconds, and an object 32 MB, with the same for each object it is a delta of —
  cost if wrong: a very large tree has no commit member.
- Ruling: only `package.json` in a `node_modules` names a package; other languages' folders are `kind=dir` — cost if
  wrong: less is said of the same bytes.
- Observation: members sort by their hash, since `state=` comes before the path in an identifier.
- Reviewed: c80f8fb, security. Fixed: the folder of the commit in the base member, one reading of each manifest and a
  deadline, trees out of git's order or with a `.git`, a bound on tracked entries, links inside the repository, the size of
  a pack's index, and a panic that would have lost the run.
- Deferred minor: a pack entry that yields nothing is read to the pack's end between two looks at the clock, about a
  second for each GB.
- Observation: a repository named `.GIT`, which a volume that ignores case finds as `.git`, is in the root as any folder is:
  more is covered and nothing is left out. There is a test.
- Reviewed: 260f825, second pass. Fixed: a bound on the bytes of the tracked paths together, and one root for the same
  files when the repository is slow.
- Deferred minor: a `.git` that is no repository hides the one above it, where git goes on; the list then has no commit.
- Deferred minor: characters that reverse the direction of text are written in a member as they are.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file.
