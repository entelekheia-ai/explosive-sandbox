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

# Task: The form of the declaration, and what the journal needs for it

| Field | Value |
|---|---|
| Status | Planned |
| Created | 2026-12-26 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-009](../plans/009-a-certificate-to-share.md), Track 2, first of three |

---

## Context

Track 2 is in three parts, one after the other since they share files: this one, [052](./052-the-record-and-the-writing.md) and
[053](./053-asking-for-a-declaration.md). The form is decided in the main loop and frozen here before any of them is given to an
implementer. The track's acceptance is in the plan and is observed over the three together, in 053.

Gate, one build directory and `CARGO_INCREMENTAL=0`: `cargo test --workspace`; `cargo test --features integration` with its targets
named, without `container_service`; the Swift tests of the binding and of `SandboxKit`; `./scripts/check.sh`. Free disk is looked at before
each large build, and the work stops under 5 GB.

Owns: a new `crates/core/src/certificate.rs`, `crates/core/src/state.rs`, `status.rs`, `document.rs`, `src/run.rs`, `src/backend/container.rs`, their
tests.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The form | M |
| 2 | P0 | What the journal's line gains | M |

### 1. The form — P0

**What:** `Declaration` in the core, with its JSON Schema (`schema declaration`), its file's name, and one function that makes it of a journal's
line and an answer of `verify`. It takes each field by name: nothing of a run gets in by being new.
**Change:** `about` has 1 to 200 characters, no control character and none that changes the direction of text. `projectFolder` has the same bounds and is
there only for a folder inside the repository. `testedAt` is the run's start, a day in UTC. `packages` is by manager and step, as Plan-010 has them.
`enforced` is the verdict's with its own words: `memory`, `network`, `filesystem`, `pids`, `disk`, `tree`. `reading` is
free text of who asks, required, of 1 to 1000 characters, with the bounds of `about` for the rest. `testFiles`, `excepted`,
`packages` and `projectFolder` are left out when they have nothing to say. There is no field for the outcome, for the form's version, or with a fixed text.

### 2. What the journal's line gains — P0

**What:** the image's name and digest, what the policy filled in (limits, network, masks), and the hash of the spec.
**Change:** the digest is `configuration.descriptor.digest` of `container image inspect`, asked before the run and again after it. The hash is
SHA-256 over the spec as it was parsed, in one fixed form, so that MCP and the command line give the same one, with the names of the
environment's variables and not their values. A secure run gets none of the three. The status leaves them out.

## Implementation order

- [ ] The merge of Track 1, and this file read again: `Verification` has here `signed` and `excepted` alone, and Plan-010's Track 2 keeps in it the counts by
      manager and step, of `signed`, `published`, `git-commit` and `locked`
- [ ] A package whose version its host has withdrawn is still vouched for: the declaration says how many, if the answer of `verify` counts them
- [ ] The form as types, committed as the contract of 052 and 053, in the main loop
- [ ] Item 2, by one implementer behind the gate

## Surprises & Discoveries

- Observation: the plan's example has `"filesystem": "hard"`, which no run says: the container backend says `clone`, and `pids` and `tree` were not in
  it. Evidence: `enforced` in `src/backend/container.rs`. The example is corrected with this file.
- Observation: nothing reads an image's digest today; `image_listed` compares a name and a tag. `container` 1.8.0 gives it.
- Ruling: the hash of the spec leaves the environment's values out, and `save --spec` says that they were not compared — the journal holds no
  value today, and a hash would let a short secret be guessed — cost if wrong: a spec with another value is taken for the same.
- Ruling: a tag that names another digest after the run than before leaves the image's digest out of the record — cost if wrong: a record
  without a digest.
- Ruling: the form is told by the version in `by`, so a change of the form always comes with a new version, and `check` reads the form of each version released
  before it — cost if wrong: two builds of one version with two forms, which only the trial can have.
