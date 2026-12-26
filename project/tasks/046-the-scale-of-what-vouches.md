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

# Task: the scale of what vouches

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-26 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-010](../plans/010-an-engine-for-installed-packages.md), Track 2 |

---

## Context

A package has the highest step of the scale that was proved: `signed`, `published`, `git-commit`, `locked`, or none. The four names come in here, and
npm uses `signed` and `locked`. `locked` says that the package is the archive that the project's commit asked for: it is proved as the run
starts, and `verify` compares one hash.

Done means the plan's Track 2: a project whose lockfile is the commit's is `verified` with the network off, and its first line says that no
signature was asked; a package that npm contradicts is still `differs`, and with the network off is never called signed; a lockfile that is not
the commit's, one inside a package, one in another folder and an entry with no hash give no step; a run with no commit has none locked;
ADR-0007 is written, and `docs/reference/verify.md` is right.

The gate is that of [045](./045-the-engine-with-npm-and-pnpm.md).

## The contract

### As a run starts

- An adapter's claim says which lockfile names the package at a folder, by name, version and the hash of an archive: `lock: Option<Lock>`, with the
  lockfile's path and that hash. Only a lockfile that governs the folder counts, as today: the nearest above the outermost holding folder, never one
  inside a package. An entry with no hash, or with one of another kind than the engine reads, names nothing.
- What a package is compared with is the archive that has **the lockfile's hash**, wherever a cache has it, also when npm's index has another under
  the address, and when the package is from another registry. The engine hashes it, as it does every archive.
- The member of a package has `lock=<path of the lockfile>` when a lockfile names it. On a package that is as its archive, that is the proof; on one with
  nothing at hand to compare with, it says only that the lockfile names it. The lockfile's own hash is not repeated: the list and the commit
  fix it. On one that is altered, it is left out.
- A package as its archive keeps the form `pkg:` only when, besides, the host's evidence is there as today. Else it is a folder of the project with
  `kind=intact`, and with `kind=unasked` when its host may not be asked about it. Whether a host may be asked goes by the same evidence as today, and by
  nothing that the lockfile's hash brings: no name is told that is not told now.
- `esbuild` with another package's file in it is not as its archive, and is not locked.
- An empty folder in a package that was not compared, since no archive was at hand, has a member of its own, `kind=dir`: the run is `unconfirmed`, never
  `verified`. In one that was compared it is a difference or was published, as today.

### In `verify`

- A package is `locked` when its member says that it is as the archive of `lock`, the run started from a commit, and the file at that path is, in the
  run, the one that the commit asked for has there: a regular file, by its hash. No commit, no such file, another content: not locked.
- The step of a package, in this order:
  1. altered, or not what its host signed: `contradicted`, and the run `differs`. Nothing rescues it.
  2. signed: `signed`.
  3. locked, and its host said nothing against it: `locked`.
  4. none: the run is `unconfirmed`.
- What a host said lets `locked` stand, or not, in one exhaustive match:

| Unproven | `locked` stands |
|---|---|
| nobody was asked: offline, no host, `kind=unasked`, no time to ask | yes |
| no answer came | yes |
| the host has no such version, or no signature for it | no |
| a signature that does not hold | no |
| a signature by a key this version does not have | no, until `published` can tell what the host says without one |
| the signed archive was not had, or not read in time | no: a signed hash is known, and nothing was compared with it |

- None of these is `differs`: a host that has no word on a package does not say that it is another. That stays `unconfirmed`, as before.
- **The step and the lockfile are two facts.** A package with a step whose member has no `lock`, or whose lockfile is not the commit's, is counted
  apart, by manager: `outsideLockfile`, in the report, in the kept answer and in the status's short form. It changes no result.
- `vouched` has the words `signed`, `published`, `git-commit`, `locked`, `contradicted` and `none`.
- **The first line** gives the count of each step for each manager, before anything else: `verified, packages: 117 npm signed, 25 npm locked, their
  signatures not asked: every file is the commit's or of one of these packages.` With what is let through after the packages, as today. In the other
  results the same counts are the first sentence after the reasons.

### The answer that stands for a run

`Verification::standing` takes the newest of `verified` and `differs`. With `locked`, a comparison offline could hide a contradiction that one with
the network had found. So, among the answers about the run's own commit: the newest `differs`, else the newest `verified` that asked, else the newest
`verified`, else as today.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The lockfile in the claim, the comparison and the members | M |
| 2 | P0 | The steps, the sentences, what is kept, and which answer stands | M |
| 3 | P0 | The battery with `locked`, and a hostile case for each line of the tables | M |
| 4 | P0 | ADR-0007, the documents, the security review, the three projects | M |

## Implementation order

- [ ] P0 — items 1 and 2
- [ ] P0 — item 3
- [ ] P0 — item 4

## Surprises & Discoveries

- Deferred minor: `esbuild` with the file of its own package, both named by the lockfile and as their archives, could be `locked` too: today a project
  with it is `unconfirmed` with the network off.

## Closure

- [ ] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
