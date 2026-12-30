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
| Status | In Progress |
| Created | 2026-12-25 |
| Author | Danilo Borges |
| Depends on | [Plan-006](./shipped/006-run-provenance.md), [Plan-010](./010-an-engine-for-installed-packages.md) Tracks 1 and 2 |
| Related | [Plan-007](./007-the-app-is-the-package.md), [ADR-0002](../adr/0002-the-commit-and-what-differs-from-it.md) |

---

## Summary

A project can show that it was tested in the sandbox. A run asked for with a certificate leaves, when it passes, a short
declaration in the tested repository, in `.explosive-sandbox/journal/`: which commit was tested, when, under what isolation, and how it ended. How it was
tested stays out: no command, no image, no output, no test script. The full record stays on the user's machine, and the
declaration has its hash, so that the user can show the record later to someone they choose. For this the record first has to
tell the project under test from the files that test it, which today it mixes.

## Goals

1. One parameter of a run, the same over MCP and on the command line, leaves the declaration in the repository when the run
   passes. What runs in the sandbox never writes there.
2. The declaration says nothing that would help repeat the test: no command, image, output, path or name of a test file.
3. A run with test files beside an unchanged project is `verified`, and its answer says that they were there.
4. The full record behind a declaration, with the test files, outlives the journal's rotation, on the user's machine only.
5. ref-id, a public repository with four implementations of one format, has a declaration for its round of hostile input,
   and what that showed is in this plan before the format is released.

## Scope

### In scope

- Test files in a place of their own, told apart in the record and in the answer of `verify`.
- The `certificate` parameter of a run, `certificate save` for a run already made, `certificate check`, the public form, and the
  private copy.
- `verify` of a run already made, over MCP.
- A first real use, on ref-id.

### Out of scope

- **A folder of test files.** `files` holds texts in a JSON, which suits a few scripts. A test with many, in no public repository,
  would need a folder of the host cloned into the same place as the test files. Nobody has one yet, and the place and the kind of
  member are ready for it.
- **A signature of our own.** Who declares is known by the signed commit that adds the file. A key of the sandbox would prove
  that a certain program wrote it, and the user holds that program.
- **Proof for a stranger that the test ran.** Nothing here gives it; see "What it proves".
- **The app.** Its certificate screen is Plan-007's Track 6.
- **A configuration file in the tested repository.** The project under test may be hostile, and would then decide what is written on
  the host. When to ask, and with which sentence, is a line of the script that asks for the run.
- **A gate that asks for a declaration,** in a commit hook or in CI. It reads the file and needs nothing from here. It waits for what
  the trial shows of the form.
- **A check of the dependencies of Rust and Python.** It is [Plan-010](./010-an-engine-for-installed-packages.md)'s. The declaration
  counts packages by their package manager, and says "packages" of those it counts and never "dependencies".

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

### Asking for it

MCP is the main way agents use the sandbox, so what a run can be asked is asked the same way there and on the command line:

| | |
|---|---|
| MCP | `sandbox_run` with `"certificate": {"about": "Hostile input against the four implementations", "reading": "No input…"}` |
| Command line | `run --spec <file> --certificate "Hostile input against the four implementations" --reading "No input…"` |

A run already made has the same, by its name: `certificate save --run <run> --repo <dir> --about "<sentence>" --reading "<sentences>"`, and a tool of that name
over MCP. Everything below holds for both. The app saves one too, by the same command, and `--to` puts it in another folder than the repository.

It asks for `verify` too, against the run's own commit, or takes the answer that is kept. The declaration is written only when both hold: the command ended with 0,
and the files are `verified`. On the command line nobody has to be there to confirm. One that a model asks
for is saved on a person's yes, over its two texts and its folder, and with nobody to answer none is. A failure is never published by mistake, before its fix. In
any other case nothing is written, and the answer says which of the two failed. `run` exits with 0 whatever the verdict, so with
`--certificate` it has an exit code of its own when there is no declaration, and a script can stop. Over MCP the answer has
`certificate`, with the file's path or the reason there is none.

`verify` of a run already made is on the command line alone today. It becomes a tool too, under the policy's `verifyNetwork` as
`run --verify` is.

It is refused before the run with `secure`, which keeps no record, and for a project that is in no commit.

Under a policy that keeps `verify` offline, npm packages can be left without proof, and there is then no declaration. The reason
names the policy's key.

### The declaration

It is one JSON file, `.explosive-sandbox/journal/<date>-<commit, 12 digits>-<digest, 8 digits>.json`, at the root of the
repository:

```json
{
  "commit": "2d00fbf…",
  "testedAt": "2026-12-25",
  "about": "Hostile input against the four implementations",
  "reading": "No input of the round made a parser crash or hang. It says nothing of memory errors that do not crash.",
  "packages": { "npm": { "signed": 117 }, "cargo": { "locked": 25 } },
  "excepted": 1,
  "enforced": { "memory": "hard", "network": "blocked", "filesystem": "clone", "pids": "hard", "disk": "soft", "tree": "contained" },
  "by": "ref:url:entelekheia.ai/p/explosive-sandbox@0.3.0",
  "record": "sha256:…"
}
```

What is the same in every declaration is not in it, and the page of the folder says it once: that a pass is exit code 0 on that commit, with whose files the project's
were compared. The reference adds that a command which prints failures and ends with 0 passes for one that passed.

- `about` is a sentence of who asks: what the test is. It has a bound and no control characters.
- `reading` is of who asks too: what was concluded from this run. It is required, and bound as `about` is, with more room. With `certificate save` it is
  written after the result was read; as a parameter of a run it goes with the request, and is published only if the run passes. It is never
  taken from what the program printed, which can be hostile.
- `projectFolder` is there only when the project is a folder inside the repository, as a package of a monorepo, and says which. `about`, `reading` and
  it are the only free texts, and the reference warns not to describe in them the method, nor a flaw that is not fixed.
- `packages` has how many packages each step of Plan-010's scale vouches for, by package manager. `excepted` is how many files were let through with
  nothing to vouch for them, `testFiles` how many test files there were, and `outsideLockfile` how many of the packages no lockfile of the commit names. Each is there only when there is something to count, and none has a path.
- `by` is the version that wrote it, and the form follows from it: `check` says that it does not know the form of a version later than its own.
- `enforced` is the verdict's, whole. On `macos-native` it says `best-effort` for the file system, and a reader has to see it.

It is written on the host, after the run let go of its place, in a folder that may hold a hostile project. The folders are opened
without following a link, the file is created new and never replaced, and nothing else in the repository is read but the objects
`verify` already reads. `AGENTS.md` says that the original project is never writable. That stays true of what runs, and the line
gains this one exception: two new files that whoever asked for the run asked for, the declaration and the page below.

The first declaration comes with `.explosive-sandbox/README.md`, written by the same rules, when the folder has none in any letter case. One that is there is
never replaced nor added to, since it can be the project's. It says in short what the files of `journal/` are, what each tells, how a reader checks one,
and that a pass is exit code 0 and a statement of who ran the test, and has the address of the reference at the tag of the version. What a declaration does not show, and what each step means, is in the reference. It names no run.

Whoever may ask for a run may ask for this, and what an agent asks for is saved on a person's yes. What it can write is one small file of a fixed form, and once a page that is always the same, in a project that
the policy already allows. It shows in `git status`, and publishing it is a commit of the user's.

The next run needs no exception for the folder. Once the declaration is committed, it is a file of the commit as any other.
Until then it is a new file, and a run made then is `unconfirmed`, so each declaration is committed before the next run.

### The full record

`certificates/<digest>/` in the data directory holds the journal's line, the answer of `verify`, the spec with its test files, what
the policy filled in (limits, network, masks), the image's name and digest, and a random number of 128 bits. Of the environment it
has the names and not the values, which can be secrets. `record` in the declaration is the SHA-256 of them all in a fixed order,
each with its length. The random number is there because a command is short: without it, whoever suspects one could confirm it by
the hash.

As a run ends, all of that is at hand. For a run already made the journal has the line alone, so the entry gains the image's name and
digest, what the policy filled in, and a hash of the spec. `save` takes the spec with `--spec`, and refuses it when the hash is
another. Without it the declaration is written all the same, and the record says that it holds no spec and no text of a test file.

The record is written before the declaration, only for a run that gets one, and is not rotated. The declaration is a part of what the hash covers. Past 1 GiB in
`certificates/` there is no new declaration, and nothing is saved where `secure` is on. So the reference page no longer says
that deleting `journal/` erases what is stored.

`certificate check <file> --repo <dir>`, and a tool that does the same over MCP, says whether the declaration is well formed, whether
the repository has its commit, and, on the machine that has the record, whether the record is still the one it names. Everything in
the file can be someone else's: it is read with a bound and without following a link, the digest that names a folder must be 64
hexadecimal digits, and text is printed with its control characters escaped. A file that is not to the last byte as it was
written is never good, since a field can be hidden by a name twice or by layout alone. Without the record, the answer is that nothing of the
test could be checked, never that the declaration is good. Over MCP the repository, and the project of the run, have to be admitted by the policy.

### What it proves

| Who reads it | Can check | Has to believe |
|---|---|---|
| anyone | the commit exists; who added the file, if that commit is signed | that the test ran, and how it ended |
| someone the user shows the record to | that the record is the one declared then, and what was run | that the record is of a real run |
| who repeats the test from the record | the outcome, by their own run | that the image and the machine are equivalent: an image built on one machine cannot be fetched by its digest |

The page beside the declarations calls each a statement of who ran the test. The README and the reference say that nothing signs them, and never "proof" or "certified
by".

### ref-id as the first use

ref-id keeps its hostile-input batteries in its public repository, in `.agents/skills/verify-hostile-input/`, and the
script that calls them in order goes there too: its maintainer decided that the tests of a project belong in its repository, and
that this product keeps nobody's. So they are part of the tested commit, and the run has no test file. The round is made before the
code is pushed: the commit is a local one, which `verify` reads as any other, and what the run printed stays out of git. A round
that finds something publishes nothing until the fix. What the reading of that repository and a few runs of it showed:

- **The commit.** All four implementations build on Linux since ref-id's pull request 71. The round is wanted before its pull
  request 69 is merged, so it tests a commit of that branch, which has to reach `main` as it is, by a merge commit: squashed, the
  declaration would name a commit that nobody has.
- **The outcome.** The four batteries that look for crashes print what they find and exit with 0. The script has to turn a finding
  into a failure, and a planted finding has to make the run fail before the real round counts.
- **The start.** A fresh clone after `npm ci`, with nothing built on the host. `build.sh` calls `npm ci` again, which without a network
  fails after two minutes with `node_modules` emptied, so the script does not use it.
- **The image.** The tools of the four languages and the dependencies of Rust, Swift and Python, for no network. ref-id's side makes
  it and keeps its recipe. Scratch space goes inside the project's clone: the root is read-only, and `/tmp` is memory of the run.
- **The policy.** The user adds the image and the folder, and higher ceilings: the defaults allow 2048 MiB, 300 s and only
  `alpine`.
- **What it does not cover.** The compilers come in the image and are compared with nothing. The 25 crates that its Rust
  implementation is built with are vendored in the project's folder and compared, by Plan-010's Track 3. Its Swift and Python implementations have no dependency at run time.
- **The address.** `security-insights.yml` has a self assessment that says every change of input handling is tested before it merges.
  One declaration does not show that, so it is added beside the address there today, and does not replace it.

The round was made once, on 2026-12-28, with a build of 0.3.0 before its release. Its declaration goes into ref-id's repository after
the tag of 0.3.0, since the page beside it has the address of the reference at that tag.

## Tracks

The order is 1, 2, 3, 4. Plan-010's Tracks 1 and 2 come before Track 1, and its Track 3, on cargo, between Tracks 2 and 3. Track 1 writes in `src/stage.rs`, `src/compose.rs` and `src/verify.rs`, and is in before Plan-007's
Track 3 and Plan-008's Track 4, which write there too. The release of 0.3.0 waits for Track 3.

- [x] **Track 1 — Tested and tester.** (050 (closed dossier — `git show 1ed8a5f29417bf5f46f7f6b369f1b122ea249aca:project/tasks/050-tested-and-tester.md`)) The place, the refusals, the kind of member, and the count in every form of the answer. At the
      end, a run of an unchanged project with one test file is `verified` and says so in its first line, in the kept answer and in the
      status; a file under `Sources/` or at a new `build.rs` leaves it `unconfirmed`; one under `.git` or `.GIT` is refused, as is a
      run with test files on a project that has the folder; and an untracked file of the project is never covered by a test file beside
      it. It writes ADR-0005 and corrects `README.md` and `docs/reference/verify.md`. A security review on the strongest model reads it
      before it merges.
- [x] **Track 2 — The declaration.** (051 (closed dossier — `git show 1ed8a5f29417bf5f46f7f6b369f1b122ea249aca:project/tasks/051-the-form-of-the-declaration.md`), 052 (closed dossier — `git show 1ed8a5f29417bf5f46f7f6b369f1b122ea249aca:project/tasks/052-the-record-and-the-writing.md`), 053 (closed dossier — `git show 1ed8a5f29417bf5f46f7f6b369f1b122ea249aca:project/tasks/053-asking-for-a-declaration.md`)) The parameter on both entrances, `certificate save`, the public form, the private record, `certificate check`, the
      reference page, and `verify` as a tool. At the end, one run over MCP leaves the declaration, and the same on the command line; a command that fails, files
      that differ and packages without proof leave none, and say why; a run made before
      gets one by its name, and is refused with a spec that is not its own; a declaration of a run made to have a distinct text in the command,
      the output, the image, the environment, each path and each test file has none of them; a `.explosive-sandbox` or a `journal` in it
      that is a link, a file or a pipe is refused; the record outlives the journal and one changed byte of it fails `check`; and a forged
      declaration is never answered as good; the first declaration makes the folder's `README.md`, the second leaves it alone, and one of the project's stays as it is; and no field has to be the same in the declarations of two runs. It writes ADR-0006, on the public form and what it does not prove, and corrects `AGENTS.md`
      and `docs/reference/journal.md`. A security review on the strongest model reads it before it merges.
- [x] **Track 3 — The trial on ref-id.** The image, a local build of this version, a planted finding that makes the round fail, the
      round, and its declaration. At the end, the form was corrected by what the use showed, and its text was read by the
      maintainer as a stranger would. Made on 2026-12-28, by ref-id's side: one round, clean and `verified`, whose declaration the
      maintainer saved from the app. Whether a finding was planted before it is not recorded here: ref-id's own instructions for the round
      ask for it.
- [x] ~~**Track 4 — The published declaration.** After 0.3.0 is released, the round again and the declaration in ref-id's `main`, by
      its maintainer.~~ Cut by the maintainer: there is one round, that of Track 3, and it is not made again with the released version.
      What is left is ref-id's to do: its declaration goes into that repository after the tag.
- [x] Run `/vibe-ops:close-plan` — retrospective against the goals, the demotion check. The plan file itself is
      kept. Stays unchecked until the plan is actually closed; a track list that is otherwise complete but has
      this box open is not finished.

## Success criteria

- The first run with a certificate that passes writes the declaration and the folder's `README.md`, a later one the declaration alone, and
  `git status -uall` in the repository shows those and no other.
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
  made. The declarations go in a folder of their own there, `journal/`.
  Date / Author: 2026-12-25 / Danilo Borges

- Decision: the record tells the tested project from the files that test it.
  Rationale: the maintainer asked whether it did. It does not, and every run with a script in `files` is `unconfirmed` for it.
  Date / Author: 2026-12-25 / Danilo Borges

- Decision: 0.3.0 is released after the test on ref-id.
  Rationale: once released, the form of the declaration and of the members has to go on being read.
  Date / Author: 2026-12-25 / Danilo Borges

- Decision: a certificate is a parameter of a run, over MCP as on the command line, and with nobody to confirm it is written only
  when the run passed and its files are the commit's.
  Rationale: the maintainer's ruling: MCP is the main interface for agents, and what the sandbox can be asked is to be visible there.
  The first design kept it from MCP and had a command to give after the run.
  Date / Author: 2026-12-25 / Danilo Borges

- Decision: no configuration file in the tested repository.
  Rationale: it would let the project under test decide what is written on the host; the maintainer leaned to tooling too.
  Date / Author: 2026-12-25 / the coordinating session, revertible by the maintainer

- Decision: `certificate save` stays, for a run already made, beside the parameter.
  Rationale: the coordinating session had taken it out as no longer needed, which the maintainer had not asked for: the remark was
  about the folder.
  Date / Author: 2026-12-25 / Danilo Borges

- Decision: the check of Rust's and Python's dependencies is to be done, in Plan-010, and starts before this plan.
  Rationale: the maintainer wants it, perhaps before this plan, and as an engine to which others can be added. ref-id has 25 crates and no dependency of Swift or of Python at run
  time.
  Date / Author: 2026-12-25 / Danilo Borges

- Decision: no exception for `.explosive-sandbox/` in `verify`, and the digest of the test files is not published.
  Rationale: a committed declaration is a file of the commit, and an exception would be a place to hide a file. The hash of a known
  script would tell that it was used.
  Date / Author: 2026-12-25 / the coordinating session, revertible by the maintainer

- Decision: test files have one place of their own.
  Rationale: the first design took any file the commit does not have for a test file. A review of 2026-12-25 showed, on ref-id, that
  such a file can be compiled into the tested library with the answer still `verified`, and that one written under `.git` was in no
  answer at all.
  Date / Author: 2026-12-25 / the coordinating session, revertible by the maintainer

- Decision: a folder of test files is out of this plan.
  Rationale: ref-id's maintainer decided that its batteries stay public, in the repository, so nobody needs it yet.
  Date / Author: 2026-12-25 / the coordinating session, revertible by the maintainer

- Decision: the trial's declaration is not published; the one that is comes from the released 0.3.0.
  Rationale: it names the version that made it, in a form the trial is there to correct.
  Date / Author: 2026-12-25 / the coordinating session, revertible by the maintainer

- Decision: implementation goes to subagents by track, behind the repository's gate; the public form, what the declaration claims
  and the security reviews' triage stay with the session that runs the plan.
  Rationale: the form is a promise to readers outside, and a plausible wrong sentence in it is the failure to avoid.
  Date / Author: 2026-12-25 / the coordinating session, revertible by the maintainer

- Decision: `reading` is written by who writes the test, as `about` is, and is no fixed text of the product.
  Rationale: the maintainer's ruling: `about` is what is tested and `reading` what was concluded from the run, which changes from a test of hostile input to one of
  memory exploits. The first design had one text for all.
  Date / Author: 2026-12-26 / Danilo Borges

- Decision: `reading` is required and never comes from the program's output.
  Rationale: the code under test can be hostile.
  Date / Author: 2026-12-26 / the coordinating session, revertible by the maintainer

- Decision: the declaration has no fixed notice; what it does not prove is said in a page of its folder.
  Rationale: the maintainer's ruling: it need not be in the JSON, and can live in a README or an AGENTS.md there.
  Date / Author: 2026-12-26 / Danilo Borges

- Decision: that page is a `README.md` and no `AGENTS.md`, and is made once and never changed.
  Rationale: a file of instructions made by us would enter the context of the project's agents by itself. An existing page can be the project's.
  Date / Author: 2026-12-26 / the coordinating session, revertible by the maintainer

- Decision: nothing that is the same in every declaration is in the JSON.
  Rationale: the maintainer's ruling: it makes no sense to repeat fixed data there.
  Date / Author: 2026-12-26 / Danilo Borges

- Decision: by that rule `$schema`, `formatVersion`, `ended` and the result of `verify` are out, and `testFiles`, `excepted` and `projectFolder` are there only
  when they say something. A declaration of a run that failed, if there ever is one, brings the field of the result with it.
  Rationale: only a run that ended with 0 on `verified` files has a declaration, and the version in `by` tells the form.
  Date / Author: 2026-12-26 / the coordinating session, revertible by the maintainer

- Decision: the page opens by what a declaration shows and how to check it, and what it does not show is in the reference.
  Rationale: the maintainer read the first text and found that it justified itself by the negative and took all relevance from the project. The new one is as they approved it, with four sentences set right against the
  code.
  Date / Author: 2026-12-27 / Danilo Borges

- Decision: a certificate that a model asks for is saved on a person's yes, over its two texts and its folder. With nobody to answer none is saved, and the
  run goes on without one. It takes the place of the decision of 2026-12-25 that nobody has to confirm, which stays for the command line.
  Rationale: the maintainer's ruling, after the first real use. The two texts are public and a model wrote them.
  Date / Author: 2026-12-28 / Danilo Borges

- Decision: `by` names the program as `ref:url:entelekheia.ai/p/explosive-sandbox@<version>`. The older form is still read.
  Rationale: the maintainer's ruling.
  Date / Author: 2026-12-28 / Danilo Borges

- Decision: there is one round on ref-id, and its declaration is the one that is published, after the tag. It takes the place of the decision of 2026-12-25 that the
  trial's is not published, and cuts Track 4.
  Rationale: the maintainer's ruling. The declaration that was saved already has the form and the identifier of 0.3.0.
  Date / Author: 2026-12-28 / Danilo Borges

## Outcomes & Retrospective

A run that passed can leave a short public file in the repository it tested, and the full record stays on the user's machine. The command line, the tools of a
model and the app all write it by the same command. It is part of 0.3.0, which is not released yet.

Against the goals:

1. **One parameter, the same over MCP and on the command line.** Met, with one difference that the goal did not foresee: what a model asks for waits for a person's yes.
2. **Nothing that helps to repeat the test.** Met. A test gives a run a distinct text in each place that must not be told, and finds none of them in the declaration. `about` and
   `reading` are free texts, and nobody checks them.
3. **Test files beside an unchanged project.** Met: the run is `verified` and its first line says that they were there.
4. **The full record outlives the journal's rotation.** Met. Past 1 GiB of records there is no new declaration.
5. **ref-id has a declaration before the format is released.** Met on 2026-12-28, by one round. What the use showed went into 0.3.0: the person's yes, the identifier in `by`, and the
   page beside the declarations in the maintainer's words. The declaration is not public yet: ref-id puts it in its repository after the tag.

**The success criteria.** All met. The integration tests hold the first, over `git status -uall`. For the second, the real declaration of ref-id was read on 2026-12-29 in a
fresh clone, with a data directory that has no record: the form and the commit are right, the test "could not be checked", and the command exits with 3. The suites had no failure on the last
code of this plan, and `./scripts/check.sh` prints `0`.

**What was predicted wrong.** The plan wanted two rounds, the second with the released version, since the first use would correct the form. It did, and the declaration that was saved already has the corrected form, so one is
enough. And it held that nobody had to confirm: the first real use showed that the person wants to read a public text before it is saved.

**Known limits.** Two keys of `files` that the disk takes for one name are one file, the second over the first. A program that is killed as it writes can leave a folder `.new-…` in
`certificates/`, which nothing removes, or a cut declaration, which `certificate check` calls none. What the data directory passes on by an access list applies to the records too.


<!-- ===== END LIVING SECTIONS ===== -->

---

## Related

- [Plan-006](./shipped/006-run-provenance.md) — the record and `verify`.
- [Plan-007](./007-the-app-is-the-package.md) — the certificate's screen in the app.
- [Plan-008](./008-the-git-formats-of-3-0.md) — a commit's name of 64 digits, which `commit` in the declaration then holds.
