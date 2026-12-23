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
actually ran on, as a tree of per-file hashes with a cache so that an unchanged file is never read
twice, puts the root of that tree into the run's identifier with every file listed in the envelope, and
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
| **A tree of per-file hashes, cached by path, size and mtime** | **exactly what ran** | **only the files that changed since the last run of that project** | a cache to keep, and the racy-mtime case below |

The fourth keeps the third's guarantee at close to the second's cost, and the diff falls out of it:
comparing two runs' per-file hashes, or a run's and a commit's, names the files that differ.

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

1. Every run that reaches a stage has, in its journal envelope, `over=sha256:<root>` in the identifier
   and one member per file in `sets.over`, and `validate_envelope` admits the envelope.
2. A second run of an unchanged project re-reads no file's content; only files whose path, size or mtime
   changed are hashed again.
3. The journal records every file the run created, modified or deleted, with its hash after the run.
4. `explosive-sandbox verify` reports, for a recorded run and a commit, whether every file the commit
   tracks ran with the commit's content, and lists the files that differ, are missing, or ran without
   being tracked — without spawning `git` and without running anything the repository configures.
5. The hashing's cost is measured and reported per run, and an ADR records the choice of a cached tree
   of per-file hashes with those numbers.

## Scope

### In scope

- The per-file hash walk over the finished stage, its persistent cache, and its bound.
- The `over=` root and `sets.over` members in the journal envelope; the changed-files record.
- The `verify` command, reading a commit through a git library in-process.
- The measurement, and the ADR.

### Out of scope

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
extends that walk instead of adding a second one: every regular file gets a full SHA-256, symlinks are
recorded by kind, and the depth limit the snapshot reports — and today discards with `.0` — is kept.

```mermaid
flowchart TD
    S["Stage final: clone, masks removed, inline files written"] --> W["Walk with the stage's no-follow helpers"]
    W --> C{"Cache has this path with this size and mtime?"}
    C -- "yes, and mtime older than the cache write" --> H["Reuse the cached hash"]
    C -- "no, or racy" --> R["Read and hash the file"]
    H --> M["Member: ref:locator/dir#file;state=sha256:hash"]
    R --> M
    M --> B{"Within the walk budget?"}
    B -- yes --> D["Sort members bytewise; root = digest of members"]
    B -- no --> U["over=unknown; reason in data"]
    D --> E["Journal envelope: over=root, sets.over = members"]
    U --> E
```

### The cache

The cache lives at `<data>/provenance/<project key>.cache`, mode 0600 in a 0700 directory, outside
`work/` for the reason the queue is. Its key is the project's locator, so two worktrees of one project
share it. Each record holds a relative path, a size, an mtime in nanoseconds and a hash. APFS keeps a
file's mtime through `clonefileat`, so the clone's metadata is the original's. A file whose mtime is not
older than the cache's own last write is hashed again even when size and mtime match, because a write in
the same clock tick as the last hashing would otherwise go unseen — the rule git applies to its index.

### The members and the root

Each file is one member, written with the `ref-id` crate's `build`: the locator carries the path down to
the file's directory and the fragment is the file name, as the scheme's minting guidance requires (a path
in the fragment would give one file two spellings), and `state=sha256:<file hash>` freezes its bytes —
`ref:folder:my-project/src#main.rs;state=sha256:…`. The members are sorted bytewise by path, since the
scheme's `digest` keeps the order it is given, and the root is `ref_id::digest(members)`.

The run's journal identifier adds `over=sha256:<root>` and drops `state=none`: the content is now
captured, member by member. A run refused before it had a stage keeps `state=none` and has no `over=`;
nothing was read. A walk that exceeds its budget records `over=unknown` — the scheme's declared level for
a population nobody recorded — and the reason in `data`; the run itself goes on. Provenance describes a
run and never gates one: the repository's rule to refuse rather than fall back is about isolation, and a
missing certificate weakens no isolation.

The budget is the container backend's own walk budget, a million entries and two seconds
(`src/backend/container.rs`, lines 493-497), applied to both backends; the native stage walk has no count
bound today (`src/stage.rs`, lines 1421-1490). Track 1's measurement may move the numbers.

### What changed

After the run, the second snapshot `changed_files` already takes (`src/stage.rs`, line 319) is compared
with the first at the level of hashes, and the journal's `data.changed` lists each created, modified and
deleted file with its kind and, for the first two, its hash and size. Deletions are new: the verdict's
`changedFiles` lists only created and modified files (test at `src/stage.rs`, line 1721).

### Verifying a run against a commit

`explosive-sandbox verify --run <id or local name> --repo <dir> --commit <rev>` reads the commit's tree
in-process with the `gix` crate (0.91), with its default features off, and never through a `git`
process. For each path the commit tracks it reads the blob, hashes its content with SHA-256 and compares
it with the run's member for that path. The report has four lists — matched, differing, missing from the
run, and present in the run without being tracked — and a summary line. It never checks out, never
updates submodules and never runs a filter, the three paths in that crate known to spawn commands or to
have carried advisories; Track 4 verifies that the read path spawns nothing before it relies on it.

## Tracks

Track 1 decides the numbers. Track 2 builds on them; Tracks 3 and 4 each consume Track 2's members.

- [ ] **Track 1 — The measurement.** ([dossier](../tasks/035-the-provenance-measurement.md)) Times a cold and a warm hash walk over two clones — this repository
      with its build output, and a large dependency-heavy project — and the stage build without hashing,
      and records them with the machine in the plan. At the end, the walk budget and the racy-mtime
      margin are fixed from the numbers, and the ADR for the cached tree of per-file hashes is written
      with them.
- [ ] **Track 2 — The tree and its cache.** Extends the stage's walk with full per-file hashes, adds the
      cache and the budget, and returns the sorted members and the root. At the end, a warm run of an
      unchanged project reads no file's content (counted by a test hook), touching one file re-hashes
      only that file, a write within the same tick is caught, a symlink is recorded and never followed,
      and an over-budget walk yields `over=unknown`. A security review on the strongest model reads it
      before it merges.
- [ ] **Track 3 — The certificate.** Adds `over=` and `sets.over` to the journal envelope, the change
      record with deletions, and `hashMs` and `stageMs` to `data`. At the end, every journal line of a
      staged run passes `validate_envelope`, its root recomputes from its members, a deleted file appears
      in `data.changed`, and the queue entry's identifier covers the journal's.
- [ ] **Track 4 — Verify against a commit.** Adds `gix` and the `verify` command. At the end, a run of a
      clean checkout verifies with every tracked file matched; one edited file before the run shows as
      differing; an ignored build directory shows as present without being tracked; and a repository
      whose `.git/config` sets `core.fsmonitor` and a hook to a command that writes a marker file is
      verified without that file appearing. A security review on the strongest model reads it before it
      merges.
- [ ] **The runs with no project name.** Plan-003 names them, provisionally, `ref:folder:inline-files`,
      `ref:folder:unnamed-project` and `ref:folder:unreadable-spec`, which can equal the name of a real
      folder, and keeps the case in `data.unnamed`. Replaces that form with one that says what was read:
      for inline files, their content through `over=sha256:` and its members. It lands with Track 3, which
      writes the members. At the end, two runs of different inline files have different `over=` roots, and
      no run without a project shares its identifier's locator with a real folder.
- [x] **The container says which project it runs.** ([dossier](../tasks/036-the-container-labels.md)) `container run` gets two more labels, the project's name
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
- Two consecutive runs of an unchanged project: the second's `data.hashMs` is under the first's by the
  ratio Track 1 recorded, and both lines carry the same `over=` root.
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

- Decision: `verify` compares bytes, runs no filter, and reports apart a file that differs only as a known filter would
  make it: line endings, or a large-file pointer whose `oid sha256:` is the hash the run saw.
  Rationale: the run saw the working tree's bytes, and running a filter is running what the repository configures.
  Date / Author: 2026-12-23 / ruling of the run

## Outcomes & Retrospective

*Not started.*

---

## Open questions

Asked of the maintainer on 2026-12-23, with the measurements of Track 1. Tracks 2, 3 and 4 share the format these
decide, so they wait for the answers.

1. **Where a run's list of files is kept** (Tracks 3 and 4). One file costs about 180 bytes in the journal line, so a
   line takes 1.1 MB for this repository with its build output (5,800 files), 11 MB for a project of 61,600 files and
   27 MB for one of 153,000. The journal keeps two files of 64 MiB for all projects together: about 114, 12 and 4 runs
   of history in place of 2,000, all of it held in memory by a `status` that asks for them.
   - (a) In the line, as decided on 2026-12-17.
   - (b) In a file of its own named by the root, which unchanged runs share, with a total size limit past which the
     oldest list goes; the line keeps the root, the count and the size in `data`, and the full envelope is put
     together when it is asked for. *Recommended.* The line's identifier then carries no `over=`, because
     `validate_envelope` refuses one without its members in `sets`; a reader adds the root and the list to it and the
     result is the envelope of goal 1. The list of changed files is kept the same way, since a run that installs
     dependencies changes as many files as it reads. Goals 1 and 3 change with this answer.
   - (c) In the line up to a size, in a file past it.
2. **How a file is named in its member** (Tracks 2 and 3). The scheme's `folder` locator refuses directories such as
   `node_modules/@babel` and `app/[locale]`, and any space or accent: 41% and 15% of the files of the two large projects.
   - (a) The whole path in the fragment, always: `ref:folder:x;state=sha256:…#node_modules/@babel/core/index.js`.
     One file still has one spelling. *Recommended.* It departs on purpose from the scheme's guidance that the locator
     goes down to the directory and the fragment names the file, for the 41% and 15% above. In the path, `%`, `;`,
     control characters and bytes that are not UTF-8 are written `%XX`, so a file named `a;kind=link` stays a name:
     4,913 hostile names tried through `ref_id::build` and `parse` gave as many members, each read back to its bytes.
   - (b) The directories in the locator while the scheme accepts them, the rest in the fragment.
   - (c) A wider `folder` pattern in the scheme first.
3. **The executable bit and a symlink's target** (Track 2). Without them, two runs that differ only in `chmod +x`, or in
   where a link points, share a root, and a tracked symlink cannot be verified.
   - (a) Both, as a refinement of the member: `#bin/run;mode=exec`, and `#current;kind=link` with the hash of the
     target's text, which is what git stores. *Recommended.*
   - (b) Neither: only the bytes of regular files, with links counted.
4. **What a `secure` run keeps of its files** (Tracks 2 and 3). The names and hashes of the files are text about the
   project, and the names of the changed files are chosen by the workload.
   - (a) No name and no hash of a single file: the root and the counts, and nothing in the cache. Two runs can still
     be compared as equal or not, and `verify` answers that the run kept no list. *Recommended.*
   - (b) The project's files in full, and only the count of the changed ones.
   - (c) Nothing, not even the root.

## Related

- [Plan-003](./shipped/003-the-run-state-format.md) — the envelope this plan fills in.
