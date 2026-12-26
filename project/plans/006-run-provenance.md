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

# Plan-006: Run provenance — what ran, on which files, under which conditions, with which result

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-17 |
| Author | Danilo Borges |
| Depends on | [Plan-003](./shipped/003-the-run-state-format.md) |

---

## Summary

Plan-003 makes every run a record in the `ref:` scheme's envelope: an identifier that names the project
read, the binary that read it and the moment, and our data beside it. What it cannot say yet is which
content ran — its identifier declares `state=none`. Security work keeps exactly this kind of record: a
check is worth as much as the statement of what it was run on. This plan hashes the files each run
actually ran on, puts into the run's identifier the
root of a short list — the commit the project is at, and what differs from it — with the list in the envelope, and
adds a command that checks a recorded run against a git commit without running `git`. A journal line
becomes a weak certificate of the run: this project, with these files, read by this binary at this
moment under these limits, gave this verdict — weak because nothing signs it.

## The options, compared

The first choice is what to hash. Every option yields a 64-character value, so the record's size is not
what differs; the cost of computing it and what it proves are.

| Basis | What it proves | Cost per run | Why not |
|---|---|---|---|
| The file names | which files existed | reading one directory listing | the same names with different contents give the same value: it does not prove what ran |
| A diff against a commit | what changed from a base | small | a diff means something only beside its base, and reading the base means reading the project's git data on the host — running `git` there executes whatever a hostile `.git/config` asks for, through `core.fsmonitor` or hooks |
| Every byte, every run | exactly what ran | every byte of the project, every run | the project is cloned whole, build output included; this is the hot path |
| **A tree of per-file hashes, compared with what is known** | **exactly what ran** | **the files of the project, on eight threads** | — |

The fourth keeps the third's guarantee at close to the second's cost, and the diff falls out of it:
comparing a run's hashes with a commit's names the files that differ, and only those need listing.

The second choice is where the result goes in the identifier. The scheme offers three slots:

| Slot | What the scheme says it is | Fits |
|---|---|---|
| `state=sha256:…` (content-hash) | "a hash of the content itself … never a digest of members" | one file's bytes — so each file's own member, not the tree |
| `state=swh:1:dir:…` (SWHID) | a frozen directory, the same format as a git tree id | a git-compatible tree id, but it equals a commit's tree only over git's tracked files, modes and filters; the clone holds ignored files too |
| **`over=sha256:…` with `sets.over`** | **a population, as a digest of its members, listed in the envelope** | **the set of files a run ranged over** |

The scheme's envelope validator demands `sets` for every top-level qualifier whose value has the
`sha256:` digest form, whatever its key, so the tree's root can only be an `over=` with its members, and
a plain file hash at the top level would be refused.

Prior art lines up with the envelope field by field. In an in-toto Statement (v1) or a SLSA
Provenance (v1.0), the subject's digest is `over=`, the builder's id is `by=`, `startedOn` is `when=`,
the invocation's parameters are `data`, and `resolvedDependencies` is `sets.over`. Neither format is
adopted; the comparison shows nothing is missing.

## Goals

1. Every run that reaches a stage and was read whole has, in its journal envelope, `over=sha256:<root>` in the
   identifier and in `sets.over` the members that fix every byte the run started from: the commit, and what
   differs from it. `validate_envelope` admits the envelope. A `secure` run keeps the root and the counts only.
2. What a run adds outside its command is under what it added in version 0.2.0, on each project measured. Replaces
   "a second run re-reads no file", which the maintainer gave up with the cache.
3. The journal counts every file the run created, modified or deleted, and lists them with their hash after
   the run, up to a bound it says it reached.
4. `explosive-sandbox verify` reports, for a recorded run and a commit, whether every file the commit
   tracks ran with the commit's content, and lists the files that differ, are missing, or ran without
   being tracked, and the folders of which it can only say that they differ — without spawning `git` and without running anything the repository configures.
5. The hashing's cost is measured and reported per run, and an ADR records the choice of
   what is hashed with those numbers.

## Scope

### In scope

- The per-file hash walk over the finished stage, and its bound.
- The `over=` root and `sets.over` members in the journal envelope; the changed-files record.
- The `verify` command, reading a commit through a git library in-process.
- The measurement, and the ADR.

### Out of scope

- Comparing two runs, what passed with what failed. The record holds what it takes: the tree, a member for each path and the
  differences of each altered package. A plan of its own.
- npm's provenance attestations, which say from which repository a package was built, and signatures of other registries.
- Signing the envelope. Until then the certificate is the binary's own statement, and says so.
- The queue entry's identifier keeps Plan-003's form, without `over=`: the queue entry is written before
  the stage exists. The journal's identifier is the same identifier with `over=` added, and the short
  one covers it in the scheme's own sense (`covers`), which is how a reader joins them.
- Changing the verdict's `changedFiles`. It keeps its fields and its `outputBytes` budget; the journal's
  changed-files record is separate.

## Design

### Where the tree is hashed

The stage is final at the snapshot `src/stage.rs` already takes before a run: after the project's
`clonefileat` (lines 356-389, or the per-file copy onto a hard-disk image, lines 430-518), after the
policy's masks are removed and the spec's inline `files` written (lines 265-268), at
`self.before = snapshot(…)` (line 272; line 240 on an image). That snapshot already streams a SHA-256 for
every regular file up to `outputBytes` (`file_entry`, lines 1494-1521, with `sha2` 0.11), keeps only size
and mtime for larger ones, and walks through the private helpers that enforce the repository's rule that
the host never follows a path inside a run directory (`walk`, lines 1421-1490). The provenance walk
extends that walk instead of adding a second one: every regular file gets the hash git gives a blob, a symlink
the hash of its target's text, and the depth limit the snapshot reports — and today discards with `.0` — is kept.
The lines cited are those of 2026-12-17.

The hashing has a budget of its own, a million entries and thirty seconds on eight threads, on both backends, and stops
when the run is cancelled.

```mermaid
flowchart TD
    S["Stage final: clone, masks removed, inline files written"] --> W["Walk with the stage's no-follow helpers"]
    W --> R["Read and hash every file"]
    R --> B{"Everything read, within the budget?"}
    B -- yes --> K["Compare each package with its published archive"]
    K --> G["Compare with the trees of HEAD's commit"]
    B -- no --> U["over=unknown; reason in data"]
    G --> M["Members: the commit, and what differs"]
    M --> E["Journal envelope: over=root, sets.over = members"]
    U --> E
```

### No hash is kept between runs

Every file that is hashed is read at every run. A cache by path, inode, size, `mtime` and `ctime` was built and taken out: a
program that has a file mapped in memory can change it and move none of them, so nothing the system says of a file tells
that a kept hash is stale.

### The members and the root

The root is over a short list that fixes every byte, not over one entry per file. The first member is a base and
each later one replaces what the base has at its path, a folder replacing all that is under it:

| What the stage holds | Member |
|---|---|
| the tracked files, as the commit has them | `ref:folder:x;state=git:<commit>` |
| the same, of a project that is a folder of its repository | `ref:folder:x;state=git:<commit>#packages/x;kind=base` |
| a file that differs from the commit, or that it does not track | `ref:folder:x;state=swh:1:cnt:<hash>#src/main.rs` |
| the same, executable, or a symlink | the same with `;kind=exec` or `;kind=link`; a link's content is its target's text |
| a tracked path that is not in the stage, by a mask or a deletion | `ref:folder:x;state=none#.env;kind=absent` |
| a folder in which nothing is tracked, `target` for one | `ref:folder:x;state=swh:1:dir:<hash>#target;kind=dir` |
| an installed package that is the published one, file by file | `ref:pkg:npm/react@19.0.0;state=swh:1:dir:<hash>;corpus=node_modules/react/package.json` |
| one that is not | `ref:folder:x;state=swh:1:dir:<hash>#node_modules/react;kind=altered;claims=react@19.0.0` |
| one with nothing published at hand to compare with, that the lockfile has from the public registry | the same with `;kind=claimed` |
| one with nothing to compare with, from elsewhere or unknown | the same with `;kind=unconfirmed` |
| what npm or pnpm put beside the packages, below an outermost `node_modules` | one for all, `#<that folder>;kind=links`, as a tree of that alone |

`swh:1:cnt` and `swh:1:dir` are SWHIDs (ISO/IEC 18670), the scheme's own form for frozen content and a frozen
folder. They are computed as git computes a blob and a tree: SHA-1 over the bytes and over the sorted entries,
modes and links included. So one hash per file serves the comparison with the commit, the folders and the files,
and no blob of the repository is read. The scheme's `content-hash` is not used for a folder: it is never a digest of
members. SHA-1 is computed with collision detection, and a file that trips it leaves the run with no root.

**The commit is a claim until it is checked.** The project's `.git` is hostile. The walk hashes the stage; the
commit `HEAD` names is then read in the original's repository, in this process (`src/repo.rs`), and its trees are compared with the
stage's hashes entry by entry. The index is never read and no configuration is obeyed. Each commit and tree object read
is hashed again and must be the one asked for, so a repository cannot pass its own tree off as a known commit. What
cannot be read within the bounds — an object, a format, a repository of SHA-256 — means a list with no commit, and the
reason in `data`; a repository that is not read in five seconds means `over=unknown`, since the next run may read it. Alternate stores are not followed.

- **No commit**: a member per entry of the root folder, packages apart as above.
- **Submodule**: its folder is a `kind=dir` member whatever its commit, which names another repository's content.
- **Git worktree**: `HEAD` is the worktree's own and the objects are the common repository's.
- **A repository nested in the project**: part of the folder that holds it, or a `kind=dir` member of its own.
- **`.git`**, a folder or the file of a worktree, is not in the root, although the run can read it: a `git status`
  already changes the index, and the same code would have two roots. Its hash is apart, in `data.files.git`, for a
  `secure` run too unless it is a worktree's file, and `verify` says that the root does not cover it.
- **A filtered file**, by line endings or large-file storage, differs from its blob: a member with the hash of what ran.
- **A folder committed later without a change** has the hash its member has, and `verify` recognises it.
- **A package** is every folder that a `node_modules` holds in a folder of the project or at the root of a package, where npm and pnpm
  install. One deeper in a package came with it, and is of its own files. A package's hash is over its files alone, with no empty
  folder: what is installed inside it is a member of its own, so a package has one hash wherever it is. A scope folder and `.pnpm` are opened as `node_modules` is.
- **What was published** is the archive npm keeps in the user's own cache, found by the SHA-512 the nearest
  `package-lock.json` has for the folder, and believed only when npm's own index says that the public registry gave that
  archive for that name and version. The lockfile and the manifest are text of the project, and alone prove nothing.
  Nothing is downloaded. The archive is unpacked in memory, within bounds, as `npm install` would, and each file is
  compared: one more, one less, another content, or another executable bit, and it is not the package.
- **`.DS_Store`**, a regular file of that exact name, not executable, whose first eight bytes are those Finder writes, alters
  nothing wherever it is: `kind=tolerated`. It is left out of its package's hash and has a member of its own, so what is
  in it is recorded. Without the bytes it is a file like any other.
- **An altered package** is a folder of the project with what it claims to be. `data.packages` has the first fifty
  differences of each, with both hashes, within 64 KiB in all; the counts are never cut.
- **What stands beside the packages** and Node can load, a file or a link in a `node_modules`, a folder there whose name starts
  with a dot, or Yarn's `.pnp.cjs`, is counted as `loose`. npm's own list and its links in
  `.bin` to a command a package declares are left out.
- **pnpm** keeps every package in `node_modules/.pnpm/<name>/node_modules/<name>` and links to it. The packages are found there. A link is
  let through when it leads to the folder of a package that declares the link's name; these can be three for each package, so one
  member has the hash of all of them. In `.bin` it writes scripts: one is let through only when it is what pnpm writes, but for the
  folder the project was in, and runs a file the package declares under that name. `pnpm-lock.yaml` (versions 6 and 9) says which packages came
  from the registry, not which registry: `node_modules/.modules.yaml` or pnpm's cache
  does, and only a package that one of them has from the public registry is `claimed`. A link under another name than the package's is let through when the lockfile has that name for it. pnpm keeps no archive, so the run has nothing to compare with and `verify` does all of it.
- **A workspace**, a link that the lockfile has as one to a folder of the project whose manifest has the link's name, is counted as `linked` with its
  target. `verify` takes it as confirmed when the list of files has that target and the commit has that folder.
- **A `.npmrc`** of the project that sets a registry, a proxy or how certificates are checked is recorded by the setting's
  name, never its value. Its absence proves nothing, and `verify` does not go by it: a signature does.
- **Doubts** about who a package is are recorded whatever its files are: it is not in the lockfile, the lockfile has it from
  elsewhere than the registry, or its manifest declares another name or version.
- **`data.files.tree`** is the hash of the project's folder. The root changes when npm's cache gets or loses an archive, or
  the project a commit, because the list says what is known; the tree changes only with the files.

The path in the fragment departs on purpose from the scheme's guidance that the locator goes down to the directory: its
`folder` pattern refuses `@babel`, `[locale]`, spaces and accents, 41% and 15% of the files of two projects measured. In
the path `%`, `;`, control characters and bytes that are not UTF-8 are written `%XX`, so a file named `a;kind=link`
stays a name.

The members after the base are sorted bytewise as strings, and the root is `ref_id::digest(members)`. Over 512 KiB of them, those deeper than
a level give way to the folder at that level, one level less at a time, until they fit; `data` says so. The run's
identifier keeps `state=none`, so that the queue's identifier covers it, and gains `over=sha256:<root>`. A run refused
before it had a stage has no `over=`. A stage that was not read whole — a budget spent, a folder too deep, a file that
cannot be opened — has `over=unknown` and the reason: never a root over a part. The run itself goes on. Provenance
describes a run and never gates one.

A run with no project is `ref:unknown:explosive-sandbox:inline-files`, and its files are members of that name.

### What changed

After the run, the second snapshot `changed_files` already takes (`src/stage.rs`, line 319) is compared
with the first, and the journal's `data.changed` counts the created, modified and deleted files and lists them,
up to 64 KiB, with their kind and, for the first two, their hash and size. Hashing them takes two seconds at most, since the workload
chooses the files. A file whose inode, size, mtime and ctime
did not move is not read again: they are the copy's, and no process that could have it mapped is left. Deletions are new: the verdict's
`changedFiles` lists only created and modified files (test at `src/stage.rs`, line 1721).

### Verifying a run against a commit

A run is `verified` only when every file it had is the commit's or of a package npm signed. Whatever is neither leaves it
`unconfirmed`, wherever it is and whatever it is called: Node, npm and the file system give a meaning to names in more ways
than a list of them holds. The run judges one by one what is beside the packages, and what it knows for
npm's or pnpm's own work goes into the member `kind=links`: links to a package, and in a `.bin` links and scripts for the commands a package
declares. Everything else has a member of its own, and `verify` excuses none by where it is; a link to a workspace is judged against the commit. Two kinds of file are let through with nothing to vouch for them, and `summary` names them before all
else: a `.DS_Store` as Finder writes it, and npm's own `.package-lock.json`. Neither may be executable or in a `.bin`.

The run compares a package with what npm's cache has, offline, and calls it `intact`; that proves nothing of the cache. `verify` does
not go by it. For each package the list names as the registry's it takes npm's signature over the name, the version and the SHA-512 of
the archive, from the cache or else from `registry.npmjs.org`, checks it with the keys in the binary, unpacks the archive with that hash
from the cache or else from the registry, and compares its content's hash with the one the list has. npm and pnpm do not make the same of
an archive, by names and executable bits, and either is a proof. So the journal needs no field for it, and a run
recorded before is checked too. When the content is that of the archive the cache has under this version's address and that is not the
signed one, the answer is `differs`, and says that it came so from the cache.

- The registry's address is fixed, over HTTPS alone, with no redirect, proxy or setting of the project or the user. Names and
  versions are checked before they are in an address. The number, the size of an answer and the time in all are bounded.
- A key that has ended still speaks for what it signed: what is signed has no date. A key the binary does not have, no answer, no
  signature or no archive leave the package without proof, never different.
- An archive is hashed as it is read, thrown away, and counts only with the signed hash. Nothing is installed or run.
- Only a package that is `intact` or `claimed` is asked about; any other could be private.
- `--offline` asks nothing.

`explosive-sandbox verify --run <id or local name> --repo <dir> --commit <rev>` reads the commit's tree
in-process with the reader the composition uses, and never through a `git`
process. The run's own commit, read in the same repository, and the members that replace parts of it give the run's
content at each path the commit tracks. The report lists the files that match, differ, are missing and ran without
being tracked, the folders the run recorded as one that differ from the commit's, and a summary line. When the
repository lacks the run's commit, it refuses and says so. It never checks out, never
updates submodules and never runs a filter.

## Tracks

Track 1 decides the numbers. Track 2 builds on them, the composition on Track 2, and Tracks 3 and 4 on the
composition.

- [x] **Track 1 — The measurement.** (dossier (closed dossier — `git show 2e0384284f5d92620a77f0543382f01d73106c9d:project/tasks/035-the-provenance-measurement.md`)) Times the hash walk over
      clones of three projects, first and again, and the composition of the list, and records them. At the end, the
      budget and the rule for a file that changes around the clone are fixed from the numbers, and
      [ADR-0002](../adr/0002-the-commit-and-what-differs-from-it.md) states them.
- [x] **Track 2 — The hashes of a stage.** (dossier (closed dossier — `git show 2e0384284f5d92620a77f0543382f01d73106c9d:project/tasks/037-the-hashes-and-their-cache.md`)) Extends the stage's walk with a hash of every file and
      folder, within a budget. At the end, a file changed with the size and the date it had, through a mapping that is still
      there, has another hash; a run that changes nothing has nothing read after it; a symlink is hashed as its target's
      text and never followed; and an over-budget walk says so. A security review on the strongest model reads it before
      it merges.
- [x] **Composition — The commit and what differs.** (dossier (closed dossier — `git show 2e0384284f5d92620a77f0543382f01d73106c9d:project/tasks/038-the-commit-and-what-differs.md`)) Reads `HEAD`'s commit in the original's repository and
      composes the members and the root. At the end, a clean checkout has one member for all it tracks; an edited, a
      deleted, a masked and an untracked file have one each; two repositories that differ only in configuration,
      `alternates` or hooks compose alike with nothing run; a repository that serves another tree under a commit's name
      gets no commit member; a submodule, a git worktree and a nested repository give what the design says; and no list
      passes its bound. A security review on the strongest model reads it before it merges.
- [x] **Packages — The published, the altered and the unconfirmed.** (dossier (closed dossier — `git show 2e0384284f5d92620a77f0543382f01d73106c9d:project/tasks/041-the-installed-packages.md`)) At
      the end, only a package with every file of the published one, and no other, has the registry's name; one that differs
      says what it claims and what differs; one with nothing to compare with says so; a project cannot confirm its own
      package by what it writes; and `verify` tells the three apart in its answer. A security review on the
      strongest model reads it before it merges.
- [x] **Signatures — npm's word on a package.** (dossier (closed dossier — `git show 2e0384284f5d92620a77f0543382f01d73106c9d:project/tasks/042-the-signatures-of-npm.md`)) `verify` proves a package by npm's
      signature. At the end, only the content of a signed archive counts as a package's; one that came changed from the
      cache differs and says so; whatever cannot be checked says why; hostile names reach no address; and nothing but
      `verify` uses the network. A security review on the strongest model reads it before it merges.
- [x] **pnpm — Its packages, and the archives that are not at hand.** (dossier (closed dossier — `git show 2e0384284f5d92620a77f0543382f01d73106c9d:project/tasks/043-pnpm-and-the-missing-archives.md`)) At the end, a
      project installed by pnpm can be `verified`; a link, a script or a file that pnpm did not write keeps it from that; the name of a
      package of another registry is told to no one; and an archive missing from the cache is fetched, checked and thrown away. A
      security review on the strongest model reads it before it merges.
- [x] **Answers — What `verify` said is kept.** (dossier (closed dossier — `git show 2e0384284f5d92620a77f0543382f01d73106c9d:project/tasks/044-the-answers-that-are-kept.md`)) At the end, `run --verify` answers after the
      run without changing its verdict, exit code or line; every answer about a run is kept beside the journal, and `status` and the core give
      the last one; and a run with no commit or a `secure` one keeps why it has none, with no text of the project.
- [x] **Track 3 — The certificate.** (dossier (closed dossier — `git show 2e0384284f5d92620a77f0543382f01d73106c9d:project/tasks/039-the-certificate.md`)) Adds `over=` and `sets.over` to the journal envelope, the change
      record with deletions, and `hashMs` and `stageMs` to `data`. At the end, every journal line of a
      staged run passes `validate_envelope`, its root recomputes from its members, a deleted file appears
      in `data.changed`, and the queue entry's identifier covers the journal's.
- [x] **Track 4 — Verify against a commit.** (dossier (closed dossier — `git show 2e0384284f5d92620a77f0543382f01d73106c9d:project/tasks/040-verify-against-a-commit.md`)) Adds the `verify` command. At the end, a run of a
      clean checkout verifies with every tracked file matched; one edited file before the run shows as
      differing; an ignored build directory shows as one folder that is not tracked; and a repository
      whose `.git/config` sets `core.fsmonitor` and a hook to a command that writes a marker file is
      verified without that file appearing. A security review on the strongest model reads it before it
      merges.
- [x] **The runs with no project name.** (dossier (closed dossier — `git show 2e0384284f5d92620a77f0543382f01d73106c9d:project/tasks/039-the-certificate.md`)) Plan-003 names them, provisionally, `ref:folder:inline-files`,
      `ref:folder:unnamed-project` and `ref:folder:unreadable-spec`, which can equal the name of a real
      folder, and keeps the case in `data.unnamed`. Replaces that form with one that says what was read:
      for inline files, their content through `over=sha256:` and its members. It lands with Track 3, which
      writes the members. At the end, two runs of different inline files have different `over=` roots, and
      no run without a project shares its identifier's locator with a real folder.
- [x] **The container says which project it runs.** (dossier (closed dossier — `git show 2e0384284f5d92620a77f0543382f01d73106c9d:project/tasks/036-the-container-labels.md`)) `container run` gets two more labels, the project's name
      and the memory ceiling, so a container manager can show them (coordinator ruling of 2026-12-22,
      revertible by the maintainer). The name is the project's own claim, so it is untrusted: the label
      takes the locator of the run's identifier, which the scheme's `folder` pattern has already checked,
      and never a path on the host. At the end, a run's container carries both labels, a run with no project
      name says so instead of naming a folder, and a project whose declared name holds `=`, a comma, a
      space or a leading `-` changes no other argument of `container run`.
- [ ] Run `/vibe-ops:close-plan` — retrospective against the goals, the demotion check. The plan file
      itself is kept. Stays unchecked until the plan is actually closed; a track list that is otherwise
      complete but has this box open is not finished.

## Success criteria

- `cargo test` passes, and `cargo test --features integration` passes on a machine with the container
  system running and `alpine` pulled.
- Two consecutive runs of an unchanged project carry the same `over=` root.
- Every journal line of a staged run passes `validate_envelope`, checked over a journal of mixed runs by
  a test that reads `journal::recent`.
- `explosive-sandbox verify` on the marker-file repository leaves no marker file, and reports one
  differing file after an edit.
- The ADR exists under `project/adr/` and states the measured numbers.
- `./scripts/check.sh; echo $?` prints `0`.

---

## Decision Log

- Decision: provenance is a plan of its own, after Plan-003; it opens with the comparisons, and the
  hashing choice becomes an ADR once measured.
  Rationale: the maintainer's ruling on 2026-12-17. A record of what a security check ran on is what
  makes the check traceable; the choice of basis is hard to reverse once journals exist, so it gets an
  ADR, written with numbers rather than before them.
  Date / Author: 2026-12-17 / Danilo Borges

- Decision: the basis is a tree of per-file SHA-256 hashes, cached by path, size and mtime.
  Rationale: chosen by the maintainer over file names, a diff and an uncached full hash: it proves what
  ran even in a dirty tree, costs what changed, yields the diff, and never runs `git` on the host.
  Date / Author: 2026-12-17 / Danilo Borges

- Decision: the root goes in `over=sha256:` with every file in `sets.over`; each member carries its own
  `state=sha256:`; the journal grows with the project's file count.
  Rationale: the scheme reserves the content-hash form for one thing's bytes, never a digest of members,
  and its envelope validator demands members for any top-level `sha256:` value. The maintainer accepted
  the journal's size: the envelope is the base of the record and the identifier is what is shared.
  Date / Author: 2026-12-17 / Danilo Borges

- Decision: a commit is read in-process through `gix`, never by spawning `git`.
  Rationale: the projects the sandbox runs are untrusted by construction, and `git` executes commands a
  repository's own configuration names. Reading objects needs none of that.
  Date / Author: 2026-12-17 / Danilo Borges

- Decision: the plan is run with `/orchestration:run-plan`, and its pre-flight reads this entry. Track 1
  is `main loop`: its numbers and its ADR are the maintainer's decision record. Track 2 is `lead`,
  depends on Track 1: it extends the stage's walk, adds a persistent cache and needs its own red tests,
  and its security review on the strongest model is reserved to the main loop. Track 3 is `implementer`,
  depends on Track 2. Track 4 is `lead`, depends on Track 2, and its security review is reserved to the
  main loop. Tracks 3 and 4 run at once.
  Rationale: the split follows the skill's rule — a track that spans subsystems or will take more than
  one review round goes to a lead; one change in one subsystem whose acceptance is the gate goes to an
  implementer.
  Date / Author: 2026-12-17 / Danilo Borges

- Decision: the container's labels with the project and the memory ceiling land in this plan, and the plan runs in
  parallel with Tracks 3 and 4 of [Plan-005](./005-the-app-and-the-store-spike.md), whose Tracks 5 and 7 come after it.
  Rationale: this plan already edits the container backend and uses the project's name; the write sets are disjoint.
  Rulings of the coordination, which the maintainer can reverse.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: the root is over the commit and what differs from it, not over every file. This replaces the decision of
  2026-12-17 to list them all. The list stays in the envelope, under `over=`, in the journal's line.
  Rationale: a list of every file is too large, and a commit already fixes the content of a project that matches it.
  Measured, the line's list goes from 27 MB to 191 KB for a project of 153,000 files, from 11 MB to 56 KB for one of
  61,600, and from 1.1 MB to under 1 KB for this repository; 250 runs of the largest are there just after a rotation of the
  journal and are read in 33 ms. The direction is the maintainer's.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: a file's executable bit and a symlink's target are part of what is hashed.
  Rationale: two runs that differ only in them ran different things.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: a `secure` run keeps the root and the counts, with no name, no hash of one file, no commit, and nothing in
  the cache.
  Rationale: names are text of the project, or of the workload for a changed file. Two runs can still be told equal.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: the composition in "The members and the root": the forms, git's own hash in place of SHA-256 for a file, the
  outermost untracked folder as one member, the bound, and a list with no commit where it cannot be read.
  Rationale: the SWHID is the scheme's only form for a folder, and one hash then does the work of three. SHA-1 is weaker
  than SHA-256: what stands against a made collision is the detection, as in git, and a commit is no stronger. The cost
  was the same within the noise, 4.4 s for 2.9 GB on eight threads. It is reversible by the maintainer until released.
  Date / Author: 2026-12-23 / ruling of the run

- Decision: git's SHA-1 with collision detection for files, folders and the commit; `.git` out of the root, with its hash in
  a field of its own; a folder with nothing tracked as one member.
  Rationale: confirmed by the maintainer over the measured example. `.git` was a member in the proposal, and he took it
  out: the same code must have the same root.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: Track 2 is done by the main session and not by a lead, with its security review by an agent of its own.
  Rationale: it is one coupled change to a file this session had read whole for the design.
  Date / Author: 2026-12-23 / ruling of the run

- Decision: the repository is read with `gix-pack` 0.77 and code of our own, not with the whole `gix`, and the minimum Rust
  stays 1.89. This replaces ruling 12 and details the decision of 2026-12-17 to read a commit in-process through `gix`.
  Rationale: `gix` opens a repository by its configuration and its alternate stores, which a hostile one writes; this
  reads `HEAD`, a reference, loose objects and packs, and nothing else. Each delta's size is known before it is unpacked. It
  brings 36 packages in place of some 150, and 0.77 asks for Rust 1.88.
  Date / Author: 2026-12-23 / ruling of the run

- Decision: the member of the commit says which folder of it the project is, when it is not the root, as
  `#packages/x;kind=base`, and `verify` refuses another folder.
  Rationale: two folders of one commit had the same root, and a run of one was verified as the other. Found by both
  security reviews. Accepted by the coordination, reversible by the maintainer.
  Date / Author: 2026-12-23 / ruling of the run

- Decision: a `secure` run keeps the hash of `.git` only when it is a folder.
  Rationale: in a linked worktree it is a file, and a `secure` run keeps no hash of a single file. Accepted by the
  coordination, reversible by the maintainer.
  Date / Author: 2026-12-23 / ruling of the run

- Decision: a list that cannot be composed in five seconds is `over=unknown`, never a shorter list.
  Rationale: a list that depended on the time would give the same files two roots.
  Date / Author: 2026-12-23 / ruling of the run

- Decision: the cache of hashes is taken out. Replaces the decision of 2026-12-17 to cache, and the three rulings below on
  its key, its file and its one second.
  Rationale: a security review showed three runs of three contents recorded with the hash of the first, for a file
  another program had mapped. Without it a run still adds less than in 0.2.0.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: an installed package has the package's identifier only when it is whole as it was published; when anything
  changed it is not the known package, and keeps the name it declares with the detail of the differences.
  Rationale: the maintainer's words: "if the whole package is intact, use the package's hash; if it changed it is not
  the known package, so hash it", and, on the detail, "it is good for knowing whether something identified itself
  maliciously as what it is not, and the review of the certificate can catch that". A package with no reference is
  "not confirmed", apart from "changed".
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: the reference is npm's own cache with its index, and the lockfile only says where to look.
  Rationale: the index is written by npm on this machine and names the address each archive came from, where the project
  could cite an archive of its own. In four projects every archive at hand had its entry, and the executable bits
  followed one rule: the archive's, or a command the manifest names.
  Date / Author: 2026-12-23 / ruling of the run

- Decision: `verify` answers `verified`, `unconfirmed` or `differs`, with an exit code each, and opens with the reasons: how many files are
  neither the commit's nor a package's and in which folders at the root, how many packages have no original, and so on.
  Replaces a yes or no.
  Rationale: a package with nothing to compare with is neither what was published nor a sign of tampering, and most
  projects have some; a submodule is the same case.
  Date / Author: 2026-12-23 / ruling of the run, asked by the coordination

- Decision: no hash of an unpacked archive is kept between runs.
  Rationale: unpacking and hashing them all took a few tenths of a second in the projects measured, and a store would be
  one more thing to trust.
  Date / Author: 2026-12-23 / ruling of the run

- Decision: packages of pnpm, yarn and bun are "not confirmed".
  Rationale: each keeps what it installs in a form of its own: pnpm by file with an index, yarn as archives by its own
  naming, bun unpacked. Of 23 projects at hand 17 use npm and 6 pnpm.
  Date / Author: 2026-12-23 / ruling of the run

- Decision: the lists of what stands beside the packages, and a `secure` run without `data.files.tree`.
  Rationale: a link or a file beside intact packages was loaded in the place of one and the run was verified; and of a
  clean checkout the tree's hash is a name anyone can look up. Found by the final review.
  Date / Author: 2026-12-23 / ruling of the run

- Decision: what is let through is what is known, not what is not suspect. `verify` excuses no path by its place, and a name is told to the
  registry only when the installer recorded that it came from there.
  Rationale: three reviews found code that ran in a `verified` run, each through a folder one rule passed over and no other looked at,
  the last in `node_modules/.bin/node_modules`; and the settings that can name a private registry are more than a list of them.
  A test puts a file and two links under each of 14 folders and 10 names.
  Date / Author: 2026-12-23 / ruling of the run

- Decision: the list of a run has a bound of 512 KiB in place of 256.
  Rationale: with pnpm, 1,200 packages did not fit, and none could be proved. Cost: a project that large leaves some 100 runs in the
  journal after a rotation, not 200.
  Date / Author: 2026-12-23 / ruling of the run

- Decision: an answer of `verify` is kept, and `run --verify` asks as the run ends.
  Rationale: the maintainer's words: "there are runs with --verify and without; those with it save, and [the app] reuses it".
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: an agent may ask for a comparison, with the network. Its approval by the user is for the plan of the app, by the plugin and a setting.
  Rationale: the maintainer's words: "an agent can, yes; that can be approved in the mod later".
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: one policy key, `verifyNetwork`, with `allow`, `ask` and `never`, absent meaning `allow`. Under `ask` a comparison over MCP is offline, always.
  Rationale: the plugin is not there for every client, and the binary is. An argument that says the user approved was built and taken out: until something asks the
  user, only a model could set it.
  Date / Author: 2026-12-23 / ruling 25 of the coordination, reversible by the maintainer

- Decision: the answer that stands for a run is about the commit it recorded, and one that proved something stands before a later one that could not tell. The rule is
  `Verification::standing`, in the core alone.
  Rationale: a `differs` from another commit, or an `unconfirmed` with the network down, would hide what is known, and what a run started from does not change.
  Date / Author: 2026-12-23 / ruling of the coordination

- Decision: `verify` alone keeps its answer too; the answers are lines of a file of their own beside the journal, with its lock, permissions and
  rotation, each with the run's whole identifier.
  Rationale: a journal line is only ever added, and `over=` ties an answer to the files it is about. Cost: an answer can be rotated out before
  its run, which is then shown as one nobody asked about.
  Date / Author: 2026-12-23 / ruling of the run

- Decision: a pnpm package is known to be the public registry's by `.modules.yaml`, as before, or by that registry's record of the package in
  pnpm's cache, when it has the hash the lockfile gives. No setting is read, and with neither no name is told.
  Rationale: from 11.23 pnpm writes a registry for each scope and none for all other names, so a private one is not seen in the project. The
  cache has a folder for each registry. Checked with a registry of its own under 10.34, 11.10, 11.29 and 12.30: nothing was asked about.
  Date / Author: 2026-12-23 / ruling of the run

- Decision: pnpm's scripts are known by the hash of each with the project's words taken out, 30 forms for 96 versions.
  Rationale: the text changes with minor versions, and a pattern wide enough for all would let others through.
  Cost if wrong: a new form leaves projects of that version `unconfirmed` until it is added.
  Date / Author: 2026-12-23 / ruling of the run

- Decision: `esbuild` is taken for signed when its one difference is that `bin/esbuild` is the same file of an installed and signed
  `@esbuild/` package of the same version, and the `summary` says so. For no other package.
  Rationale: its install script does that in every project that uses Vite, and each would be `differs` for good.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: pnpm enters this plan, and `verify` fetches the archives that are not in npm's cache, for npm and pnpm alike: only from the
  public registry, only what is missing, only packages the lockfile has from it, checked in memory and thrown away, within bounds of
  size and time, and not with `--offline`.
  Rationale: the maintainer is moving projects to pnpm, which keeps files and a list of its own, unsigned, and no archive; npm signs
  only the hash of the archive. Measured: 3 to 44 MB for each of eight projects.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: `verified` promises that all is proved but for the files its first line names, a package's as `react@19.0.0 + .DS_Store`.
  Replaces the files let through for their name alone.
  Rationale: npm's own list was let through whatever it held, and a `.DS_Store` in a `.bin` was not named; both ran as code in a
  run called `verified`. npm writes that list in every project, so without it named nothing would be verified. Asked again
  knowing that the `sh` of the containers can run a `.DS_Store`, the maintainer kept `verified` with the file named.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: npm's signature is checked in this plan, and `verify` may ask the public registry for it. "As npm's cache has it" is no
  answer any more: a package is signed, different or without proof. Replaces "nothing is asked of the network".
  Rationale: the maintainer's words: if what npm signed is what reached the sandbox, whether the cache is right does not matter; if
  something was done in between, the cache is where to say it. Of 812 archives in one cache 647 had no record of the
  package beside them, since npm with a lockfile asks only for the archive, so the cache alone proves few.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: the content is hashed again from the signed archive, and the journal gets no hash of archives.
  Rationale: a hash for each package is some 100 bytes, over 100 KB a line for a project with a thousand.
  Cost if wrong: once the archive has left the cache, the package is without proof.
  Date / Author: 2026-12-23 / ruling of the run

- Decision: `curl` of the system asks, and the keys are in the binary.
  Rationale: no TLS library in a binary that asks one address; an answer needs no trust, since the signature is checked. Keys
  asked of the network would be of whoever answers.
  Cost if wrong: a new key of npm needs a new version; until then what it signs is without proof.
  Date / Author: 2026-12-23 / ruling of the run

- Decision: the record's form, with `verified`, `differs` and `unconfirmed`; and a `.DS_Store` alters nothing, the package
  stays intact.
  Rationale: confirmed by the maintainer over the real example.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: a `.DS_Store` is let through by its first bytes, not by its name alone.
  Rationale: a loader that requires all there is in a folder ran one that held text, with nobody naming it. With
  Finder's first bytes Node, Python and Perl refuse the file, and so do macOS's `sh` and `bash`; `zsh`, and the `sh` of Alpine and
  Debian, go on to its next line, so a script that sources every hidden file could still run one.
  Date / Author: 2026-12-23 / ruling of the run

- Decision: `verified` means that no file of the run is of unknown origin, in place of the tracked files and the packages
  being right.
  Rationale: three reviews in a row found code beside what was compared that Node loads, each by another name or link. The
  cost: a project with build output, or any file never committed, is `unconfirmed`.
  Date / Author: 2026-12-23 / ruling of the run, 16 of the coordination, reversible by the maintainer

- Decision: the documentation tells two questions apart: what ran, and what happened. The tool observes results, does not
  judge whether code is safe, and names what it could not check.
  Rationale: the maintainer's direction. An altered package does not change a verdict, and `ok` does not say that the
  packages are the published ones.
  Date / Author: 2026-12-23 / Danilo Borges

- Decision: workspaces apart from loose code, and the `.npmrc` settings by which npm can be led elsewhere.
  Rationale: without the first no project with workspaces could be verified, and its code is the commit's; the second is a
  cheap sign of the attack the final review reproduced. Asked by the coordination.
  Date / Author: 2026-12-23 / ruling of the run

- Decision: `data.files.tree` beside the root.
  Rationale: the standing of a package depends on this machine's cache, so the same files can have two roots; the
  maintainer took `.git` out of the root for that reason.
  Date / Author: 2026-12-23 / ruling of the run

- Decision: the cache is keyed by path, device, inode, size, mtime **and ctime of the original file**, read after the
  clone, and an entry is stored only when that ctime is older than the start of the clone. This replaces "path, size and mtime".
  Rationale: installers give files a fixed mtime (a crate from crates.io is dated 2006), so `1.0.1` and `1.0.2` of a
  one-line file have the same path, size and mtime with other bytes; it was reproduced. A project can also set an
  mtime on purpose. The ctime is set by the kernel. The clone's own ctime is always new, so the original's is read.
  Date / Author: 2026-12-23 / ruling of the run

- Decision: the cache file is named by a hash of the project's canonical path, not by its locator, and is replaced
  whole by a rename, the last writer winning. Two worktrees have two caches and need no lock.
  Rationale: the locator is what the project says of itself, so another project could claim it; and an inode belongs
  to one worktree, so a shared cache would never be right for both.
  Date / Author: 2026-12-23 / ruling of the run

- Decision: the identifier keeps `state=none` beside `over=`.
  Rationale: `ref_id::covers` of the queue's identifier over the journal's is false when `state=none` is dropped and
  true when it stays; Track 3 needs it to hold.
  Date / Author: 2026-12-23 / ruling of the run

- Decision: `verify` compares bytes and runs no filter: a filtered file is one that differs.
  Rationale: the run saw the working tree's bytes, and running a filter is running what the repository configures.
  Date / Author: 2026-12-23 / ruling of the run

## Outcomes & Retrospective

A run's line in the journal is now its certificate, and `verify` says how much of it can be proved. The plan grew while it
ran: it was to compare files with a commit, and it ended by proving each npm package by npm's signature, whether npm or pnpm
installed it, and by keeping the answers. Each of those was the maintainer's decision.

Against the goals:

1. **The envelope.** Met, with another composition than the plan's first. A member for each file made a line of 27 MB for a
   project of 153,000 files. A commit and what differs from it, with packages and folders as one member each, makes 191 KB.
2. **The cost.** Met, and lower than before the plan. On 61,600 files a run adds about 4 s where 0.2.0 added 12, and on
   152,000 about 8 s where it added 28. The machine was in use, so these are approximate.
3. **What the run changed.** Met.
4. **`verify`.** Met, and wider: it answers `verified`, `differs` or `unconfirmed`, and names what it could not check.
5. **The measurement and the ADR.** Met, in [ADR-0002](../adr/0002-the-commit-and-what-differs-from-it.md).

**Two decisions of 2026-12-17 were reversed by what the work found.** Files were to be hashed through a cache keyed by date.
A review showed that a write through a live mapping moves no date, so the cache could record the hash of bytes that did not
run, and it was taken out. And `gix` was to read the repository; `gix-pack` with a reader of our own took its place, so that
no configuration of a hostile repository is obeyed.

**The reviews earned their cost.** Several rounds in a row found a way to a false `verified`, each under a name or a link
nobody had thought of. What ended it was a rule in place of patches: `verified` only when every file is the commit's or a
signed package's. After it, 4,207 planted files gave no false answer, and one more, brought in with a later version of pnpm,
was found before it was merged.

**The success criteria.** All met on the joined code of this plan and Plan-005, `tests/container_service.rs` included. One test
failed in that whole run and passed alone, twice: it samples the free space of the entire disk, and does so in 0.2.0 too.

**Known limits.** Packages of yarn and bun have no proof. pnpm's scripts are known by their exact form, so a version of pnpm
with a new one leaves its projects `unconfirmed` until its hash is added. Repositories in SHA-256 or with reftable have no
commit in their certificate; [Plan-008](./008-the-git-formats-of-3-0.md) reads them. The smaller debts are in Plan-007, under
"Carried from the plans before".

---

## Related

- [Plan-003](./shipped/003-the-run-state-format.md) — the envelope this plan fills in.

- Task dossiers closed and removed per the task lifecycle (`Planned → In Progress → Done → file removed, git history is the archive`):
  - `git show 2e0384284f5d92620a77f0543382f01d73106c9d:project/tasks/035-the-provenance-measurement.md`
  - `git show 2e0384284f5d92620a77f0543382f01d73106c9d:project/tasks/036-the-container-labels.md`
  - `git show 2e0384284f5d92620a77f0543382f01d73106c9d:project/tasks/037-the-hashes-and-their-cache.md`
  - `git show 2e0384284f5d92620a77f0543382f01d73106c9d:project/tasks/038-the-commit-and-what-differs.md`
  - `git show 2e0384284f5d92620a77f0543382f01d73106c9d:project/tasks/039-the-certificate.md`
  - `git show 2e0384284f5d92620a77f0543382f01d73106c9d:project/tasks/040-verify-against-a-commit.md`
  - `git show 2e0384284f5d92620a77f0543382f01d73106c9d:project/tasks/041-the-installed-packages.md`
  - `git show 2e0384284f5d92620a77f0543382f01d73106c9d:project/tasks/042-the-signatures-of-npm.md`
  - `git show 2e0384284f5d92620a77f0543382f01d73106c9d:project/tasks/043-pnpm-and-the-missing-archives.md`
  - `git show 2e0384284f5d92620a77f0543382f01d73106c9d:project/tasks/044-the-answers-that-are-kept.md`
