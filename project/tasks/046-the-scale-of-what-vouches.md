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
| Status | Done |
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
- [x] P0 — item 4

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
  is one: a lockfile vouched that the tool does not obey, or that was read otherwise than the tool reads it. The rule (withdrawn, see the second review below): **a lockfile vouches only when it
  is, without doubt, the one that the tool obeys, read as the tool reads it; else it names nothing.**
- Ruling: of two lockfiles above a folder that say another archive of it, none vouches; an outer one outside the project's folder is not looked for — what is tested is
  that folder, and the lockfile in it is what it asks for — cost if wrong: a workspace tested by itself can be `locked` by a lockfile of its own that npm
  passes over.
- Ruling: a package that no host may be asked about is still held against the signed word that a cache has, which tells no name — the plan's own example of a
  contradiction got by with one line in `.npmrc` — cost if wrong: one more reading of the cache for each such package. Whether it should have a step at all with the network on is asked of the
  maintainer.

### The corrections of the review: rulings of the implementer (Claude, a ruling of the run, not a maintainer decision)

- Ruling: what a lockfile says to compare a package with, and what says who may be asked, are read as before, also from one that vouches for nothing; only the claim's
  `lock` is `None` — else an altered package beside an `npm-shrinkwrap.json` would no longer be `altered` — an adapter that takes one for the other.
- Ruling: `pnpm-lock.yaml` is read by a list of the forms that pnpm writes (`src/packages/npm/pnpm/shape.rs`), and one line of any other form makes all of it vouch for nothing, and
  give no name that a package has of another's (`aliases`) — what is passed over could be a key to pnpm — a lockfile written by hand, with a comment, a
  CR or a second document has no step, and links under another name in such a project are paths of nobody's.
- Ruling: an entry of `packages` that has a `name`, a `version` or an `id` of its own names nothing, nor does one of version 9 with a slash or with peers in its key, nor one
  that version 6 has twice with two hashes — pnpm takes the version from the entry before the key — none known: it writes none of these for a package of a registry.
- Ruling: a package is patched also when `patchedDependencies` has its name, whatever the version there and whatever its folder is called — a folder with a long name is cut, and
  the mark with it — another version of the same package has no step with the network off.
- Ruling: a store folder with `_patch_hash=` is not compared with the published archive any more — it is not that archive, and was `altered` when it was right — a patched
  package is `unconfirmed` and no longer `differs` where nobody is asked; where its host is, it is `differs` as before.
- Ruling: `pnpm-lock.<branch>.yaml` counts as another lockfile beside pnpm's — pnpm goes by it when it is set to (`gitBranchLockfile`) — a project that has one left has no step.
- Ruling: the engine asks an adapter which names are lockfiles of one kind (`Adapter::lockfile`), and refuses one with another of its kind beside or nearer — it holds for the
  shrinkwrap, for a branch's and for other cases at once, and an adapter that names none has no `locked` — one more method of the interface.
- Ruling: names are compared by Unicode's cases and not by those of ASCII — a Mac's disk opens `package-lock.json` under a name with a Kelvin sign or a long s, tried here — none.
- Ruling: two keys of `package-lock.json` that differ in case alone are one folder — on such a disk they are — a project with `JSONStream` and `jsonstream` side by side has no step.
- Ruling: npm's lockfile vouches for no package that came in another's archive (`inBundle`, or in one with `bundleDependencies`), nor for one in a package with a lockfile of its own
  (`hasShrinkwrap`, or an `npm-shrinkwrap.json` in it), nor for one in pnpm's store — npm takes these from elsewhere than by that entry — these have no step offline.
- Ruling: a `package-lock.json` with no `packages` above another counts as one that cannot be read — npm goes by its `dependencies`, which are not read here — none.
- Ruling: every reason a cached word gives stays, also that of a signature that holds over a hash of a kind that is not read here (`no-signature`): the same word from the network
  leaves no lockfile either — it is the last that is known of the host's word — none known.
- Ruling: a cached word that does not hold on a package that `esbuild` can have its file from still leaves that `esbuild` without an answer (`no-giver`), and not `differs` — with
  nobody asked nothing is known — none.
- Withdrawn in part, after the second review (a contradiction now goes from the one to the other): ruling: a package that may be asked about in one folder and not in another is proved apart in each — what is said of the one is asked with leave, and the other may be
  of another registry — the second stays `locked` where the first is `signed`.
- Ruling: `prove` takes the mark as `Asked::may_ask`, and the member's form is as it was: `kind=unasked` has had the name since Track 2 — none.
- Ruling: `their registry not asked, since the project's .npmrc sets another` is said for the setting `registry` alone, and not for a package whose own address is elsewhere, for
  one in pnpm's store, nor when the record has no room for all that is doubted; the adapter gives the words (`Adapter::unasked_since`) — `other-file` says only that there
  may be another registry — such a package keeps the older sentence.
- Measured: 60,000 changed lockfiles in two sets, and 24 real ones, read here and by js-yaml 4.1.0: of those that vouch, none named an archive that js-yaml does not have there, and none was
  one that js-yaml refuses (302 were, in the first set, before blocks and lists on one line were read more strictly). All 24 real ones are read by their shape.
- Measured: pnpm 10.33.0, with a registry of this machine, wrote 16 texts of `deprecated` into one lockfile, in blocks, in quotes and with escapes. Read a line at a time it names the
  hostile archive for `lodash@4.17.21`; by its shape, the good one.
- Measured: of the cases of `locks/obeyed.rs`, each that is to give no step gave one with the code of 5617740, and each that is to give one did.
- Ruling: an entry for a package's folder in other letters makes the lockfile vouch for nothing, as two that differ in case do — an outer one could say another thing of the folder so —
  none.
- Ruling: a lockfile with over 262,144 entries vouches for nothing — 32 MiB of short keys took 693 MB of memory, and 219 MB with the bound; the time grew with the size (1.5 s before,
  0.7 s after, in a release build) — a project with that many packages has no step.
- Measured: pnpm 8.15.9 wrote a lockfile of version 6.0 with an alias, peers and the same texts: it is read by its shape, with the good archive and the alias.
- Measured: 31 faults were planted one at a time. 27 made a test fail; two of the others led to a test each (`packages` twice, one beside an outer lockfile), and two showed that
  the package asked about by npm's index is always the one of the lockfile's address: the code that chose between them is gone.
- Measured: with the network off, the members of the three projects of dossier 045 are the same as with the code before these corrections, to the last character.
- Measured: the review's own probes were run again on this code: T1 to T10 give no step or the reason that was asked for, T7 with an `.npmrc` and no cached word is `locked` with the
  new sentence, T11 is as it was, and T12 is still `locked`, since nothing outside the stage is looked for.
- Ruling, of the coordinator: an outer lockfile that has the inner one's folder as a workspace, and says nothing of the package, takes its word away — npm 11.20.0, run at
  the root and in the workspace's own folder, goes by the outer one and takes the package away; pnpm 10.33.0 the same, and installs what the outer one has. One that knows nothing of the
  folder is another project's, and does not count against it.
- Ruling: a workspace is an entry of npm's lockfile for the folder, or a link to it, and one of pnpm's `importers`, in any case — one that has the same archive of the package for the
  folder (npm) or at all (pnpm) still leaves the inner one its word — a workspace that only the outer `package.json` names is not seen.
- Withdrawn with the rule, after the second review: ruling, of the coordinator: a setting by which the tool passes over its lockfile makes that one name nothing, and so do settings that cannot be read. They are not in the record.
- Withdrawn with the rule, after the second review: ruling: which settings those are goes by what the tools did here, with a lockfile that has 1.0.0 and a registry that has 2.0.0 too. npm 11.20.0, `.npmrc`: `package-lock` and `shrinkwrap`.
  pnpm 10.33.0, `.npmrc`: `lockfile`, `package-lock`, `lockfile-dir` and `shared-workspace-lockfile`; `pnpm-workspace.yaml`: `useLockfile`, `lockfileDir` and
  `sharedWorkspaceLockfile`. Left out, since pnpm still went by its lockfile: `shrinkwrap=false` in `.npmrc`; `lockfile: false` in `pnpm-workspace.yaml`; and `useLockfile` and
  `lockfileDir` under `pnpm` in `package.json` — another version can differ — a later one that reads `lockfile: false` there leaves a step that is not due.
- Withdrawn with the rule, after the second review: ruling: any value but `true` counts, `null` for one, which npm takes for false; `lockfile-dir` counts whatever it is — what npm makes of a value is not read here — a project with
  `package-lock=0` has no step, though npm goes by its lockfile.
- Withdrawn with the rule, after the second review: ruling: a setting counts for the packages below its folder, and not for those elsewhere — an example with an `.npmrc` of its own says nothing of the project — none.
- Withdrawn with the rule, after the second review: ruling: `pnpm-workspace.yaml` is not read as YAML: the name of a setting anywhere in it counts, but on a line that sets it to `true`, and any backslash does — people write comments in
  it, so by its shape hardly one would be read — a project that names one in a comment has no step.
- Observation: pnpm's hooks (`.pnpmfile.cjs`) can change its settings as it runs. They are code, and nothing here reads them.
- Measured: with these two corrections the members of the three projects are still the same to the last character, with the network off.
- Reviewed: 2a61158..8cd811a, with the security lens, on the strongest model, by a third agent. Not ready: eight findings, six of them that the tool would install
  something else than what the lockfile names.
- Ruling: **the rule that a lockfile vouches only when the tool obeys it is withdrawn.** The claim is the plan's: *`locked`: a lockfile of the commit that governs this
  folder has this archive's hash for this package.* It says nothing of what an installation would give today — to hold the other, the engine would have to be
  npm and pnpm, with their settings, hooks, manifests and versions, and the list does not close; and who writes the commit gains nothing by it, since they can name any
  archive in the lockfile that is obeyed — cost if wrong: a package can be put in the place of another by who changes the folder and not the commit, when a stale lockfile
  of the commit names that archive for that very folder. ADR-0007 and `docs/reference/verify.md` say so.
- Ruling: `locked` is decided from lockfiles alone, and never from settings, hooks or manifests — a list known not to be whole would read as whole — the readers of
  settings that were added for it go out again; cost if wrong: as above.
- Ruling: of the second review, what is mended: an entry whose address is git's or a folder's names no archive; a pnpm lockfile that has no importer for the folder, or no
  `snapshots` entry for the package, does not name it, as the lockfile itself shows; a signed word speaks against every folder whose entry has the same public address, name
  and version, and lends no step; and the depth of a line is bounded. The others are limits.

### The corrections of the second review: rulings of the implementer (Claude, a ruling of the run, not a maintainer decision)

- Finding, older than this track, mended: `npm_settings` did not see five forms by which npm 11.20.0 goes to another registry. `registry;x=…` and `registry#x=…` (a comment is cut out
  of a key), `registry[]=…`, `'["registry"]'=…` (a list of one word is that word), and `prefix=…`, below which npm reads another file with settings. And a key
  with a variable or an escape, as `${X}=…`, was told as `unread` and the package was asked about at npm all the same. In each, a name could be told to npm that is of another registry.
- Ruling: settings that cannot be read (`unread`) keep npm from being asked as another registry does, also when a mask took the `.npmrc` away — what is not read could name one — who masks
  `.npmrc`, which holds tokens, has `locked` where there was `signed`, unless npm's cache has it that npm gave the archive.
- Ruling: blanks, quotes and brackets are left out of a key wherever they are, and a section is not looked at, so that a line npm does not go by can count — more is seen than npm sees, never less
  — `[x]` with `registry=` below it keeps npm from being asked.
- Ruling: `prefix` is told as `other-file`; no word is added to the record — it leads to a file with settings, as that word says — none.
- Ruling: `@scope:registry` stays without a mark — npm 11.20.0 asks the public registry for a package that the lockfile has at its address, also with `scope` set, tried with a registry of
  this machine — none known.
- Measured: 430,000 made-up `.npmrc` files, no two alike in a set, read here and by npm's `ini` 6.0.0 with its variables: of those that set another registry, a proxy, a certificate or another file, the only ones not seen set
  `null` below a key with a dot (`registry.=null`), which gives an object and no address, or the public address, or a value that npm takes for true, with one quote too many.
- Ruling: the addresses of an archive are: none; `file:` with an end `.tgz`, `.tar.gz` or `.tar` in any case; `http://` and `https://` in lowercase, with a plain host in lowercase, a port or none, no user,
  no step that goes up, and the path of a file, with any end, since GitHub's own registry gives none. At `github.com`, `bitbucket.org`, `gitlab.com`, `gist.github.com` and `git.sr.ht` only the paths
  that `hosted-git-info` does not take for a repository — what can be read in two ways is not taken for an archive — an entry with a user in its address, or a host in capitals, has no step.
- Measured: 530,000 made-up addresses, given to `npm-package-arg` as npm does, as `name@address`: none that is taken here is git's, a folder's or refused there.
- Ruling: a package of pnpm's lockfile is named only below a folder that is an importer as it is written, not in other letters; and a lockfile has as many importers and snapshots as it has
  packages at the most (262,144) — a disk that tells case apart has two folders there, and each costs more than its line — none known.
- Ruling: only what `lock` says goes by importers and snapshots; what the lockfile gives to compare with, and who may be asked, are read as before — else an altered package would no longer be
  `altered` — none.
- Observation: pnpm 10.33.0 writes no importer `.` for a workspace whose root has no `package.json`, and keeps the packages in `node_modules/.pnpm` at that root. By the rule on importers
  none of them had a step with the network off. Mended by the ruling below.
- Ruling: how "the same public address" is told: the member of a package that no host may be asked about (`kind=unasked` or `kind=unconfirmed`) has `address=host` when the lockfile has that very package at
  its host's own address (`Claim::at_host`). On any other kind, or with another value, the member is not read — it is under the run's identifier, as the list of doubts is not, and that list can
  be cut — a project that leaves the address out has the answer it had before; pnpm's lockfile has no addresses, so its packages have no such word.
- Ruling: `verify` takes from that word only what is against the package: `differs`, and, where the signed archive could not be had, no step (`no-archive`), as with a word in the cache. A package
  that is as the signed archive stays `unasked` — nobody was asked about that folder — none.
- Ruling: the same holds when the signed word is in the cache and its archive is not: what was fetched for the folder that may be asked about speaks against the other, and one that is that archive
  stays `no-archive` — a word at hand in the cache hid what the same answer without it would tell — none.
- Ruling: a package that was not compared (`kind=unconfirmed`) is held against the word too, one in the cache included, and is then counted as `contradicted` and not as `none`. But not
  `esbuild`: it takes a file of another package, and where nobody may be asked about that one nothing tells whether it did — such an `esbuild` stays without a step, never `verified`.
- Ruling: a word in the cache still speaks for and against each package that nobody may be asked about, whatever its address — it was so, and ADR-0007 says so — a package of another
  registry that has the name and version of a public one is `differs` when npm's cache has the public word.
- Ruling: 64 levels are the outermost map and all that is in it, and the same bound holds for maps and lists on one line — one count — none: pnpm writes some six.
- Measured: the project with pnpm still has 8 packages `locked` with the network off, and none is lost. All members of the three projects, clean and altered, are the same as with the code before, to the
  last character, and so are the steps, with the network and without.
- Measured: 15 faults were planted one at a time in a copy of this code, in each of these corrections, and each made a test fail.
- Ruling, of the coordinator: a lockfile of pnpm's that has any importer names the packages of its own folder too, whether it has `.` or not — the store is beside it; a folder below it that
  is no importer stays refused — none known. Seen with pnpm 10.33.0: a workspace whose root has no `package.json` has the importer `sub` alone, its packages in the root's
  `node_modules/.pnpm`, and `--frozen-lockfile` installs by it.
- Ruling, of the coordinator, told to the maintainer: a masked `.npmrc` keeps npm from being asked — what it says is not known, and it could name a private registry — signatures for who masks their
  tokens, where npm's cache does not have it that npm gave the archive.
- Ruling, of the coordinator: a field of an entry of `package-lock.json` that is read as a flag is read as yes or no, and nothing in it is kept — a list there cost some 17 times its size — none.
- Ruling: `link` stays a yes or no that has to be one, or the lockfile is not read, as before — it holds nothing already — none.
- Measured: a run composed over a `package-lock.json` of 32 MiB, peak memory of the whole test, debug build. A list in `inBundle`, `bundleDependencies` or `hasShrinkwrap`: 657 to 658 MB before,
  121 MB after, which is what the same bytes take in a field that is not read. The four fields that are texts hold their text once, and are as before: 254 MB for a `name` or a `version` of 32 MiB, of
  which a claim makes some copies, and 154 MB for `resolved` and `integrity`.
- Reviewed: 8cd811a..6bb5821, with the security lens, on the strongest model, by a fourth agent, with what counts as a finding said before: ready with fixes. d141be2 has
  them, but for two: one is a ruling below, one is deferred. No step that is not due, no name told, no cost without bound.
- Ruling: an `esbuild` from npm whose package for the machine is from another registry stays `differs`, and `docs/reference/verify.md` says so — the narrow mend, to call it
  unknown only when that package is as the archive of the commit's lockfile, keeps out who changes the folder alone, and still lets a hostile commit turn a change that
  is known into `unconfirmed` — cost if wrong: a right project with that mixture differs with the network on.
- Deferred minor: that narrow mend of `esbuild`.
- Deferred minor: an outer lockfile that has the inner one's folder only as a link, with the link itself not in the project's files, does not keep the inner one from naming
  its packages. npm writes both entries, so it takes a lockfile written by hand. The claim holds: a lockfile of the commit has the hash.
- Observation: the acceptance, on the last build. A clean clone of a real project installed by `npm ci` with a cache of its own, 176 packages: with the network off
  `verified, packages: 176 npm locked, their signatures not asked`; with it `176 npm signed`; a byte more in a package `differs`, 1 contradicted and 175 locked; a
  lockfile that is not the commit's `differs`, with no step for any. The status keeps the answer that asked before a later one that did not.
- Observation: `cargo test --workspace`: 568 passed, 0 failed, 0 ignored. With `--features integration`, without `container_service`: 443 passed; two that measure the free
  space of the whole disk failed as another session built, and pass alone. The Swift tests of the binding and of the app pass, and the core builds for Linux. The three
  real projects of dossier 045 have the answers they had with the network; with it off 8, 75 and 2 more of their packages have a step.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
