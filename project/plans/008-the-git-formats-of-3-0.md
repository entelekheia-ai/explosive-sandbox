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

# Plan-008: The git formats of 3.0 — SHA-256 repositories and reftable

| Field | Value |
|---|---|
| Status | Backlog |
| Created | 2026-12-23 |
| Author | Danilo Borges |
| Depends on | [Plan-006](./006-run-provenance.md) |
| Related | [ADR-0002](../adr/0002-the-commit-and-what-differs-from-it.md) |

---

## Summary

A run's certificate names the commit the project was at. It can do that only for repositories in the two formats git has
always used by default: objects named by SHA-1, and branches kept as files. Git 3.0 changes both defaults for new
repositories, to SHA-256 and to a format named reftable, and a repository can use either today. In such a project a run
works, but its certificate has no commit and `verify` can prove nothing against one. This plan reads both formats, so that
the certificate keeps its value when new projects are born in them. Certificates already written stay valid: every hash
in them says which kind it is.

## Goals

1. A run of a project in a reftable repository has the commit member that the same project has with branches kept as files.
2. A run of a project in a SHA-256 repository names its commit by its 64 digits, and `verify` answers `verified`,
   `differs` and `unconfirmed` as it does for SHA-1.
3. Files, folders and packages keep one form of hash in every certificate, whatever the repository, so that two runs of
   the same files can be compared.
4. A `.git` made to deceive or to exhaust the reader is refused within the bounds of today's reader, in both formats.
5. A SHA-1 repository costs what it costs today, and the cost of the second hash in a SHA-256 one is measured and recorded.

## Scope

### In scope

- Reading `extensions.objectFormat` and `extensions.refStorage`.
- A reader of the refs in a reftable stack: `HEAD`, a branch, a tag, and the `HEAD` of a linked worktree.
- SHA-256 objects, loose and packed, in `src/repo.rs`, `src/compose.rs` and `src/verify.rs`.
- The form for a 64-digit commit in the `ref-id` scheme, asked for there and consumed here.

### Out of scope

- Changing the hash of files and folders in the certificate. They stay `swh:1:cnt` and `swh:1:dir`; see Design.
- `extensions.compatObjectFormat`, by which one repository would know both names of an object. Git documents it as
  "incomplete and subject to change".
- A multi-pack-index, and `alternates`. Neither is read today.
- Reflogs, writing refs, and repositories whose refs live at a path of the repository's choosing.

## Design

### What the code does today

`src/repo.rs` finds `HEAD`, follows a loose ref or `packed-refs`, and reads the commit and its trees from loose objects and
packs, hashing each again. Object names are 20 bytes everywhere: `type Id = [u8; 20]` in `src/stage/tree.rs`, and `id_of`
in `src/repo.rs` takes exactly 40 digits. The same type carries the stage's own hashes, which also compare installed
packages with npm's archives and make `data.files.tree`.

Tried on 2026-12-23 with git 2.54.0: a repository made with `--object-format=sha256`, and one made with
`--ref-format=reftable`, each give a run that ends `ok` with `noCommit: no-such-commit`. In the second, `.git/HEAD` holds
the placeholder `ref: refs/heads/.invalid`; the real one is a record in the reftable. A separate fix gives each case a
reason of its own before this plan starts.

### Two readers, one decision

The format is read before anything else, from the repository's `config`, by the bounded reader that already exists in
`crates/core/src/project_name.rs`. No other key of the configuration is obeyed, and nothing is executed.

```mermaid
flowchart TD
    C["Read extensions from .git/config, bounded"] --> F{"objectFormat"}
    F -- "absent or sha1" --> R
    F -- "sha256" --> R
    F -- "anything else" --> N["No commit, with the reason"]
    R{"refStorage"} -- "absent or files" --> L["Loose refs, then packed-refs"]
    R -- "reftable" --> T["tables.list, newest table first"]
    R -- "a URI, or anything else" --> N
    L --> I["An id of the repository's own length"]
    T --> I
    I --> O["Commit and trees, each hashed again in the repository's format"]
```

A `refStorage` given as a URI can name any path on the machine, and in a hostile repository it would lead the reader out
of the project. It is refused with a reason, never followed.

### Reftable

No Rust reader fits. `gix-ref` reports the format as unsupported, and the one published crate that parses it needs a newer
Rust than this project's minimum and, by reading its source, can be made to panic by a crafted file. The reader is ours,
and it is small because it answers one question: what does this name point to?

It reads `tables.list` and searches the tables from the newest to the oldest. In each it checks the header, the footer and
the footer's CRC-32, and walks the ref blocks. The index, object and log blocks are skipped. A deletion record ends the
search: an older table still holds the name, and falling through would bring a deleted branch back. A linked worktree has a
stack of its own for `HEAD` and shares the main one for branches. When a table in the list is missing, git has compacted
the stack meanwhile, and the list is read once more.

The bounds are declared with the code: tables in a stack, bytes in a table, records visited, length of a name, and the
time the reader of commits already has.

### SHA-256 objects

The pinned `gix-hash` 0.28 and `gix-pack` 0.77 read packs and indexes in SHA-256 behind a feature, at this project's
minimum Rust. What fixes SHA-1 is our own code, listed above. The commit's name becomes a type with two sizes; the stage's
hash stays 20 bytes. Keeping them apart in the type system is the point: today one type does both jobs, and a mix-up of
the two would be a wrong certificate rather than an error.

In a SHA-256 repository a name of 40 digits is an abbreviation, so what counts as a whole name depends on the format.

### One hash for files, in every repository

The certificate writes a file as `swh:1:cnt` and a folder as `swh:1:dir`. That is the SoftWare Hash IDentifier, an ISO
standard whose version 1 is SHA-1 and 40 digits. Its version 2 is still a discussion, with the hash and the way to write
it both open, so nothing that stays on disk can use it.

These hashes are computed from the content, so they are valid in a SHA-256 project too. They also have to stay for other
reasons: npm packages are compared by them, and two runs of the same files in two repositories get the same root. What
changes is the comparison with the commit. In a SHA-256 repository the stage hashes each file twice, once for the
certificate and once to compare with the commit's tree. Apple silicon does SHA-256 in hardware, so the expected cost is
small, and Track 1 measures it before the design is settled.

`verify` has a harder case. It has no files, only the recorded members and the repository. Against the run's own commit
that is enough: a tracked path with a member of its own is one that differed. Against another commit it needs the SHA-1 of
the commit's version of those paths, which a SHA-256 repository does not have. It reads those blobs and hashes them, only
for the paths that have a member, under a bound of bytes; past the bound the answer is `unconfirmed` with a reason.

### The commit's name in the scheme

`ref-id` accepts `state=git:` with 7 to 40 digits. A 64-digit commit is `malformed` there, and a verifier drops a member
that is malformed. The scheme needs the 64-digit form first, in a release, and this plan consumes it. in-toto and SLSA
already record both lengths under one name, told apart by the length, which is the precedent to offer.

A version of this tool older than the change cannot read such a certificate and says that it has no answer, which is
honest and needs no migration.

## Tracks

The reftable track needs nothing from outside and helps SHA-1 repositories at once, so it goes before the hash.

- [ ] **Track 1 — Measure, and settle the hash.** A throwaway program hashes the stages of a small, a medium and a large
      project once and twice, and reads a real SHA-256 pack with the pinned crates. At the end this plan has the numbers,
      ADR-0004 records that files keep one hash in every repository, and ADR-0002's sentence on SHA-256 repositories points
      to it. If the second hash adds more than a tenth to the time of preparing a run, the maintainer decides before
      Track 4.
- [ ] **Track 2 — Reftable.** The format is detected, and the reader resolves `HEAD`, branches and tags. At the end, every
      existing test of refs runs over both storages, including the linked worktree and the submodule; a deleted branch
      stays deleted; and crafted tables with a bad length, a bad checksum, a loop or too many records end in a reason
      within the bounds. A security review runs on this track alone.
- [ ] **Track 3 — The form in the scheme.** The change is proposed in the `ref-id` repository, with its vectors, and
      released there. At the end `state=git:` with 64 digits is `ok` in the version this project pins, 41 to 63 digits stay
      `malformed`, and every other form reads as before.
- [ ] **Track 4 — SHA-256 repositories.** The two kinds of name part ways in the types, and the reader, the comparison and
      `verify` take both formats. At the end the provenance tests run over the four combinations of object format and ref
      storage with the same answers, a SHA-1 repository's certificate is byte for byte what it was, and `verify` against
      another commit reads no more than its bound. It ends with a second security review.
- [ ] **Track 5 — What the reader is told.** The reference page for `verify` names the formats that are read, the reasons
      for having no commit, and what a 64-digit commit means to an older version. The reasons stay for what is still not
      read.
- [ ] Run `/vibe-ops:close-plan` — retrospective against the goals and the demotion check. The plan file itself is kept.
      Stays unchecked until the plan is actually closed; a track list that is otherwise complete but has this box open is
      not finished.

## Success criteria

- `git init --object-format=sha256 --ref-format=reftable`, one commit and `run --verify` on that project: the answer is
  `verified`, and the journal line has `state=git:` with 64 digits.
- The same after `git gc`, from a linked worktree, and on a branch that is not the default.
- After an edit to a tracked file, `verify` answers `differs` and names the file.
- `cargo test --workspace` and `cargo test --features integration` pass.
- Track 1's numbers and the numbers after Track 4 stand side by side in this plan.
- `./scripts/check.sh; echo $?` prints `0`.

---

## Decision Log

- Decision: prepare a plan to read SHA-256 repositories and reftable, after the release that carries Plan-005 and Plan-006.
  Rationale: git makes both the default for new repositories in 3.0, and GitHub has accepted SHA-256 repositories in public
  preview since 2026-12-03. Git gives no date for 3.0; 2.98.0, of 2026-12-21, calls itself the antepenultimate release
  before it.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: the reftable reader is ours rather than a dependency.
  Rationale: the search found no crate usable at this project's minimum Rust and on hostile input. The maintainer of
  gitoxide has said that work there may start in early 2027, and a release of it would need a newer Rust. The alternative
  is weighed again when Track 2 starts.
  Date / Author: 2026-12-23 / the coordinating session, revertible by the maintainer

- Decision: reftable goes before SHA-256.
  Rationale: it depends on no other repository, and a SHA-1 repository can already use it.
  Date / Author: 2026-12-23 / the coordinating session, revertible by the maintainer

- Decision: Tracks 1 to 3 run beside Plan-007, and Track 4 after it.
  Rationale: the maintainer's yes to the recommendation. Both plans change `src/stage.rs`, and only Track 4 of this one
  touches it.
  Date / Author: 2026-12-25 / Danilo Borges

- Decision: the 64-digit form is asked for in
  [entelekheia-ai/ref-id#68](https://github.com/entelekheia-ai/ref-id/issues/68), and that repository's own process
  releases it. Track 3 here ends when the version is pinned.
  Rationale: the maintainer's yes. The scheme has its own release and five implementations to keep equal.
  Date / Author: 2026-12-25 / Danilo Borges

- Decision: Tracks 1 and 3 are done by the main session, Tracks 2 and 4 by a lead, Track 5 by an implementer, and a
  separate reviewer on the strongest model does the security review of Tracks 2 and 4.
  Rationale: the maintainer's yes. The two reading tracks take hostile input and need their own design and red tests.
  Date / Author: 2026-12-25 / Danilo Borges

## Outcomes & Retrospective

*Not started.*

---

## Related

- [Plan-006](./006-run-provenance.md) — the certificate, the reader of commits and `verify`.
- [Plan-007](./007-the-app-is-the-package.md) — the app, which shows the certificate and changes the stage too.
- Git's [list of breaking changes](https://github.com/git/git/blob/master/Documentation/BreakingChanges.adoc) and the
  [reftable format](https://git-scm.com/docs/reftable).
