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

# Task: pnpm, and the archives that are not at hand

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-23 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-006](../plans/006-run-provenance.md), pnpm |

---

## Context

`src/pnpm.rs` reads what pnpm writes: its lockfile, its scripts, and the registries it installed from. `src/packages.rs` finds the
packages and judges what is beside them, `src/compose.rs` gives the links one member, and `src/signed.rs` fetches archives. The plan's
"The members and the root" and "Verifying a run against a commit" have the rules.

Done means: the acceptance the plan states, with the tests in `src/pnpm/tests.rs` and `src/signed/tests.rs`, and a `verify` of real projects.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The lockfile, the links and the scripts | M |
| 2 | P0 | The names that are told to no one | S |
| 3 | P0 | The archives that are fetched | M |

## Surprises & Discoveries

- Observation: in five real projects 109 of 109, 100 of 100, 26 of 26 and 225 of 225 packages of pnpm, and 426 of 427 of npm, were signed. The one was
  `esbuild`, whose install script puts another file in the place of one of its own; it is told apart now, 427 of 427. `verify` took 2 to 16 s.
- Observation: for a program, as `esbuild` has once it is installed, pnpm writes another form of script. Evidence: a project with Vite.
- Observation: `esbuild` was `differs` when the archive that explains its file could not be fetched; it is without proof then, and the run
  keeps what differs from npm's cache.
- Observation: all 68 scripts in the `.bin` folders of real projects had the one form that is let through.
- Observation: some archives have one file twice, as `package/./x` and `package/x`. Evidence: four packages of Rollup's.
- Observation: a member written for a package was used for the whole folder at its path when the list was made coarser. Evidence:
  reading; the members are now kept by path and kind.
- Observation: seven spellings and places of a registry's setting were missed by a reader of settings; `node_modules/.modules.yaml` has the
  registries pnpm used. Evidence: a review ran each.
- Observation: pnpm writes the registries of its last install, not those each package came from, and a mirror can give npm the public
  address for a package of its own. Evidence: a review ran both. The project's own `registry` setting now keeps npm's packages from being
  asked about; the rest is said in the README.
- Observation: 4,207 files and links put at random in 70 projects gave no run that was `verified` and should not be.
- Deferred minor: a link to another signed version than the lockfile has for that place is `verified`, with no doubt recorded; which link leads
  where is in the root.
- Observation: from pnpm 11.23 `.modules.yaml` has no registries, and the text of its scripts changes with minor versions, 30 forms in all. Evidence: the
  scripts of the last patch of every minor from 10.0 to 12.30, made by each; `scripts/pnpm-scripts.py` prints the hash of another.
- Observation: a project with Vite is `verified` as 11 versions from 10.0.0 to 12.30.1 install it, 52 of 52 packages signed.
- Observation: a folder outside of quotes in a script let commands through, in a run called `verified`. Evidence: a review ran two. Every folder is
  between quotes in each form now, and a test puts 17 texts at each place of a script of each form.
- Reviewed: 7fd5c1d..761faf3, with the security lens, on the strongest model.
- Reviewed: f7be173..fc91cfe, with the security lens, on the strongest model.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file.
