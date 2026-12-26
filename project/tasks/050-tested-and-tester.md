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

# Task: Tested and tester

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-26 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-009](../plans/009-a-certificate-to-share.md), Track 1 |

---

## Context

A script in the spec's `files` is recorded as one more file the commit does not have, so every run with one is `unconfirmed`. Read again
against `67d4666`, which has Plan-010's Tracks 1 and 2.

Done means, from the plan: a run of an unchanged project with one test file is `verified` and says so in its first line, in the kept answer
and in the status; a file under `Sources/` or at a new `build.rs` leaves it `unconfirmed`; one under `.git` or `.GIT` is refused, as is a run with
test files on a project that has the folder; an untracked file of the project is never covered by a test file beside it. ADR-0005 is
written, and `README.md` and `docs/reference/verify.md` are corrected. A security review by an agent that did not write the code, on the strongest model.

Gate, one build directory and `CARGO_INCREMENTAL=0`: `cargo test --workspace`; `cargo test --features integration` with its targets
named, without `container_service`; the Swift tests of the binding and of `SandboxKit`; `./scripts/check.sh`. Free disk is looked at before
each large build, and the work stops under 5 GB.

Owns: `crates/core/src/spec.rs`, `state.rs`, `status.rs`; `src/stage.rs`, `src/compose.rs`, `src/verify.rs`; their tests, and none of
`src/packages/`; `crates/ffi` and `SandboxKit` where a new field breaks them; the documents above.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The keys of `files` that are refused | S |
| 2 | P0 | The place is the stage's own | M |
| 3 | P0 | A member of a kind of its own | M |
| 4 | P0 | `verify` and the count | M |
| 5 | P0 | ADR-0005 and the documents | S |

### 1. The keys of `files` that are refused — P0

**What:** `RunSpec::check` refuses a key with a component that is `.git` in any letter case, at any depth and as the whole key. It refuses one
that reaches for the place under another spelling than `.explosive-sandbox/tests/`.
**Why:** `in_git` in `src/stage/tree.rs` leaves the project's `.git` out of the members, so what is written there is in no answer. `.GIT` is the
same folder on most Macs.

### 2. The place is the stage's own — P0

**What:** with a test file in the spec, the run is refused when the project has anything at the place: a folder, a file, a link or a pipe.
**Change:** before `files` is written in `Stage::fill` and `Stage::fill_on_image`, it is looked up in the project and in the stage, following no
link, in two ways: by asking the file system for the name, and by comparing the names in the folder without regard to case. The parent
folder is refused too when the disk has it under another spelling, since a listing gives the name on the disk.

### 3. A member of a kind of its own — P0

**What:** `kind=test`, one member for each test file, with its path and hash, in `src/compose.rs`.
**Change:** three things in the code as it is would hide one. `Tree::add` gives an untracked folder one member, so it has to go into
`.explosive-sandbox` when the stage wrote test files, and give all else in it, an uncommitted `journal/` for one, the member it has today. `Tree::what`
asks for packages and tolerated files first, so the place comes before both, and the engine of packages passes over it: else
`.explosive-sandbox/tests/node_modules/x` is a package and a `.DS_Store` there is let through. A test file is never the same as a tracked
one, whatever its content.

### 4. `verify` and the count — P0

**What:** `read_member` takes the kind only under the exact place. A test file where the commit asked for has nothing leaves the result as it is; where
it tracks something, that path differs.
**Change:** `testFiles` in `Report`, `Verification`, `VerificationBrief` and `FilesRead`, and in the first line whatever the result:
`verified, with 1 test file beside the project: every file of the project is the commit's.`

### 5. ADR-0005 and the documents — P0

ADR-0005 says what "verified" means now, that a test file can change how the project behaves, and that a tool which reads hidden folders can
pick one up by itself. ADR-0002 is accepted, so its text stays; its header says which sentence is superseded.

## Design

Decided in the main loop; an implementer that finds one of these wrong against the code stops and says so.

1. **Names.** In the core: `TESTS = ".explosive-sandbox/tests"`, `is_test(path)` for a path below it, exact, and `folded(name)`, moved there from
   `src/packages.rs` and used by both: upper case, then lower case, which makes `ſ` an `s` and `ﬆ` an `st`. `check_files_key` refuses a key with a component whose
   `folded` is `.git`, and one whose first component, or first two, are the place's when folded and not as written.
2. **The stage.** `fill` and `fill_on_image`, when a key of `files` is a test's, look the place up in the project and in the stage before writing. In each: a name in
   the root whose `folded` is `.explosive-sandbox` and which is not that name as written is refused; in that folder, a name whose `folded` is `tests` is
   refused, and so is anything `fstatat` finds at `tests` without following a link. The refusal says which path is in the way. `Stage` keeps that it wrote
   test files.
3. **What is a test file:** each file `before` has below the place, when the stage wrote test files; in `Contents` as a set of paths, `tests`. `hash_now` leaves them
   out of `tolerated`, and gives `packages::inspect` the entries without `.explosive-sandbox/tests` and what is below it. So the engine does not change.
4. **The members.** `What::Test(Id)`, asked for first in `Tree::what`, and `kind=test` in `Tree::member`. `Tree::add` goes into a folder that is above or in the place
   when there are test files, by the way it has for the folders that hold packages, so that an empty one still has its member. `Tree::compare` never takes a
   test file, or a folder above one, for the same as the tracked one, and goes into the folder.
5. **`verify`.** `read_member` takes `kind=test` with no other refinement, for a path that `is_test`, as `Had::Test`. In `Compare::folder`, where the commit asked for has
   nothing it is added to `Report::test_files`, which is in no reason and not in `untracked`; where it has something, to `differing`.
6. **The count.** `testFiles` is a number, left out when it is 0, in `FilesRead`, `Verification` and `VerificationBrief`, and is `Paths` in `Report`. When
   folders stand for files, the report's number is that of `files.testFiles`. `VerificationBrief` has it only with an answer.
7. **The first line,** after the word and before the packages, for each of the three results: `verified, with 1 test file beside the project, packages: …: every file of
   the project is …`; `unconfirmed, with 2 test files beside the project: nothing differs, and …`. With no test file every line is as today, to the letter.

## Implementation order

- [x] The merge of Plan-010's Track 2, and this file read again against it
- [ ] Red tests for each line of the acceptance, and for each case below
- [ ] Items 1 to 4, by one implementer: may touch what this track owns, commits nothing, returns the gate's output
- [ ] Item 5, in the main loop
- [ ] The security review, its triage in the main loop, and the acceptance observed here

Cases beside the acceptance: `teſts` and `teﬆs` for `tests`, and `.exploſive-sandbox`; `.Explosive-Sandbox` in the project; a masked `tests`; a
`tests` that is a pipe on a disk image; an untracked file in `.explosive-sandbox/` beside a test file; a tracked and deleted
`.explosive-sandbox/tests/a`; `--commit` with one that tracks the path; a list too long, which stays `unconfirmed`; a secure run; a project that is
a folder of its repository; a run with no project; and packages in a
folder with a name near the place's, and beside it, which the engine still compares.

## Surprises & Discoveries

- Observation: APFS as macOS makes it takes `teſts`, `teﬆs` and `teﬅs` for `tests`, and `.exploſive-ſandbox` for `.explosive-sandbox`. For `.git` only the
  letter case matters: `.gıt`, a zero-width character, a space or a dot at the end are other names. Evidence: a folder made and each spelling
  asked for with `lstat`, 2026-12-26. So a comparison of letters is enough for `.git` and not for the place.
- Ruling: the place is looked up in the project as well as in the stage — masks are applied, and pipes left out on a disk image, before `files` is
  written — cost if wrong: a run is refused that could have been made.
- Ruling: a list so long that folders stand for files is `unconfirmed` with test files as without — cost if wrong: a very large project gets no
  declaration.
- Ruling: `files.tree` covers the test files, as it does every file of the stage, and its description says so — cost if wrong: two runs of one
  project with other tests have two trees.
- Ruling: `cwd` is as today; a folder it makes at the place, with no test file, is a new folder of the project — cost if wrong: such a run is `unconfirmed`.
- Deferred minor: a `cwd` under `.git` makes empty folders there that no answer mentions.
- Observation: the packages' engine takes the entries of the stage as they are given to it, so the place is left out before it and no line of it changes.
  Evidence: `packages::Stage::entries` and `seen` in `src/packages.rs`.
- Observation: a commit can track a test file's path with the same content while the project has it deleted; the folder's hash is then the commit's, and the
  comparison would stop there and name no test file. `Tree::compare` goes in.
