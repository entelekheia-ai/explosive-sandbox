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

- Test files in a place of their own, told apart in the record and in the answer of `verify`.
- `explosive-sandbox certificate save` and `certificate check`, the public form, and the private copy.
- A first real use, on ref-id.
- A folder of test files, given by the spec, for a test whose scripts are in no public repository.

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

A new file is not harmless for being new. SwiftPM compiles any file it finds under `Sources/`, and cargo runs a `build.rs` by
itself. So a file counts as a test file by its place alone, and there is one place: `.explosive-sandbox/tests/` in the clone.

| The file from `files` | Is | `verify` |
|---|---|---|
| under `.explosive-sandbox/tests/` | a test file | leaves the run `verified`; the first line says how many there were |
| anywhere else | a file of the project, as today | `differs` over a tracked file, `unconfirmed` where the commit has none |
| under a `.git`, in any letter case | refused | today it is written and no answer mentions it |

A run is refused when it has test files and the project already has something at `.explosive-sandbox/tests`, in any letter case.
The place is then the stage's own: nothing of the project can be taken for a test file. The members say so with a kind of their
own, and count for the digest over all members.

The number of test files is in the first line of the answer, in a field of it, in the answer that is kept and in the one the
status shows: whoever reads only `verified` in one of them would not know. A test can still change how the project behaves, by
what it runs and sets, which is what a test is for.

"Verified" gets a new meaning by this, so ADR-0005 states it, and ADR-0002's sentence is marked as superseded.

### The declaration

`certificate save --run <run> --repo <dir> --spec <file> --about "<sentence>"` writes one JSON file,
`.explosive-sandbox/<date>-<commit, 12 digits>-<digest, 8 digits>.json`, at the root of the repository:

```json
{
  "formatVersion": 1,
  "commit": "2d00fbf…",
  "folder": "",
  "testedAt": "2026-12-25",
  "about": "Hostile input against the four implementations",
  "ended": { "kind": "ok", "exitCode": 0 },
  "filesMatchCommit": { "result": "verified", "signedNpmPackages": 117, "excepted": 1, "reasons": [] },
  "testFiles": 1,
  "enforced": { "memory": "hard", "network": "blocked", "filesystem": "hard", "disk": "soft" },
  "by": "explosive-sandbox 0.3.0",
  "record": "sha256:…",
  "reading": "Written by who ran the test; nothing signs it. Exit code 0 means that the command ended with 0. Only the project's files and its npm packages were compared: not its .git, nor what came with the system image."
}
```

- `about` is the user's own sentence, with a bound and no control characters. With `folder`, it is the only free text.
- `ended` is how the command ended. A command that prints failures and exits with 0 is `ok`; `save` reminds the user of that, and
  `reading` tells the reader.
- `filesMatchCommit` is the kept answer of `verify` against the run's own commit: the names of its reasons and how many there are
  of each, and how many files were let through. Never a path. With no such answer, `save` asks for `verify` first. The field is not
  called `verified`, since a reader would take that for the project.
- `enforced` is the verdict's, whole. On `macos-native` it says `best-effort` for the file system, and a reader has to see it.

`save` shows the whole file and asks before it writes. It says so when the command did not end well, or the files do not match the
commit: a failure published before its fix tells an attacker where to look. Without a terminal it refuses, unless `--yes` is given.
It refuses a `secure` run, whose record was not kept, and a run with no commit.

It writes on the host, in a folder that may hold a hostile project. The folder is opened without following a link, the file is
created new and never replaced, and nothing else in the repository is read but the objects `verify` already reads. `AGENTS.md`
says that the original project is never writable; that stays true of every run, and the line gains this one exception, a new file
that the user asks for outside any run.

The next run needs no exception for the folder. Once the declaration is committed, it is a file of the commit as any other.
Saved and not yet committed, it is a new file, and a run made then is `unconfirmed`: the command says to run first and save
after.

### The full record

`certificates/<digest>/` in the data directory holds the journal's line, the answer of `verify`, the whole spec, the test files,
and a random number of 128 bits. `record` in the declaration is the SHA-256 of them all in a fixed order, each with its length. The
random number is there because a command is short: without it, whoever suspects one could confirm it by the hash.

The journal does not have what a repetition needs: neither the environment, the working folder, the network asked for and the
image, nor the limits and masks that the policy filled in. The entry gains the image's name and digest, the limits as they were
applied, the masks, and one hash over the spec. The values of the environment are not written, since they can be secrets. At `save`
the user gives the spec again, and it is refused when its hash, or that of a test file, is not the record's. So no run keeps the
text of a test by default.

This folder is not rotated, so the reference page no longer says that deleting `journal/` erases what is stored.

`certificate check <file> --repo <dir>` says whether the declaration is well formed, whether the repository has its commit, and, on
the machine that has the record, whether the record is still the one it names. Everything in the file can be someone else's: it is
read with a bound and without following a link, the digest that names a folder must be 64 hexadecimal digits, and text is printed
with its control characters escaped. Without the record, the answer is that nothing of the test could be checked, never that the
declaration is good.

### What it proves

| Who reads it | Can check | Has to believe |
|---|---|---|
| anyone | the commit exists; who added the file, if that commit is signed | that the test ran, and how it ended |
| someone the user shows the record to | that the record is the one declared then, and what was run | that the record is of a real run |
| who repeats the test from the record | the outcome, by their own run | that the image and the machine are equivalent: an image built on one machine cannot be fetched by its digest |

The file says in its own text that nothing signs it. The README and the reference say the same, and never "proof" or "certified
by".

### A folder of test files

`files` holds texts in a JSON, which suits a few scripts. For more, the spec gains `tests`, a folder of the host that is cloned
into `.explosive-sandbox/tests/` of the clone. It needs no second mount and no other kind of member. The policy's `projectPaths` and
`masks` apply to it as to the project.

### ref-id as the first use

ref-id keeps its hostile-input batteries in its public repository, in `.agents/skills/verify-hostile-input/`. Its maintainer is
having it reviewed whether they should stay public. If they leave, they come from the folder of test files. Either way one script
calls them in order. What the reading of that repository and a few runs of it showed:

- **The commit.** Its Swift implementation compiles on Linux only with the fix in ref-id's pull request 69, which itself waits for
  this round. So the round tests a commit of that branch, which has to reach `main` as it is, by a merge commit: squashed, the
  declaration would name a commit that nobody has.
- **The outcome.** The four batteries that look for crashes print what they find and exit with 0. The script has to turn a finding
  into a failure, and a planted finding has to make the run fail before the real round counts.
- **The start.** A fresh clone after `npm ci`, with nothing built on the host. `build.sh` calls `npm ci` again, which without a network
  fails after two minutes with `node_modules` emptied, so the script does not use it.
- **The image.** The tools of the four languages and the dependencies of Rust, Swift and Python, for no network. ref-id's side makes
  it and keeps its recipe. Scratch space goes inside the project's clone: the root is read-only, and `/tmp` is memory of the run.
- **The policy.** The user adds the image and the folder, and higher ceilings: the defaults allow 2048 MiB, 300 s and only
  `alpine`.
- **What it does not cover.** Three of the four implementations have dependencies that no signature was checked for.
- **The address.** `security-insights.yml` has a self assessment that says every change of input handling is tested before it merges.
  One declaration does not show that, so it is added beside the address there today, and does not replace it.

The first declaration is saved on a branch of ref-id and is not merged. The one that is published is made with the released 0.3.0,
since `by` names the version and the trial may change the form.

## Tracks

The order is 1, 2, 3, 4, 5. Track 1 writes in `src/stage.rs`, `src/compose.rs` and `src/verify.rs`, and is in before Plan-007's
Track 3 and Plan-008's Track 4, which write there too. The release of 0.3.0 waits for Track 4.

- [ ] **Track 1 — Tested and tester.** The place, the refusals, the kind of member, the count in every form of the answer, and what
      the entry gains for a repetition. At the end, a run of an unchanged project with one test file is `verified` and says so in its
      first line, in the kept answer and in the status; a file under `Sources/` or at a new `build.rs` leaves it `unconfirmed`; one
      under `.git` or `.GIT` is refused, as is a run with test files on a project that has the folder; and an untracked file
      of the project is never covered by a test file beside it. It writes ADR-0005 and corrects `README.md` and
      `docs/reference/verify.md`. A security review on the strongest model reads it before it merges.
- [ ] **Track 2 — Save and check.** The two commands, the public form, the private copy, the reference page. At the end, a
      declaration of a run made to have a distinct text in the command, the output, the image, the environment, each path and each
      test file has none of them; a `.explosive-sandbox` that is a link, a file or a pipe is refused; a spec with another
      environment, and a test file changed since the run, are refused; the record outlives the journal; one changed byte of it
      fails `check`; and a forged declaration is never answered as good. It writes ADR-0006, on the public form and what it does
      not prove, and corrects `AGENTS.md` and `docs/reference/journal.md`. A security review on the strongest model reads it before
      it merges.
- [ ] **Track 3 — A folder of test files.** `tests` in the spec, on both backends. At the end, a run reads a binary file from it,
      cannot reach the original folder, and is `verified`.
- [ ] **Track 4 — The trial on ref-id.** The image, a local build of this version, a planted finding that makes the round fail, the
      round, and a declaration on a branch. At the end, the form was corrected by what the use showed, and its text was read by the
      maintainer as a stranger would.
- [ ] **Track 5 — The published declaration.** After 0.3.0 is released, the round again and the declaration in ref-id's `main`, by
      its maintainer.
- [ ] Run `/vibe-ops:close-plan` — retrospective against the goals, the demotion check. The plan file itself is
      kept. Stays unchecked until the plan is actually closed; a track list that is otherwise complete but has
      this box open is not finished.

## Success criteria

- `certificate save` on a verified run writes one file, and `git status -uall` in the repository shows that file and no other.
- `certificate check`, in a fresh clone that has the commit and on a machine without the record, finds the form and the commit right
  and says that it could not check the test.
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

- Decision: no exception for `.explosive-sandbox/` in `verify`, and the digest of the test files is not published.
  Rationale: a committed declaration is a file of the commit, and an exception would be a place to hide a file. The hash of a known
  script would tell that it was used.
  Date / Author: 2026-12-25 / the coordinating session, revertible by the maintainer

- Decision: test files have one place of their own, and a folder of them comes before the trial.
  Rationale: the first design took any file the commit does not have for a test file. A review of 2026-12-25 showed, on ref-id, that
  such a file can be compiled into the tested library with the answer still `verified`, and that one written under `.git` was in no
  answer at all. The review advised against the folder, which had no user; ref-id's own review of what to keep public may give it one,
  and with a place of its own it costs little.
  Date / Author: 2026-12-25 / the coordinating session, revertible by the maintainer

- Decision: the trial's declaration is not published; the one that is comes from the released 0.3.0.
  Rationale: it names the version that made it, in a form the trial is there to correct.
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
