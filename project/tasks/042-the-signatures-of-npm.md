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

# Task: npm's signatures in `verify`

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-23 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-006](../plans/006-run-provenance.md), Signatures |

---

## Context

`src/signed.rs` proves the content of a package by npm's signature, and `src/verify.rs` asks it about each package that is not the
commit's own. The plan's "Verifying a run against a commit" has the rules.

Done means: the acceptance the plan states, with the tests in `src/signed/tests.rs` and `src/verify/tests.rs`, and a `verify` of real
projects against the registry.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The signature, with the keys in the binary | S |
| 2 | P0 | The question to the registry, bounded | M |
| 3 | P0 | The content of the signed archive against the list | M |
| 4 | P0 | The answer, its reasons and `--offline` | S |

## Surprises & Discoveries

- Observation: npm with a lockfile asks for the archive alone. Evidence: of 812 archives in a cache, 647 had no record of their
  package, and all 165 that had one had the signature.
- Observation: a record of one version is 1.8 KB, and that of `react` with all its versions 3 MB. Evidence: 120 records came in 1.2 s.
- Observation: in two real projects every package the run had compared was signed, 134 and 175 of them, 96 and 149 by asking; `verify`
  took 3.7 s and 6.7 s, and under 0.2 s offline. Without proof were 67 and 253, whose archive was not in the cache.
- Observation: `resolve` as npm installs it was called another package than the signed one: its archive has a `node_modules` in its
  tests, and an empty folder told the two hashes apart. Evidence: a review ran it; a project with it is `verified` now.
- Ruling: an empty folder is in no package's hash — git has none either, and npm, pnpm and archives disagree on them — cost if wrong: an
  empty folder added to a package that no archive was compared with goes unseen.
- Ruling: a key that has ended counts — what is signed has no date, and `react@19.0.0` is signed by one — cost if wrong: who has that
  old key can sign a package that is then taken for npm's.
- Ruling: a proxy of the environment is not used — it would be told the names, unsaid — cost if wrong: behind a proxy nothing is proved.
- Reviewed: df5a730..e8d5474, with the security lens, on the strongest model.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file.
