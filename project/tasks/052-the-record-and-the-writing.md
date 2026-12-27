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
| Status | In Progress |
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
**Change:** the digest is SHA-256 over the line `explosive-sandbox record 1\n`, then each part in this order: a byte that is 1 when the part is there and 0 when it is not, and for one that is there
its length in 8 bytes, the high one first, and its bytes. The journal's line has what the policy filled in and the image, so they are no parts of their own.

| Part | File | |
|---|---|---|
| the declaration | `declaration.json` | `Declaration::covered` |
| the run | `run.json` | the journal's line as `serde_json` writes the entry that was read |
| the answer | `verification.json` | the kept `Verification` it rests on |
| the spec | `spec.json` | with the test files, and the environment's values empty; absent when it is not at hand |
| the random bits | `random` | 16 bytes of the system's |

### 2. The writing — P0

**What:** one new file in `.explosive-sandbox/journal/` at the repository's root, by the host, after the run let go of its slot.
**Change:** from a descriptor of the root, each folder is made if absent and opened without following a link; the file is made with `O_EXCL` and
`O_NOFOLLOW`, and removed if its writing fails, and the record with it. Nothing is written after a cancelled call. The repository is opened
again each time, also with a kept answer, and must have the run's commit and the same folder in it.

The folder's `README.md` is written after the declaration, by the same rules, when no name there is `readme.md` in any letter case, a link or a folder
included. Its text is `src/certificate/page.md`, with the version in the place of `{version}`.

### 3. The check — P0

**What:** the file is read with a bound and without following a link; the form, the commit and the record are answered apart.
**Change:** with the record at hand its digest is computed again, and each field of the declaration is compared with the one in it. Exit code 0 only
when the record is there and agrees and the repository has the commit, 1 when something contradicts, 2 when the file is no declaration or one of a later version, and 3 when the record is not on this machine or the commit is not in the repository, with
the sentence that says what could not be checked.

## Design

`src/certificate.rs` has four functions, over a data directory that is given, and no global state. An implementer that finds one of these wrong against the code stops and says so.

1. `declare(data, run, project, request, spec, policy, ask, cancelled) -> Result<Declared, Refusal>`, for a run in the journal. In this order: `Request::check`; `check_private`; the entry, by `journal::find`;
   `certificate::passed`; the hash of `spec`, when one is given, against `specHash`, which has to be there; the repository's root, which is the canonical `project` without `Checkout::inside`,
   under `projectPaths`; the answer; `Declaration::of`; `cancelled()`; the record; the declaration; the page. `Declared` has the path of the file, the digest, and why the page was not written, if it was not.
2. **The answer** is the one that stands by `Verification::standing` when it is `verified` about the run's own commit, and else `ask()`, which makes one and keeps it; one that stands and `differs` is the end. With a kept
   answer the repository is still opened: `verify.rs` gives one function that says whether it has the commit the entry started from, at the same folder, and nothing is written without that.
3. `before(spec, request, secure, policy) -> Result<(), Refusal>`, asked before a run: the request; a secure run; no project; the root not admitted; no commit at `HEAD`, or none that
   has the folder; and `.explosive-sandbox` or its `journal` there as anything but a folder. It writes nothing.
4. `check(data, file, repo) -> Checked`, with the four results and exit codes of item 3 above, the summary in a sentence of ours, and no text of the file.

Paths are walked from the root's descriptor with `openat`, `O_NOFOLLOW` and `O_DIRECTORY`, one step at a time. New folders in the repository are 0755 and files 0644; the record's are 0700
and 0600. `Policy` gets one public function that says whether a path is under `projectPaths`, used by the check of today too.

## Implementation order

- [x] The contract of 051 is committed
- [x] Red tests: the first declaration makes the `README.md`, the second leaves its bytes and its times, one of the project's, `readme.md` and a link stay as they are; a link, a file and a pipe in the place of each folder; an existing file; one changed byte in each part of the record; each field of a declaration
      changed with `record` kept; a digest that is a path; a file over the bound; control characters in each text
- [x] Items 1 to 3, by one implementer behind the gate

## Surprises & Discoveries

- Ruling: the declaration is itself a part of the record's digest — else a declaration with the commit or the sentence changed, and `record` kept, would
  still name a good record — cost if wrong: none known; the record has one part more.
- Ruling: the repository's root must be under the policy's `projectPaths`, and the refusal names that key — a project can be an admitted folder of a
  repository that is not admitted, and the file goes to the root — cost if wrong: the user adds the root to the policy to have a declaration.
- Ruling: a `README.md` that cannot be written leaves the declaration in place, and the answer says so — the declaration is what was asked for — cost if
  wrong: a folder with no page until the next one.
- Ruling: the record holds what the run printed, as the journal's line does, and the reference says so.
- Ruling: a part of the record that is missing, a link or over its bound is a record that was changed, exit 1; a data directory that is not the user's alone is as none, exit 3 — cost if
  wrong: another number.
- Ruling: a declaration that `check` could not read back is refused before anything is written — cost if wrong: none known.
- Ruling: a refusal by `verify` repeats its sentence, which can have names of the project, as `verify` itself shows them to who asked — cost if wrong: a name of the project in an
  answer.
- Ruling: `.explosive-sandbox` and `journal` can stay, empty, when the file then cannot be written — cost if wrong: an empty folder, which git does not see.
- Deferred minor: a program killed as it makes a record leaves a `.new-…` folder in `certificates/`, which nothing removes.
- Deferred minor: `src/certificate.rs` has its own few lines that open and make by descriptor, since those of `src/stage.rs` are private to it.
