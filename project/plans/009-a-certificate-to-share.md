---
vibe-ops-template: plan@3
---

<!--
 Copyright (c) 2026 Danilo Borges (https://github.com/daniloborges)

 Licensed under the Apache License, Version 2.0 (the "License");
 you may not use this file except in compliance with the License.
 You may obtain a copy of the License at

 https://www.apache.org/licenses/LICENSE-2.0
-->

# Plan-009: A certificate to share

| Field | Value |
|---|---|
| Status | Backlog |
| Created | 2026-12-25 |
| Author | Danilo Borges |
| Depends on | [Plan-006](./shipped/006-run-provenance.md) |
| Related | [Plan-007](./007-the-app-is-the-package.md), [ADR-0002](../adr/0002-the-commit-and-what-differs-from-it.md) |

---

## Summary

A project can show that it was tested in the sandbox. After a run, its user saves a short declaration in the tested
repository, in `.explosive-sandbox/`: which commit was tested, when, under what isolation, and how it ended. How it was
tested stays out: no command, no image, no output, no test script. The full record stays on the user's machine, and the
declaration has its hash, so that the user can show the record later to someone they choose. For this the record first has to
tell the project under test from the files that test it, which today it mixes.

## Goals

1. One command, given by the user after a run, writes the declaration into the repository. No run ever writes there.
2. The declaration says nothing that would help repeat the test: no command, image, output, path or name of a test file.
3. A run with test files beside an unchanged project is `verified`, and its answer says that they were there.
4. The full record behind a declaration, with the test files, outlives the journal's rotation, on the user's machine only.
5. ref-id, a public repository with four implementations of one format, has a declaration for its round of hostile input,
   and what that showed is in this plan before the format is released.

## Scope

### In scope

- The files given in the spec's `files` told apart in the record and in the answer of `verify`.
- `explosive-sandbox certificate save` and `certificate check`, the public form, and the private copy.
- A first real use, on ref-id.
- A folder of test files, given by the spec, beside the project.

### Out of scope

- **A signature of our own.** Who declares is known by the signed commit that adds the file. A key of the sandbox would prove
  that a certain program wrote it, and the user holds that program.
- **Proof for a stranger that the test ran.** Nothing here gives it; see "What it proves".
- **The app.** Its certificate screen is Plan-007's Track 6. A button that calls `certificate save` comes after it.
- **Saving over MCP.** A declaration is the user's to make.
- **Declarations for packages of cargo, SwiftPM and Python.** `verify` checks npm's alone, and the declaration says so.

## Design

### Tested and tester

A spec has `project`, a folder that is cloned, and `files`, texts written into the clone before the run. The record hashes
them all together, so a script in `files` is one more file that the commit does not have, and `verify` says `unconfirmed`.

The stage knows which files it wrote. Each becomes a member of a kind of its own, with its hash, and still counts for the
digest over all members. `verify` then treats it by where it landed:

| The file from `files` | Is | `verify` |
|---|---|---|
| at a path the commit has not, outside any `node_modules` | a test file | leaves the run `verified`; the first line says how many there were |
| at a path the commit has | a change of the project | `differs`, unless its content is the commit's |
| inside a `node_modules` | a change of a package | as any other file there |

A test file can still change how the project behaves, as a configuration that a tool finds by its name does. So the answer never
leaves the test files out of its first line. The form of the members has not been in a release yet, so nothing has to read an
older one.

### The declaration

`certificate save --run <run> --repo <dir> --about "<sentence>"` writes one JSON file,
`.explosive-sandbox/<date>-<commit, 12 digits>-<digest, 8 digits>.json`, at the root of the repository:

```json
{
  "formatVersion": 1,
  "commit": "2d00fbf…",
  "folder": "",
  "testedAt": "2026-12-25",
  "about": "Hostile input against the four implementations",
  "outcome": { "kind": "ok", "exitCode": 0 },
  "project": { "result": "verified", "signedPackages": 41, "reasons": [] },
  "testFiles": 1,
  "enforced": { "memory": "hard", "network": "hard" },
  "by": "explosive-sandbox 0.3.0",
  "record": "sha256:…",
  "notProved": "Written by who ran the test. Nothing signs it."
}
```

- `about` is the user's own sentence. The command asks for it, and is the only text in the file that is not from a closed list.
- `outcome` is how the command ended. A command that prints failures and exits with 0 is `ok`, and `save` reminds the user of
  that.
- `project` is the kept answer of `verify` against the run's own commit, with the names of its reasons and how many there are of
  each, never the paths. With no such answer, `save` asks for `verify` first.
- `enforced` is the verdict's own, so nothing is claimed that the backend did not enforce.

`save` shows the whole file and asks before it writes. It says so when the outcome is not `ok`, or the project is not `verified`:
a failure published before its fix tells an attacker where to look. Without a terminal it refuses, unless `--yes` is given. It
refuses a `secure` run, whose record was not kept, and a run with no commit.

It writes on the host, in a folder that may hold a hostile project. The folder is opened without following a link, the file is
created new and never replaced, and nothing else in the repository is read but the objects `verify` already reads.

The next run needs no exception for the folder. Once the declaration is committed, it is a file of the commit as any other.
Saved and not yet committed, it is a new file, and a run made then is `unconfirmed`: the command says to run first and save
after.

### The full record

`certificates/<digest>/` in the data directory holds the journal's line, the answer of `verify`, the test files, and a random
number. `record` in the declaration is the SHA-256 of them all in a fixed order. The random number is there because a command is
short: without it, whoever suspects one could confirm it by the hash.

The journal has the hash of a test file and not its text, nor the image the run used. The entry gains the image's name and
digest. The test files are read again at `save`, from the spec given with `--spec`, and their hashes compared with the record's;
if they changed since, `save` refuses. This way no run keeps their text by default.

This folder is not rotated. `certificate check <file> --repo <dir>` says whether the declaration is well formed, whether the
repository has its commit, and, on the machine that has the record, whether the record is still the one it names.

### What it proves

| Who reads it | Can check | Has to believe |
|---|---|---|
| anyone | the commit exists; who added the file, if that commit is signed | that the test ran, and how it ended |
| someone the user shows the record to | that the record is the one declared then, and what was run | that the record is of a real run |
| who repeats the test from the record | the outcome, by their own run | nothing |

The file says in its own text that nothing signs it. The README and the reference say the same, and never "proof" or "certified
by".

### A folder of test files

`files` holds texts in a JSON, which suits a few scripts. For more, the spec gains `tests`, a folder of the host. It is cloned
beside the project and not into it, reached by the run at a path given in an environment variable, and recorded as test files.
The policy's `projectPaths` and `masks` apply to it as to the project. It comes last: the first real use needs one script.

### ref-id as the first use

ref-id keeps its hostile-input batteries in the repository, in `.agents/skills/verify-hostile-input/`, so they are public and
part of the tested commit. What is given in `files` is one script that calls them in order and ends with an error if any found
something. Three things of that repository shape the test:

- A working checkout has build output and dependencies of four languages. The run starts from a fresh clone, with npm's packages
  installed.
- The run has no network. The dependencies of Rust, Swift and Python come in the image, and are covered by no check. The user's
  sentence should not suggest that they are.
- Its `security-insights.yml` has a self assessment with an `evidence` address, where the declaration belongs.

## Tracks

The order is 1, 2, 3, 4. Track 1 writes in `src/stage.rs`, `src/compose.rs` and `src/verify.rs`, which Plan-007's Track 3 and
Plan-008 write in too, so it is in before either starts. The release of 0.3.0 waits for Track 3.

- [ ] **Track 1 — Tested and tester.** The kind of member, the answer of `verify`, the image in the entry. At the end, a run of
      an unchanged project with one script in `files` is `verified` and says so in its first line; the same script over a tracked
      file gives `differs`, and inside `node_modules` an altered package; and a project that has a file made to look like a test
      file gains nothing by it. A security review on the strongest model reads it before it merges.
- [ ] **Track 2 — Save and check.** The two commands, the public form, the private copy, the reference page. At the end, a
      declaration holds none of the command, the output, the image, the paths or the names of test files of a run made to have a
      distinct text in each; a `.explosive-sandbox` that is a link, a file or a pipe is refused; a test file changed since the
      run is refused; the record outlives the journal; and one changed byte of it fails `check`. It writes ADR-0004, on the
      public form and what it does not prove. A security review on the strongest model reads it before it merges.
- [ ] **Track 3 — ref-id.** The image with the four languages, a local build of this version, the round, and the declaration in
      ref-id by its maintainer. At the end, the declaration is in the repository or the reason it is not is here, and the form was
      corrected by what the use showed.
- [ ] **Track 4 — A folder of test files.** `tests` in the spec, on both backends. At the end, a run reads a binary file from it,
      cannot reach the original folder, and is `verified`.
- [ ] Run `/vibe-ops:close-plan` — retrospective against the goals, the demotion check. The plan file itself is
      kept. Stays unchecked until the plan is actually closed; a track list that is otherwise complete but has
      this box open is not finished.

## Success criteria

- `certificate save` on a verified run writes one file, and `git status` in the repository shows that file and no other.
- `certificate check` accepts it in a fresh clone that has the commit, on a machine without the record, and says what it could
  not check there.
- `cargo test --workspace` and `cargo test --features integration` pass, and `./scripts/check.sh; echo $?` prints `0`.

---

<!-- ===== LIVING SECTIONS — maintained during the work, not written at the end ===== -->

## Decision Log

- Decision: what is shared is a declaration, with the commit and the result, and without the command, the image, the scripts or
  the method.
  Rationale: the maintainer's ruling: with the method, someone who does not know how to attack could repeat it. It is also the
  practice of penetration testing, where a letter is shared and the report is not, and SLSA's summary of a verification allows
  details to be left out for the same reason.
  Date / Author: 2026-12-25 / Danilo Borges

- Decision: it is kept in the tested repository, in `.explosive-sandbox/`.
  Rationale: the maintainer's ruling: today the record is only in the local journal, and nobody else can see that a check was
  made.
  Date / Author: 2026-12-25 / Danilo Borges

- Decision: the record tells the tested project from the files that test it.
  Rationale: the maintainer asked whether it did. It does not, and every run with a script in `files` is `unconfirmed` for it.
  Date / Author: 2026-12-25 / Danilo Borges

- Decision: 0.3.0 is released after the test on ref-id.
  Rationale: once released, the form of the declaration and of the members has to go on being read.
  Date / Author: 2026-12-25 / Danilo Borges

- Decision: no exception for `.explosive-sandbox/` in `verify`, the digest of the test files is not published, and the folder of
  test files comes last.
  Rationale: a committed declaration is a file of the commit, and an exception would be a place to hide a file. The hash of a known
  script would tell that it was used. ref-id's batteries are in its own repository.
  Date / Author: 2026-12-25 / the coordinating session, revertible by the maintainer

- Decision: implementation goes to subagents by track, behind the repository's gate; the public form, what the declaration claims
  and the security reviews' triage stay with the session that runs the plan.
  Rationale: the form is a promise to readers outside, and a plausible wrong sentence in it is the failure to avoid.
  Date / Author: 2026-12-25 / the coordinating session, revertible by the maintainer

## Outcomes & Retrospective

Nothing yet.

<!-- ===== END LIVING SECTIONS ===== -->

---

## Related

- [Plan-006](./shipped/006-run-provenance.md) — the record and `verify`.
- [Plan-007](./007-the-app-is-the-package.md) — the certificate's screen in the app.
- [Plan-008](./008-the-git-formats-of-3-0.md) — a commit's name of 64 digits, which `commit` in the declaration then holds.
