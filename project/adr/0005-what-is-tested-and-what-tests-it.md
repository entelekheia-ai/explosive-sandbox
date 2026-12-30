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

# ADR-0005: What is tested and what tests it

| Field | Value |
|---|---|
| Status | Accepted |
| Date | 2026-12-26 |
| Deciders | Danilo Borges |
| Supersedes | [ADR-0002](./0002-the-commit-and-what-differs-from-it.md), in part: `verified` no longer needs every file of the run to be the commit's or a package's |

---

## Context

A spec has a `project`, which is cloned, and `files`, texts written into the clone before the run. The record hashed them together, so a script brought to
test a project was a file that the commit does not have, and every such run was `unconfirmed`. Nothing told the project under test from what tests it.

A new file is not harmless for being new. SwiftPM compiles what it finds under `Sources/`, and cargo runs a `build.rs` by itself. A file that the commit does not
have can so become a part of the tested project, with nobody having named it.

## Decision

We will tell a test file from the project by its place alone, and there is one place: `.explosive-sandbox/tests/` in the clone, for what the spec's `files` puts there.

- A test file has a member of its own kind in the list that the run's identifier covers, with its path and hash.
- It leaves a run `verified`, and is counted in the first line, in a field of the answer, in the answer that is kept and in the status.
- A run that brings test files is refused when the project has anything at that place, in any spelling that the disk takes for it. So nothing of the project is taken for one.
- A file of the spec anywhere else is a file of the project, as before: `differs` over a tracked one, `unconfirmed` where the commit has none.
- A file of the spec under a `.git` is refused: the project's own is in no list, and no answer would mention it.
- Where the commit asked for tracks the path of a test file, that path differs.

`verified` then means: every file of the **project** is the commit's or of a package that something vouches for, but for those the first line names.

## Options considered

- **Option A — any file that the commit does not have is a test file** — needs no place; rejected because a review compiled such a file into the tested library, with the
  answer still `verified`.
- **Option B — the caller says which files are tests** — free of any place; rejected because the caller can be wrong or hostile, and a file under `Sources/` would only need the
  name.
- **Option C (chosen) — one place** — a hidden folder is in no build that the known tools make by default, and nobody has to be believed.
- **An exception in `verify` for all of `.explosive-sandbox/`** — rejected as a place to hide a file: only what the stage wrote is let through.

## Consequences

- `verified` read alone says less than before: the files beside the project are in the count, and not in the word.
- A test can change how the project behaves, by what it runs, sets and writes. That is what a test is for, and no answer says that it did not.
- A tool that goes through hidden folders by itself can pick up a file there, and a link of the project, or a workspace of its lockfile, can lead to the place. The
  commit has what makes it so, for who reads it.
- A project that has its own `.explosive-sandbox/tests` cannot be tested with test files until it moves them.
- `files.tree` in the journal covers the test files: the same project with other tests has another.

## Related

- [Plan-009](../plans/shipped/009-a-certificate-to-share.md) — the design, and the declaration that rests on it.
- [ADR-0002](./0002-the-commit-and-what-differs-from-it.md) — how the content of a run is recorded, which stands.
