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

- [x] P0 — items 1 and 2
- [x] P0 — item 3, with two findings open
- [ ] P0 — item 4

## Surprises & Discoveries

- Deferred minor: `esbuild` with the file of its own package, both named by the lockfile and as their archives, could be `locked` too: today a project
  with it is `unconfirmed` with the network off.

### Items 1 and 2: rulings of the implementer (Claude, a ruling of the run, not a maintainer decision)

- Ruling: the claim has two new fields: `lock`, with the lockfile's path, the package it names and the hash, and `from_host`, whether a cache has it that the host gave
  that very archive under the package's name — the archive is now found by the lockfile's hash alone, so that it is there and that its host may be asked no longer
  give a package the form `pkg:` — an adapter that says `from_host` where nothing tells it writes `pkg:` where `kind=intact` is right, and no answer changes.
- Ruling: the engine looks at the lockfile again (`compare::governs`): a regular file, above the outermost folder that holds the package, with nothing of its name
  nearer; the package it names is the one of the member; and for one that is as its archive the two hashes are the same — an adapter only claims — a lockfile
  above a nearer one that is a link, or that npm cannot read, names nothing.
- Ruling: a package is as its archive when it is any one of the layouts, and else its differences are from the nearest — pnpm's lockfile has a hash
  too, and npm's cache can have that archive; against npm's layout alone an untouched package of pnpm's was `altered` — a package npm
  installed that is to the last file what pnpm makes of the archive is no longer `altered`, as `verify` already took it.
- Ruling: pnpm's packages are `locked` when npm's cache has their archive — "wherever a cache has it" — the plan says that with the network off they have no
  step, which is so only where that cache does not have it.
- Ruling: pnpm's lockfile names a package only in the folder of its store that has the package's name and version, as pnpm's `depPathToFilename` writes it
  — that lockfile has no folders, and by the manifest alone the files of 2.0.0 in the folder of 1.0.0 were `locked` when the lockfile has both — a package pnpm
  installs without its store (`nodeLinker: hoisted`), and one whose name pnpm cuts, have no step with the network off, and are counted in `outsideLockfile`
  with it.
- Ruling: an entry of `package-lock.json` with a hash and no address names a package too — the contract asks for a name, a version and a hash, and npm can be set to
  leave the address out — none known.
- Ruling: a folder of a package with nothing in it but what is let through counts as an empty one, and the outermost of these is one member, which covers the
  `.DS_Store` in it — with the archive at hand it was a difference already, and a member below the member of a folder is a form that is refused — a package
  published with a folder that has only a `.DS_Store` is `unconfirmed` when its archive was not at hand.
- Ruling: a package that the commit tracks, whose files are the commit's and that has only folders more, is matched, and each folder counts as a path of nobody's:
  `unconfirmed` — it was `differs` by the way installed packages are told — anything else in such a package is told as before.
- Ruling: the values of `Unproven` are now `no-host`, `unasked`, `out-of-time` for no time to ask, `not-read` for no time to read what is at hand, and `no-giver` —
  `not-read` is also for a cache nobody had time to look at, since it can have a signature against the package; `no-giver` is for `esbuild` when it is
  not as the signed archive and nothing is known of the package that could explain it: it had the reason of that other package, and so `offline`
  would have let the lockfile vouch for a package whose signed hash is known — two more words in `signatures.npm.unproven`.
- Ruling: a name or an address that cannot be asked about is `unasked`, no longer `no-signature` — nobody was asked — none: the engine writes no such name.
- Ruling: `signatures.<manager>.unproven` and `unprovenPaths` have those that are locked too, and the sentence `Without proof` and the count `none` do not — that no
  signature told is a fact of its own — who adds the numbers up counts a package twice.
- Ruling: `outsideLockfile` counts by the same test as `locked`, so all signed packages of a run with no commit are in it — one rule for "the commit's lockfile" — a
  constant of one condition.
- Ruling: the lockfile's file is compared by its hash, and not by whether it is executable — the contract says by its hash — the changed mode is a tracked file that
  differs in any case.
- Ruling: when the packages of a manager are locked for several reasons, the first line gives the number of each reason; a manager with no host has no reason, and one
  whose host signs nothing says `their host not asked` — nothing is said that was not proved — words only.
- Ruling: `standing` takes "that asked" as `offline: false`, also when no host answered — the kept answer has no other word for it — an answer where nobody
  answered stands before a later one with the network off, both `verified`.
- Observation: the lockfile takes 23 bytes of the list for each package when it is at the root: 1,000 packages have 159,066 bytes and had 136,066, of the 524,288 there
  are.
- Observation: when the 60 seconds for asking are over, `ask_some` answers `Unreachable` for the addresses it never came to, and the sentence says that their host gave
  no answer. The lockfile stands in either case.
- Observation: npm goes by `npm-shrinkwrap.json` where a project has one, and nothing here reads it (`git grep shrinkwrap` finds nothing). In such a project a package is
  told by a `package-lock.json` that npm does not read. It was so before for the doubts; it is `locked` now, by a file that the commit has.
- Observation: on the three real projects of dossier 045 the answers with the network are the same as before the scale; with it off, 8, 75 and 2 packages that
  had nothing are `locked`. The list of a run grew by some 10 to 15 in a hundred.

### Item 3: rulings and findings of the tests (Claude, a ruling of the run, not a maintainer decision)

- Finding, open: pnpm's lockfile is read a line at a time (`pnpm::locked`), so the lines of a text in it are read as entries. The author of a package writes why
  it is deprecated, and pnpm writes that as `deprecated: |-` with the lines as they are. With `zebra@1.0.0:` and `resolution: {integrity: …}` among them the
  commit's lockfile names a package that the project does not ask for, and with the network off it is `locked` and the run `verified`. The test is
  `a_text_in_pnpms_lockfile_names_no_package`, ignored until the reader is right.
- Finding, open: a `package-lock.json` with two `packages` is read as both together, and npm takes the last, as `JSON.parse` does. A package that only the first
  has is `locked`. The test is `the_packages_of_npms_lockfile_are_those_npm_reads`, ignored.
- Ruling: the cases of a lockfile are one table for all package managers (`src/packages/tests/battery/locks.rs`), and what `verify/tests.rs` has of them for npm
  alone stays — a later adapter gets the table by itself — some cases run twice for npm.
- Ruling: each case says also whether the member has a lockfile — so it is known whether who read the lockfile stopped it, or the comparison with the commit —
  none.
- Ruling: the contradiction is tested for npm's lockfile and for pnpm's; the made-up `crates` has no host that signs, so nothing can contradict one that is as its
  archive — a host that signs is npm's alone today — a later host that signs needs its own case.
- Ruling: `not-read` is made by a `stop` that is true once — the 60 seconds are a constant — the test knows that the cache is what is looked at first.
- Observation: a list with 10,001 packages has over 1 MB, and one of a run at most 524,288 bytes. So `out-of-time` for too many packages cannot come
  of a run, only of the time; its test writes the members itself.

- Observation: a signed package whose archive was not at hand as the run started is not in `outsideLockfile`, also when the lockfile has the hash of another archive:
  its member says only that the lockfile names it. Tried with a wrong hash in the commit's lockfile and the archive fetched from the registry: `verified`, one
  `signed`, none outside. It is as the contract says, and the count says less than its name.
- Observation: 27 faults were planted one at a time in `governs`, `leaves_lockfile`, `prove`, `is_commits`, the naming of npm's and pnpm's, the members, the counts,
  the sentence and `standing`, and each made a test fail.
- Reviewed: 907e665..2a61158, with the security lens, on the strongest model, by an agent that wrote none of it. Not ready: seven findings, all accepted. By them the class
  is one: a lockfile vouched that the tool does not obey, or that was read otherwise than the tool reads it. The rule: **a lockfile vouches only when it
  is, without doubt, the one that the tool obeys, read as the tool reads it; else it names nothing.**
- Ruling: of two lockfiles above a folder that say another archive of it, none vouches; an outer one outside the project's folder is not looked for — what is tested is
  that folder, and the lockfile in it is what it asks for — cost if wrong: a workspace tested by itself can be `locked` by a lockfile of its own that npm
  passes over.
- Ruling: a package that no host may be asked about is still held against the signed word that a cache has, which tells no name — the plan's own example of a
  contradiction got by with one line in `.npmrc` — cost if wrong: one more reading of the cache for each such package. Whether it should have a step at all with the network on is asked of the
  maintainer.

## Closure

- [ ] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
