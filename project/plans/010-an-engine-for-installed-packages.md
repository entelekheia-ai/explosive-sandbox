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


# Plan-010: An engine for installed packages

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-25 |
| Author | Danilo Borges |
| Depends on | [Plan-006](./shipped/006-run-provenance.md) |
| Related | [Plan-009](./009-a-certificate-to-share.md), [ADR-0002](../adr/0002-the-commit-and-what-differs-from-it.md) |

---

## Summary

`verify` says whether the packages a project had installed are the published ones, and it knows npm's alone. This plan turns that
into an engine: one part that reads, compares and answers within bounds, the same for all, and a small adapter for each package
manager that says where its packages are and what vouches for them. npm and pnpm move into it first, with nothing changed for who
uses them. Rust's crates and Swift's packages come next, and Python's wheels are measured. The next one should cost an adapter and its tests, and no new answer.

## Goals

1. A new package manager is one module and one line in a list. It changes neither `compose`, `verify`, the journal's format nor the
   declaration.
2. No adapter can make a run `verified` by itself: it says what to compare and with what, and the engine compares.
3. Moving npm and pnpm into the engine changes no answer, online or offline. What the scale changes comes after, as a step of its own.
4. The packages of a Swift project are compared with the git commits its `Package.resolved` names, and the crates of a Rust project are compared with the archives its `Cargo.lock` names, with no network.
5. Every count says from which package manager, and what vouched, on one scale. A package that anything contradicts is never `verified`.

## Scope

### In scope

- The engine, with npm and pnpm on it, and the record and the answers by package manager.
- An adapter for cargo, for crates vendored in the project.
- An adapter for SwiftPM, whose packages are folders of a git commit and not archives.
- The whole scale. An adapter comes in with every step its package manager has something for, and none is left for later.
- A measurement of what an installed environment of Python leaves to compare. The adapter is [Plan-011](./011-the-packages-of-python.md).
- One battery of hostile cases that every adapter passes.

### Out of scope

- **Adapters loaded at run time,** from a file, a plugin or the tested project. The word `verified` would then rest on code nobody here
  read. An adapter is compiled in.
- **Go.** It pins a module by a hash of its own over a folder. The engine has a place for folders, and Go would be its next user.
- **Swift's binary targets and packages from a registry.** The first are archives named inside a dependency, and have no step.
- **Crates from git.** `cargo vendor` writes another `Cargo.toml` for one, and `Cargo.lock` does not say in which folder of the repository
  it is, so it is not the commit's folder. It has no step.
- **A `CARGO_HOME` in the project.** Cargo leaves a database and indexes beside the crates, which nothing vouches for.
- **What is in the image.** A compiler, or crates kept outside the project's folder, are not read by the sandbox.
- **Whether a package is safe.** This says that it is the one named.

## Design

### What is common and what is not

Today `src/packages.rs` finds npm's packages, reads their archives and compares; `src/signed.rs` proves the archives; `src/compose.rs`
and `src/verify.rs` name npm in their own rules and sentences. The work is done at two moments, and an adapter has a part in each. As a run
starts, the files are at hand and are compared with the archive. At `verify` there is only the record: a hash for each package, compared with
the hashes that the archive could give.

| | The engine | The adapter |
|---|---|---|
| Find | walks the stage once, with its bounds | which folders are packages or hold them, under which name and version |
| Lockfile | hashes it, and compares it with the commit's | which one governs a folder, and the hash it has for a package |
| Reference | opens, hashes and bounds; for a commit, reads git objects and hashes each again | an archive, by its hash, or a commit, by its name; and where a copy is kept |
| Unpack | reads a stream: size, count, depth and names bounded, nothing written | the kind of archive, the first folder that is dropped, the files the tool leaves out |
| Compare | every file by hash, none missing and none more | what the tool adds to a package, exactly as it writes it |
| Beside | takes what is recognised out of the files of the project, and counts it | what the tool writes around the packages: links, scripts, records |
| Vouch | gives the step, and stops at a contradiction | who signs, with which keys, and what may be asked of which address |

There are two kinds of reference, and the comparison is the same for both: the files a package should have, each with its hash.

- **An archive**, for npm, cargo and Python. It is read, and every file in it hashed.
- **A folder of a commit**, for Swift. The commit's name fixes its tree, and the tree is the hash the run already has for the folder. No file is
  read again.

An adapter is a Rust trait. It opens no file and no connection: it names what it needs, in the stage or in the user's cache, and the
engine gives it the text within bounds. All it returns comes from a project that may be hostile, so the engine checks each path, name
and hash again. A package belongs to the adapter of the outermost folder that holds it. npm and pnpm are one adapter, since they share the
layout, the registry and, in the code, the evidence of where a package came from.

Four things of npm have to fit and shape the trait: links to workspaces; the scripts of commands; `esbuild`, which puts a file of another
package in its own; and settings that raise a doubt. Four of cargo do too: a folder that is not `node_modules`, an archive by SHA-256,
one file added to each crate, and files left out. The adapters made up for the tests have those four, and one of them a commit for
reference, so that the trait is not npm's under another name.

### A scale of what vouches

Package managers differ in what they give to check a package by, so each package gets a step of one scale, the highest that was proved:

| Step | Means | npm, pnpm | cargo | Swift | Python |
|---|---|---|---|---|---|
| `signed` | the host published this under that name, by a signature | npm's keys | crates.io has none | git hosts have none | PyPI's signed statements, for the files that have one |
| `published` | the host says, now and over HTTPS, that this is what it has under that name | the same answer has the signature | the index of crates.io | the version's tag at the repository's address | PyPI's index |
| `git-commit` | this is what a repository has at the commit that the lockfile names | not what they install | not what `cargo vendor` writes | the commit's tree | not what they install |
| `locked` | a lockfile of the project's commit has this archive's hash for this package, at this folder | yes; pnpm when npm's cache has the archive | yes | it has no archive | yes |
| none | nothing vouches for it | | | | |

**A contradiction wins over every step.** A project's `.npmrc` can have sent npm to another archive, whose hash the lockfile then has. The
files match the lockfile, and npm signed something else. That is `differs`, and `locked` does not rescue it. The same holds for any step
that was asked and answered no. With the network off nobody asked, and the first line says that: `25 npm locked, their signatures not asked`. A version that a host has
withdrawn is still what it published, and the answer says that it was withdrawn.

**What may be asked.** Asking a host about a package tells it the package's name, which can be a private one. A host is asked only what the
package manager of this machine has asked it before, and that is read in its own cache, outside the project:

| | The evidence, in the user's cache |
|---|---|
| npm, pnpm | as today: the lockfile's address, or pnpm's record of the public registry |
| cargo | an entry for the crate in the index of `index.crates.io`; a mirror has an index of its own |
| Swift | the clone made from that very address |
| Python | the package among uv's answers from `pypi`; other indexes are kept apart |

A name with no such evidence is not asked, and the package keeps the step it has without the network. The cached answer itself gives no step:
a project's settings can have led the package manager through a proxy. So a host is asked again, by this program, with no
setting of the project, no credentials and no redirect to another host, as npm's registry is today. `verifyNetwork` governs all hosts, and every text
that names npm's registry names them all: the reference, the policy's description, and in Plan-007 what the app and the plugin tell the user.

**`locked` is proved as the run starts,** when the lockfile and the archive are both at hand. The record has, for each such package, which
lockfile it was, and the lockfile's own hash. `verify` then has one thing to compare: that hash with the one the commit asked for has at that
path. It works for another commit too, and a run with no commit has no locked package. A lockfile counts only for the packages it governs. For
cargo that is the `Cargo.lock` beside the vendored folder; one inside a package never counts, since most crates carry their own.

**The step and the lockfile are two facts.** A signed package that the commit's lockfile does not name is npm's and not what the commit asked
for. It has its step, and the answer counts it apart. `git-commit` and `locked` rest on the lockfile in the same way.

A run is `verified` when every package has a step and none is contradicted. The first line and the fields give the count of each step for
each package manager, so that nobody takes a locked package for a signed one: `verified, packages: 117 npm signed, 25 cargo locked`. One
with none leaves the run `unconfirmed`.

A package that was altered is `differs` also when the altered one is in the commit, as today for npm. A dependency changed and committed is what
a reader of the answer should see, and the reason says that the commit has it.

pnpm keeps files and not archives, so with the network off its packages have a step only where npm's cache has the archive.

### The record and the answers

`PackagesFound` in the journal, the reasons of `verify` and the members' `pkg:npm/…` have npm's shape. No release has written them, so
they change now and freely: counts and lists by package manager, under its name in a Package URL (`npm`, `cargo`, `pypi`), and reasons
that name no manager and give it in a field. A name that a reader does not know is shown as it is and never taken for a success. After 0.3.0
an adapter adds a key, and changes nothing that is there.

`crates/core/src/status.rs` takes the names of packages out of what the status shows, by the names of the lists at the top, and would take
the counts below a manager's name with them. It changes in the same track, as does the removal for `secure` in `state.rs`. Plan-007's design
of the certificate's screen reads `data.packages.intact`, and follows.

### Cargo

By default cargo keeps crates in the user's folder, outside the project, where the sandbox reads nothing. An offline run needs them
inside, by `cargo vendor`. Measured on 15 crates with cargo 1.96.1, against their `.crate`: it adds `.cargo-checksum.json`, leaves out
`.gitignore` and `.gitattributes` at any depth, and changes nothing else. A build left the folder as it was.

Each crate is compared with its `.crate`, from cargo's own cache on this machine, whose hash has to be that of `Cargo.lock`. The hashes in
`.cargo-checksum.json` are not believed: cargo itself builds a crate with a file more, or with that list emptied. So the file is
made anew from the archive and compared, or counts as a difference. A crate from a git address or a path has no archive here, and has no step.

Cargo has to be told to use the folder. In a file of the project that is a `.cargo/config.toml`, which is the commit's or one more unknown
file; given to cargo with `--config` it needs none.

Tried on ref-id: cargo's cached index has all of its 25 crates, each with the hash that `Cargo.lock` has.

### Swift

SwiftPM makes a clone of each dependency at the commit that `Package.resolved` names, in `.build/checkouts/`. Measured with Swift 6.4 on
three public packages: the tree of the folder on disk, without its own `.git`, is the tree of the commit, for all three. `.build/repositories/`
has the commit's object, which is hashed again and has to give the name that `Package.resolved` has, so nothing is asked of the network and
nothing in that folder is believed.

What is beside the packages is the harder part: the clones' own `.git`, the bare repositories, a state file and a link. Git and SwiftPM
read settings from some of them. Each is recognised exactly or stays an unknown file, and the track begins by measuring which of them an
offline build needs. The bare repositories are not among them: a build with the network not asked worked after they were deleted. The
commit's object can then come from SwiftPM's own cache on this machine. A library often does not commit its `Package.resolved`, and its packages then have no `git-commit`.

`published` is the version's tag at the repository's address. The answer is read from the list of references that a git host gives over HTTPS,
and no `git` runs. A package pinned to a branch or a commit has no version, and stops at `git-commit`.

### Python

A wheel is a zip with its hash in `uv.lock`, but an installed one is changed: scripts are made, some files are added and bytecode is
written, and uv keeps the unpacked files and not the wheel. An environment has files of its own before any package, among them a link to a
Python outside the project, and one made on a Mac does not run in a Linux container. So the measurement asks first who runs with an
environment in the project's folder, then what of it can be recognised, and where an archive would come from. Bytecode is code, and is never
let through by its name.

PyPI's signed statements are checked by certificates that live for minutes and a public log, not by a fixed key. The measurement also says what
checking one takes, in code and in dependencies, before the track begins to build.

**What was measured.** First uv 0.13.8, on flask, starlette, pydantic-settings, fastapi and the Python SDK of the Model Context Protocol. Then uv 0.14.0, pip 26.3, poetry 2.5.3 and pdm 2.30.0
on pydantic, poetry and pdm, in Linux containers with Python 3.14 and 3.15. Each wheel was first held against the SHA-256 in the lockfile.

| Installed by | Packages | Every file of the wheel, unchanged | Added |
|---|---|---|---|
| uv, `--target` | 145 | 145 | `INSTALLER`, `REQUESTED`, `.lock`, 62 commands |
| pip, `--target` | 145 | 145 | the same without `.lock`, and 5,081 `.pyc` |
| pip, `--target --no-compile` | 145 | 145 | no `.pyc` |
| poetry, `.venv` | 69 | 68 | `INSTALLER`; the odd one is pip, which came with the environment |
| pdm, `.venv` and `__pypackages__` | 88 | 88 | `INSTALLER`, and `REQUESTED` in 33 |
| uv, ten wheels chosen to break this | 10 | 9 | the tenth has a script that starts with `#!python`, and the installer writes the path of a Python there |

- **An environment, `.venv`,** has programs and links to a Python outside the project beside its packages, and one made on a Mac does not run in a Linux container. All five projects of the first
  measurement keep it out of the commit.
- **A plain folder,** made on a Mac for Linux with `uv pip install --target`, has no link and no Python in it, and a container with no network ran it with `PYTHONPATH`. It is for Python what `cargo vendor`
  is for Rust.
- **`RECORD`** is written anew by every installer, and pip's names commands where `--target` did not put them. pip's `.pyc`, made again by the same Python, have the same code, and 3% have other
  bytes.
- **Where a wheel comes from.** uv keeps no wheel: it has the files unpacked, and the hash that the wheel had, which is its own word. pip's cache has each wheel whole, 145 of 145 with the lockfile's hash,
  and poetry's has whole wheels too. pdm's is a database, which was not opened. With the network, `files.pythonhosted.org` has the wheel, and PyPI says its hash. uv's cache has a folder for each index, with the names that
  were asked.
- **Only a source archive** was there for 27 of 2,704 entries of eleven public `uv.lock` files, and for 4 of the 1,000 most used packages. Of 60 packages with both a wheel for every platform and a source archive, 58
  have every file outside `.dist-info` in both, the same.

What runs though it is no package's file, in a folder on `PYTHONPATH`:

| In the folder | Runs |
|---|---|
| `sitecustomize.py`, `usercustomize.py` | as Python starts |
| a module with the name of one of the standard library's, or a folder `six/` beside `six.py` | in its place |
| a `.pyc` in `__pycache__` with the time and size of the source | in the place of the source |
| a `.pyc` with no source beside it | yes |
| a `.pth` with an import | no; in a `.venv`, as Python starts |

**PyPI's signed statements.** 34 of 51 wheels have one. It says that a wheel with this name and hash came from a workflow of a repository. To check one takes the chain of a certificate that lives for ten minutes, on
another curve than the one this program has, the signature of a public log, and PyPI's word on which repository publishes the package. The roots change, some once a year. The library made for it brings 22
direct dependencies.

The recommendation was to build the adapter for the plain folder, with `published` and `locked`, and to leave `signed` for a decision of its own: it costs more than all the rest, and says only which
repository PyPI says a wheel is from. [Plan-011](./011-the-packages-of-python.md) is that adapter.

## Tracks

Tracks 1 and 2 come before Plan-009's Track 1, since all write in `src/compose.rs` and `src/verify.rs` and the release fixes the form.
Track 3 comes after Plan-009's Track 2 and before its trial on ref-id, whose Rust implementation has 25 crates. Tracks 4 and 5 hold up
nothing. Track 4 needs a bare repository to be read in `src/repo.rs`, which Plan-008's Tracks 2 to 4 change, so the two are not in work at once.
Plan-007's Track 3 mends a doubt in `src/packages.rs`, and Plan-008's Track 4 splits the type of a hash: both come after Track 2 and find
the code in its new place.

- [x] **Track 1 — The engine, with npm and pnpm.** Code moves, and fields get their names by package manager. At the end, the tests of npm
      and pnpm pass with their expectations changed in the names of fields alone; the same three real projects give the same answers and
      counts before and after, online and offline, in no more time; a test holds a package that npm's signature contradicts to
      `differs`, which none does today; the status shows the counts and no name; a second adapter, made up in the tests and shaped as
      cargo, is added in one module and one line; and the battery of hostile cases passes on both. A security review on the strongest
      model reads it before it merges. Dossier: 045 (closed dossier — `git show 1ed8a5f29417bf5f46f7f6b369f1b122ea249aca:project/tasks/045-the-engine-with-npm-and-pnpm.md`).
- [x] **Track 2 — The scale.** `locked`, for npm. At the end, a project whose lockfile is the commit's is `verified` with the network off,
      and its first line says that no signature was asked; the package of Track 1 that npm contradicts is still `differs`, and with the
      network off is never called signed; a lockfile that is not the commit's, one inside a package, one in another folder and an entry
      with no hash give no step; and a run with no commit has none locked. It writes ADR-0007, on the scale, which supersedes what
      ADR-0002 says of npm's signature, and corrects `docs/reference/verify.md`. A security review on the strongest model reads it
      before it merges. Dossier: 046 (closed dossier — `git show 1ed8a5f29417bf5f46f7f6b369f1b122ea249aca:project/tasks/046-the-scale-of-what-vouches.md`).
- [x] **Track 3 — Cargo.** At the end, a clean clone of a public Rust project with its crates vendored, and cargo told so with
      `--config`, is `verified` with the network off as `locked`, and with it as `published`; a crate that is not in cargo's index of crates.io is never
      asked about; one byte changed in a crate, a file more, a file less, another version under the same
      name, a changed `.cargo-checksum.json` and a `Cargo.lock` that is not the commit's are each told; and the battery passes. A security
      review on the strongest model reads it before it merges. Dossier: 047 (closed dossier — `git show 1ed8a5f29417bf5f46f7f6b369f1b122ea249aca:project/tasks/047-the-crates-of-cargo.md`).
- [x] **Track 4 — Swift.** First what an offline build needs in `.build`. At the end, a clean clone of a public Swift project with its packages
      resolved is `verified` with the network off as `git-commit`, and with it as `published`; no address that SwiftPM has not used is
      asked; a tag that now leads to another commit is `differs`; a file changed, added and removed in a package, another commit under the same version, a
      clone whose `.git` has a setting of its own and a `Package.resolved` that is not the commit's are each told; and the battery passes. A
      security review on the strongest model reads it before it merges. Dossier: 048 (closed dossier — `git show 1ed8a5f29417bf5f46f7f6b369f1b122ea249aca:project/tasks/048-the-packages-of-swift.md`).
- [x] **Track 5 — Python.** The measurement, on five public projects and three more, and a decision recorded here: the adapter is worth it, and has [Plan-011](./011-the-packages-of-python.md) of its own. Dossier: 049 (closed dossier — `git show 1ed8a5f29417bf5f46f7f6b369f1b122ea249aca:project/tasks/049-the-measurement-of-python.md`).
- [x] Run `/vibe-ops:close-plan` — retrospective against the goals, the demotion check. The plan file itself is
      kept. Stays unchecked until the plan is actually closed; a track list that is otherwise complete but has
      this box open is not finished.

## Success criteria

- `git log --stat` of Tracks 3 and 4 shows a new module, its tests, a line in the list and documents, and no change of `src/compose.rs`,
  `src/verify.rs` or `crates/core/src/state.rs`.
- `docs/reference/verify.md` has one section for each package manager and one table of what vouches.
- `cargo test --workspace` and `cargo test --features integration` pass, and `./scripts/check.sh; echo $?` prints `0`.

---

<!-- ===== LIVING SECTIONS — maintained during the work, not written at the end ===== -->

## Decision Log

- Decision: the check of dependencies is an engine with adapters. npm and pnpm, cargo, Swift and Python are the first.
  Rationale: the maintainer's ruling: others should be easy to add.
  Date / Author: 2026-12-25 / Danilo Borges

- Decision: each package has a step of a scale that says what vouches for it, and any step leaves a run `verified`, unless something contradicts the package.
  Rationale: the maintainer's ruling, asked whether a lockfile's hash is enough: some package managers sign, so that the package can be
  told to be the host's, others come from a commit in git, and the answer should say which.
  Date / Author: 2026-12-26 / Danilo Borges

- Decision: adapters are compiled in, and compare nothing themselves.
  Rationale: an adapter reads what a hostile project wrote. If it gave the answer, each new one could open a way to be `verified`, and
  each would need its own bounds.
  Date / Author: 2026-12-25 / the coordinating session, revertible by the maintainer

- Decision: Swift is one of the first adapters, and the engine has two kinds of reference, an archive and a folder of a commit.
  Rationale: the maintainer's ruling. The coordinating session had left Swift out without trying it; a trial of 2026-12-26 found the folders of
  three packages equal to their commits.
  Date / Author: 2026-12-26 / Danilo Borges

- Decision: an adapter comes in whole, with every step its package manager has something for, `published` among them.
  Rationale: the maintainer's ruling. What cargo already asks crates.io as it installs, the sandbox may ask too. The names a host was asked
  before are in the package manager's own cache, which tells a public name from a private one, a mirror's included.
  Date / Author: 2026-12-26 / Danilo Borges

- Decision: crates from git have no step.
  Rationale: a review of 2026-12-26, which tried them: `cargo vendor` writes another `Cargo.toml` for one.
  Date / Author: 2026-12-26 / the coordinating session, revertible by the maintainer

- Decision: a contradiction makes a run `differs` whatever else vouches, and `locked` is proved as the run starts.
  Rationale: the same review: by "the highest step that was proved", a package that npm's signature denies would have been `verified` by the
  lockfile that names it. And `verify` has neither the lockfile nor the hash it would need.
  Date / Author: 2026-12-26 / the coordinating session, revertible by the maintainer

- Decision: the engine comes before the certificate, and cargo before the trial on ref-id.
  Rationale: the maintainer leaned to doing it first. The form of the record has not been released, and changing it later would leave two
  forms to read.
  Date / Author: 2026-12-25 / the coordinating session, revertible by the maintainer

- Decision: implementation goes to subagents by track, behind the repository's gate; the trait, the scale and the triage of
  reviews stay with the session that runs the plan.
  Rationale: they are the promises every later adapter rests on.
  Date / Author: 2026-12-25 / the coordinating session, revertible by the maintainer

- Decision: what is kept of a comparison and what the status shows have the count of packages by package manager and by step, with those that are
  contradicted and those with no step counted apart.
  Rationale: Plan-009's certificate reads it from there, and does not change the form again.
  Date / Author: 2026-12-26 / the coordinating session, revertible by the maintainer

- Decision: ADR-0007 changes the header of ADR-0002 alone, which it supersedes in part.
  Rationale: an accepted record keeps its text.
  Date / Author: 2026-12-26 / the coordinating session, revertible by the maintainer

- Decision: a host that has no word on a package, or a signature this program cannot judge, leaves it without a step, and the run `unconfirmed`. `differs` is for a
  host that signed something else.
  Rationale: a missing word says that nobody vouches for the package, not that it is another one. The lockfile does not rescue it either, since the host
  was asked.
  Date / Author: 2026-12-26 / the session that runs the plan, revertible by the maintainer

- Decision: among the kept answers about a run's own commit, one that `differs` stands before a later one that is `verified`.
  Rationale: with `locked` a comparison with the network off can be `verified` where one that asked had found a contradiction.
  Date / Author: 2026-12-26 / the session that runs the plan, revertible by the maintainer

- Decision: `locked` says that a lockfile of the commit which governs the folder has this archive's hash for this package. It does not say that an installation would
  give the same today, and it is decided from lockfiles alone.
  Rationale: two reviews found ever more ways by which npm and pnpm pass over a lockfile that is there: settings, hooks, manifests, versions. To follow them is to be the package
  manager, and who writes the commit gains nothing by them. What is left is a stale lockfile of the commit, by which another archive can stand in the folder it
  names; ADR-0007 states it.
  Date / Author: 2026-12-26 / the session that runs the plan, revertible by the maintainer

- Decision: a `.npmrc` that a mask took out of a run, or that cannot be read, keeps npm from being asked about the project's packages.
  Rationale: it could name a private registry, and asking tells the names. Who masks it to keep a token gets `locked` in the place of `signed`.
  Date / Author: 2026-12-26 / the session that runs the plan, revertible by the maintainer

- Decision: that an adapter changes neither `src/compose.rs` nor `src/verify.rs` holds from the commit that gives the engine its step `published`. That commit comes before
  cargo's adapter and is apart from it.
  Rationale: the step is of every host that does not sign, and names no package manager. Track 2 brought the four names, and left the engine with no way to prove this one, since npm has
  no use for it. Swift and Python find it made.
  Date / Author: 2026-12-26 / the session that runs the plan and the coordinating session, revertible by the maintainer

- Decision: `locked` stays as it is built: a lockfile of the commit has this archive's hash for this package in this folder, and not that an installation would give the same today.
  Rationale: the maintainer's ruling, asked with the case of an old lockfile left in the commit, which still names its packages for its own folder. The other way was no step by a
  lockfile, and `unconfirmed` with the network off for each project with packages.
  Date / Author: 2026-12-26 / Danilo Borges

- Decision: a project whose `.npmrc` sets another registry can be `verified` with the network on, by the commit's lockfile, and the first line says that the registry was not asked and why.
  Rationale: the maintainer's ruling. The names can be private, so npm is not asked, and projects behind a mirror keep their answer. A signature in npm's cache that is against a package still makes the
  run `differs`. The other way was `unconfirmed`.
  Date / Author: 2026-12-26 / Danilo Borges

- Decision: Python's adapter leaves this plan for [Plan-011](./011-the-packages-of-python.md), and comes after the release that has Swift.
  Rationale: the maintainer's ruling, on the measurement. A plain folder made by `--target` can be compared, an environment cannot, and the reader of zip archives and four forms of lockfile are work of their own.
  Date / Author: 2026-12-27 / Danilo Borges

## Outcomes & Retrospective

An engine compares the installed packages of a project, and npm, pnpm, cargo and SwiftPM are adapters of it. Python's was measured and has a plan of its own. It is all part of 0.3.0, which
is not released yet.

Against the goals:

1. **A new package manager is one module and one line.** Met by cargo. Not met as written by Swift: its adapter came with changes of `src/verify.rs`, and a mend of `src/compose.rs`. They are in the
   words of the answer, which spoke of "the registry", where each package of Swift has a host of its own, and in what is said of the folders that a build does not need, which cargo has none of.
   The journal's entry gained one field, the count of files left out, and the declaration did not change. The goal was tried on the package manager that is most like npm, and the next adapter, Python's, brings a package that is no folder:
   Plan-011 plans for the engine to change.
2. **No adapter makes a run `verified` by itself.** Met. One battery of hostile cases runs on every adapter, and each was read by a security review before it was merged.
3. **Moving npm and pnpm changes no answer.** Met: three real projects gave the same answers and counts before and after.
4. **Swift's packages against their commits, and crates against their archives, with no network.** Met. ref-id, with 25 crates, is `verified` as `locked` offline and as `published` with the
   network, and so are two public Swift projects, of 1 and 25 packages, as `git-commit` and `published`. It takes what the package manager keeps on the machine: without the archives in cargo's cache, or
   SwiftPM's repositories, nothing vouches with the network off.
5. **One scale.** Met, in [ADR-0007](../adr/0007-one-scale-of-what-vouches-for-a-package.md).

**The success criteria.** The first is met for cargo and not for Swift, as goal 1 says. `docs/reference/verify.md` has a section for npm and pnpm, one for cargo and one for Swift, and one table of what
vouches. The suites had no failure on the last code of this plan, and `./scripts/check.sh` prints `0`.

**What was cut.** Python's adapter, by the maintainer's decision of 2026-12-27, to Plan-011.

**Known limits.** They leave a run with a lower answer, never a better one, unless it is said here.

- A project with `esbuild` is `unconfirmed` with the network off: its install puts the program of another package in its own folder. A narrow mend is possible, since the lockfile names both.
- An altered package in a folder that the record holds as one member is told by the counts alone, as `docs/reference/verify.md` says.
- An outer lockfile that has an inner folder only as a link does not keep the inner lockfile from naming its packages. npm writes both entries, and the hash is still one of the commit's.
- A Swift project too large for the look at what a build does not need keeps all of it in the copy, and is `unconfirmed`. One with a `Package.resolved` past its bound has no list of packages.

<!-- ===== END LIVING SECTIONS ===== -->

---

## Related

- [Plan-006](./shipped/006-run-provenance.md) — the comparison and the signatures of npm, as they are.
- [Plan-009](./009-a-certificate-to-share.md) — the declaration, which counts packages by manager.
