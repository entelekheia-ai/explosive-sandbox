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

# Task: Verify a run against a commit

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-23 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-006](../plans/006-run-provenance.md), Track 4 |

---

## Context

`src/verify.rs` puts a run's members over the commit it started from and compares the result with another commit, tree by
tree, with the reader of `src/repo.rs`.

Done means: the acceptance the plan states, each line with a test in `src/verify/tests.rs` or `tests/provenance.rs`.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The comparison | M |
| 2 | P0 | The names a commit and a run go by | S |

## Surprises & Discoveries

- Ruling: a repository that lacks the commit the run started from is refused — the plan had it compare the members alone,
  which would leave every unchanged file untold — cost if wrong: such a run needs a fetch first.
- Ruling: the exit code is 0, 1, 2 or 3 for verified, differs, refused and unconfirmed — a script reads it — cost if wrong: `run`
  exits 0 whatever happened, so the two differ.
- Ruling: `--commit` takes names and object names, no expression such as `HEAD~1` — cost if wrong: one `git rev-parse`.
- Ruling: a list shows its first 1,000 paths and counts them all — cost if wrong: a longer answer.
- Reviewed: c80f8fb, security and product claims. Fixed: another folder of the repository, a refused run, a branch named
  as an object, lines that say two things, long names, and submodules counted apart.
- Ruling: a run whose project was at no commit is compared by its content with the folder it is given — the hashes are
  all there is — cost if wrong: such a run is refused in place of compared.
- Reviewed: 260f825, second pass. Fixed: a branch taken where git takes the tag, a bound on the entries read, and the
  verdict's kind in the report.
- Reviewed: 16041ab..df5a730, 95ee59b, with the security lens, on the strongest model.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file.
