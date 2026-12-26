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

# Task: The full record, and the writing of the declaration

| Field | Value |
|---|---|
| Status | Planned |
| Created | 2026-12-26 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-009](../plans/009-a-certificate-to-share.md), Track 2, second of three |

---

## Context

After [051](./051-the-form-of-the-declaration.md). Here are the private record, the writing in the tested repository, and `certificate check` as functions; the
entrances are [053](./053-asking-for-a-declaration.md).

Gate, one build directory and `CARGO_INCREMENTAL=0`: `cargo test --workspace`; `cargo test --features integration` with its targets
named, without `container_service`; the Swift tests of the binding and of `SandboxKit`; `./scripts/check.sh`. Free disk is looked at before
each large build, and the work stops under 5 GB.

Owns: a new `src/certificate.rs` and its tests; `src/repo.rs` for the root of the checkout alone; `crates/core/src/data.rs` for the folder's name; `crates/core/src/certificate.rs`.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The record | M |
| 2 | P0 | The writing | M |
| 3 | P0 | The check | M |

### 1. The record — P0

**What:** `certificates/<digest>/` in the data directory, for the user alone, made whole under another name and then renamed.
**Change:** the digest is SHA-256 over a line that names the form, then each part in a fixed order with a byte that says whether it is there and its
length in 8 bytes: the declaration without `record`, the journal's line, the answer of `verify`, the spec, what the policy filled in, the image,
and the 128 random bits.

### 2. The writing — P0

**What:** one new file in `.explosive-sandbox/journal/` at the repository's root, by the host, after the run let go of its slot.
**Change:** from a descriptor of the root, each folder is made if absent and opened without following a link; the file is made with `O_EXCL` and
`O_NOFOLLOW`, and removed if its writing fails, and the record with it. Nothing is written after a cancelled call. The repository is opened
again each time, also with a kept answer, and must have the run's commit and the same folder in it.

The folder's `README.md` is written after the declaration, by the same rules, when no name there is `readme.md` in any letter case, a link or a folder
included. Its text is a constant with the version's address.

### 3. The check — P0

**What:** the file is read with a bound and without following a link; the form, the commit and the record are answered apart.
**Change:** with the record at hand its digest is computed again, and each field of the declaration is compared with the one in it. Exit code 0 only
when the record is there and agrees, 1 when something contradicts, 2 when the file is no declaration or one of a later version, and 3 when the record is not on this machine, with
the sentence that nothing of the test could be checked.

## Implementation order

- [ ] The contract of 051 is committed
- [ ] Red tests: the first declaration makes the `README.md`, the second leaves its bytes and its times, one of the project's, `readme.md` and a link stay as they are; a link, a file and a pipe in the place of each folder; an existing file; one changed byte in each part of the record; each field of a declaration
      changed with `record` kept; a digest that is a path; a file over the bound; control characters in each text
- [ ] Items 1 to 3, by one implementer behind the gate

## Surprises & Discoveries

- Ruling: the declaration is itself a part of the record's digest — else a declaration with the commit or the sentence changed, and `record` kept, would
  still name a good record — cost if wrong: none known; the record has one part more.
- Ruling: the repository's root must be under the policy's `projectPaths`, and the refusal names that key — a project can be an admitted folder of a
  repository that is not admitted, and the file goes to the root — cost if wrong: the user adds the root to the policy to have a declaration.
- Ruling: a `README.md` that cannot be written leaves the declaration in place, and the answer says so — the declaration is what was asked for — cost if
  wrong: a folder with no page until the next one.
- Ruling: the record holds what the run printed, as the journal's line does, and the reference says so.
