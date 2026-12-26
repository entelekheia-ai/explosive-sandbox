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

# Plan-010: An engine for installed packages

| Field | Value |
|---|---|
| Status | Backlog |
| Created | 2026-12-25 |
| Author | Danilo Borges |
| Depends on | [Plan-006](./shipped/006-run-provenance.md) |
| Related | [Plan-009](./009-a-certificate-to-share.md), [ADR-0002](../adr/0002-the-commit-and-what-differs-from-it.md) |

---

## Summary

`verify` says whether the packages a project had installed are the published ones, and it knows npm's alone. This plan turns that
into an engine: one part that reads, compares and answers within bounds, the same for all, and a small adapter for each package
manager that says where its packages are and what vouches for them. npm and pnpm move into it first, with nothing changed for who
uses them. Rust's crates come next, then Python's wheels. The next one should cost an adapter and its tests, and no new answer.

## Goals

1. A new package manager is one module and one line in a list. It changes neither `compose`, `verify`, the journal's format nor the
   declaration.
2. No adapter can make a run `verified` by itself: it says what to compare and with what, and the engine compares.
3. The answers for npm and pnpm are those of before, proved by the tests they have today.
4. The crates of a Rust project are compared with the archives its `Cargo.lock` names, with no network.
5. Every count says from which package manager, and what vouched, on one scale: the host's signature, the host's word, a commit of a git
   repository, or the project's own lockfile.

## Scope

### In scope

- The engine, with npm and pnpm on it, and the record and the answers by package manager.
- An adapter for cargo.
- An adapter for Python, as far as a measurement shows that it can be done.
- One battery of hostile cases that every adapter passes.

### Out of scope

- **Adapters loaded at run time,** from a file, a plugin or the tested project. The word `verified` would then rest on code nobody here
  read. An adapter is compiled in.
- **SwiftPM and Go.** They pin a dependency by commit or by a hash of their own over a folder, and not by an archive. The engine leaves
  room for that kind of reference, and does not build it before there is a case.
- **What is in the image.** A compiler, or crates kept outside the project's folder, are not read by the sandbox.
- **Whether a package is safe.** This says that it is the one named.

## Design

### What is common and what is not

Today `src/packages.rs` finds npm's packages, reads their archives and compares; `src/signed.rs` proves the archives; `src/compose.rs`
and `src/verify.rs` name npm in their own rules and sentences. Read for what is npm's in it, the work has five steps:

| Step | The engine | The adapter |
|---|---|---|
| Find | walks the stage once, with its bounds | which folders are packages, under which name and version, and which lockfile governs each |
| Reference | opens and hashes, within bounds | where the user's cache keeps the archive, and the hash the lockfile has for it |
| Unpack | reads the archive as a stream: size, count, depth and names bounded, nothing written | which kind of archive, and which first folder is dropped |
| Compare | every file by hash, none missing and none more | what the tool writes beside a package or changes in it, recognised one by one |
| Vouch | proves a step of the scale and gives the highest | which steps there are, with which keys, and what may be asked of which address |

```mermaid
flowchart LR
    S["Files of the run, hashed"] --> E["Engine"]
    A1["npm, pnpm"] --> E
    A2["cargo"] --> E
    A3["Python"] --> E
    E --> C["Compare with the archive"]
    C --> V{"What vouches?"}
    V -- "the host's signature" --> G["signed"]
    V -- "the host's word" --> P["published"]
    V -- "a commit of a repository" --> K["git-commit"]
    V -- "a hash in the commit's lockfile" --> L["locked"]
    V -- "none" --> N["without proof"]
```

An adapter is a Rust trait with no access of its own to the disk or the network. It is given the texts it asks for, already bounded, and
gives back claims: this folder says it is this package, this is its archive. All it returns comes from a project that may be hostile,
so the engine checks each path, name and hash again. A package that two adapters claim is refused to both, and counts as files of the
project.

### A scale of what vouches

Package managers differ in what they give to check a package by, so each package gets a step of one scale, the highest that was
proved:

| Step | Means | Proved by | npm, pnpm | cargo | Python |
|---|---|---|---|---|---|
| `signed` | the host published this under that name | a signature of the host, with a key held here | yes | no | for some files |
| `published` | the host says that this is what it has under that name | its answer over HTTPS, now | not needed | yes | yes |
| `git-commit` | this is what a repository has at the commit that the lockfile names | the commit's tree, hashed again | later | yes | later |
| `locked` | this is the archive that the project's commit asked for | a hash in a lockfile that is the commit's | yes | yes | yes |
| none | nothing vouches for it | | | | |

`git-commit` and `locked` fix the content as well as a tracked file does, and hold only when the lockfile in the run is the one in
the project's commit. They do not say what a host shows under that name: a commit can point elsewhere. The two above them add that. `published`
rests on the host's word at that moment, and leaves no proof that can be checked again without it.

A run is `verified` when every package has a step, whichever it is, since the files are then those the commit fixes. The first line and
the fields give the count of each step for each package manager, and the lowest one, so nobody takes a locked package for a signed one:
`verified, packages: 117 npm signed, 25 cargo locked`. A package with none leaves the run `unconfirmed`, and one that is not what its
step says it is makes it `differs`. A step is never inferred from another, and with the network off the answer says which could not be
asked.

This lets `verify` answer with the network off for a project whose lockfile has the hashes, npm's included, which today it cannot.

### The record and the answers

`PackagesFound` in the journal, the reasons of `verify` and the members' `pkg:npm/…` have npm's shape. No release has written them, so
they change now and freely: counts and lists by package manager, under its name in a Package URL (`npm`, `cargo`, `pypi`), and reasons
that name no manager and give it in a field. A name that a reader does not know is shown as it is and never taken for a success. After 0.3.0
an adapter adds a key, and changes nothing that is there.

### Cargo

By default cargo keeps crates in the user's folder, outside the project, where the sandbox reads nothing. An offline run needs them
inside, by `cargo vendor` or a `CARGO_HOME` in the project. The adapter reads a folder of vendored crates and the `registry/src` of
such a `CARGO_HOME`. Each crate is compared with its `.crate`, from cargo's own cache on this machine, whose hash has to be that of
`Cargo.lock`. The hashes that `cargo vendor` writes beside each crate are the project's word, and are not believed. What it leaves out
or adds, against the archive, is measured before the adapter is written. A crate from a
git address has its commit in `Cargo.lock`, and is compared with the tree of that commit in cargo's own copy of the repository, by the
reader this repository has. One from a path is a folder of the project.

### Python

A wheel is a zip with the hash in `uv.lock`, but an installed one is changed: scripts are made, some files are added, bytecode is
written, and uv keeps the unpacked files and not the wheel. How much of that can be recognised, and where the archive comes from, is
measured first. If only a minority of ordinary projects would be `verified`, the adapter waits, and the measurement is what this plan
leaves.

## Tracks

Track 1 comes before Plan-009's Track 1, since both write in `src/compose.rs` and `src/verify.rs` and the release fixes the form.
Track 2 comes after Plan-009's Track 2 and before its trial on ref-id, whose Rust implementation has 25 crates. Track 3 holds up nothing.

- [ ] **Track 1 — The engine, with npm and pnpm.** The trait, the common reading, the record and reasons by package manager. At the end,
      the tests of npm and pnpm pass with their expectations changed only in the names of fields; the same project gives the same counts
      before and after, on three real ones, in no more time; no file outside the adapters names npm but for text and tests; a second
      adapter, made up in the tests, is added in one module and one line; and the battery of hostile cases passes on both. It writes
      ADR-0007, on the scale, which supersedes what ADR-0002 says of npm's signature. A security review on the strongest model reads it before it merges.
- [ ] **Track 2 — Cargo.** At the end, a clean clone of a public Rust project with its crates vendored is `verified` with the network off;
      one byte changed in a crate, a file more, a file less, another version under the same name and a `Cargo.lock` that is not the
      commit's are each told; and the battery passes. A security review on the strongest model reads it before it merges.
- [ ] **Track 3 — Python.** First the measurement, on five public projects, and a decision recorded here. Then the adapter, if it is
      worth it, with the same acceptance as cargo's.
- [ ] Run `/vibe-ops:close-plan` — retrospective against the goals, the demotion check. The plan file itself is
      kept. Stays unchecked until the plan is actually closed; a track list that is otherwise complete but has
      this box open is not finished.

## Success criteria

- `git log --stat` of Track 2 shows a new module, its tests, a line in the list and documents, and no change of `src/compose.rs`,
  `src/verify.rs` or `crates/core/src/state.rs`.
- `docs/reference/verify.md` has one section for each package manager and one table of what vouches.
- `cargo test --workspace` and `cargo test --features integration` pass, and `./scripts/check.sh; echo $?` prints `0`.

---

<!-- ===== LIVING SECTIONS — maintained during the work, not written at the end ===== -->

## Decision Log

- Decision: the check of dependencies is an engine with adapters. npm and pnpm, cargo and Python are the first.
  Rationale: the maintainer's ruling: others should be easy to add.
  Date / Author: 2026-12-25 / Danilo Borges

- Decision: each package has a step of a scale that says what vouches for it, and any step leaves a run `verified`.
  Rationale: the maintainer's ruling, asked whether a lockfile's hash is enough: some package managers sign, so that the package can be
  told to be the host's, others come from a commit in git, and the answer should say which.
  Date / Author: 2026-12-26 / Danilo Borges

- Decision: adapters are compiled in, and compare nothing themselves.
  Rationale: an adapter reads what a hostile project wrote. If it gave the answer, each new one could open a way to be `verified`, and
  each would need its own bounds.
  Date / Author: 2026-12-25 / the coordinating session, revertible by the maintainer

- Decision: the engine comes before the certificate, and cargo before the trial on ref-id.
  Rationale: the maintainer leaned to doing it first. The form of the record has not been released, and changing it later would leave two
  forms to read.
  Date / Author: 2026-12-25 / the coordinating session, revertible by the maintainer

- Decision: implementation goes to subagents by track, behind the repository's gate; the trait, the scale and the triage of
  reviews stay with the session that runs the plan.
  Rationale: they are the promises every later adapter rests on.
  Date / Author: 2026-12-25 / the coordinating session, revertible by the maintainer

## Outcomes & Retrospective

Nothing yet.

<!-- ===== END LIVING SECTIONS ===== -->

---

## Related

- [Plan-006](./shipped/006-run-provenance.md) — the comparison and the signatures of npm, as they are.
- [Plan-009](./009-a-certificate-to-share.md) — the declaration, which counts packages by manager.
