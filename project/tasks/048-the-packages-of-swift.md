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

# Task: the packages of Swift

| Field | Value |
|---|---|
| Status | Done |
| Created | 2026-12-27 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-010](../plans/010-an-engine-for-installed-packages.md), Track 4 |

---

## Context

SwiftPM makes a clone of each dependency in `.build/checkouts/`, at the commit that `Package.resolved` names. A package is so a folder of a commit, and no archive. `git-commit` says that
the folder is that commit's; `published` that the repository's address has it under the version's tag, now.

Done means the plan's Track 4: a clean clone of a public Swift project with its packages resolved is `verified` with the network off as `git-commit`, and with it as `published`; no
address that SwiftPM has not used is asked; a tag that now leads to another commit is `differs`; a file changed, added and removed in a package, another commit under the same
version, a clone whose `.git` has a setting of its own and a `Package.resolved` that is not the commit's are each told; and the battery passes.

The gate is that of [045](./045-the-engine-with-npm-and-pnpm.md). The contracts of 045, 046 and [047](./047-the-crates-of-cargo.md) bind, with what is a limit there.

## Measured

A small program with one dependency, in a container with Swift 6.4.4 and no network. What was taken out of `.build` before `swift build --disable-automatic-resolution`:

| Left in `.build` | |
|---|---|
| all that `swift package resolve` writes | builds |
| without `repositories/` | builds |
| and without the `.git` of each checkout | builds |
| and without `artifacts/`, `CACHEDIR.TAG` and `.buildSystem_debug`: `checkouts/` and `workspace-state.json` alone | builds |
| and without `workspace-state.json` | fails: it goes to fetch |

The same with plain `swift build` and plain `swift test`, whole and without `repositories/` and each `.git`: they pass for three packages, one of them another's, with a test; and for `swift-syntax` 604.0.0 with a macro and a
build plugin of the project's own, which took 28 s and 4,079 MiB of memory.

Not measured: the native backend, a package that brings a compiled library, a plugin that runs git. Where a package uses `swift-syntax`, SwiftPM on a Mac also writes `prebuilts/`, for the library compiled for macOS, and
`workspace-state.json` has a list for it. Nothing vouches for it, so such a run is `unconfirmed`; `--disable-experimental-prebuilts` leaves it out.

- The `.git` of a checkout names the folder of its objects by its whole path on the machine that resolved, so in a container it is broken anyway.
- SwiftPM's cache of this user, `~/Library/Caches/org.swift.swiftpm/repositories/`, has a bare repository for each address, `<last step of the address, without .git>-<8 hex>`, whose `config` has that
  address as `remote.origin.url`. Its objects are in packs and by themselves.
- `https://<host>/<path>/info/refs?service=git-upload-pack` answers 200 with the references of a repository in lines with their length, also for an address without `.git`: 6 and 52 KB for two of them.

## The contract

### The engine

A commit of its own, before the adapter, as in Track 3. Nothing of it names Swift.

- **A commit is read from a bare repository** in one of the caches (`src/repo.rs`), with the bounds and the hashing that a project's has, and no setting of it obeyed. `Reference::Commit` names the
  repository's folder and the commit. A repository of SHA-256 or with reftables gives nothing.
- **A folder is compared with the commit's tree** by its hash, and where that differs by the trees, file by file, so that `alteredList` says which. What `Project::nested` names is no part of it.
- **A submodule** in that tree cannot be compared: SwiftPM puts its files there, and the commit has only its name. A package with one has no step, and is `altered` only by what differs elsewhere.
- **`git-commit`** is the word for a package that is as the commit which the lockfile of the project's commit names, where a `locked` one is as an archive. The adapter's manager says which of the two its lockfile gives.
  The rules are those of `locked`: the same lockfile, no contradiction, and only where no host was asked or none answered.
- **A host's word can name a commit.** The package is `published` when what it had is that commit's folder, read from the same bare repository, and contradicted when it is another's, also when
  the commit named now is not in the cache: the one the package is as is then another.
- An address can have the one query `service=git-upload-pack`, and no other.

### The adapter (`src/packages/swift.rs`)

- **Where packages are.** The folders right in the `checkouts` of a folder of SwiftPM's: one whose `checkouts` has a package that its lockfile names, whatever the name of the folder, or the `.build` right beside a
  `Package.swift`. In any other folder the names of SwiftPM's files say nothing, and they are files like any other. One in the `checkouts` of another is of the package that it is in; beside that `checkouts` it
  is one of its own.
- **The lockfile** is the nearest `Package.resolved` above, versions 1 to 3, read as JSON with no key twice. A pin of the kind `remoteSourceControl` with an address and a full commit names a package; any other names nothing.
- **What a folder is**: the package of the one pin whose address ends in the folder's name, without `.git`, as SwiftPM names it. The manifest is a program and is not read. None, or two: nothing.
- **Its name** is the host and the path of the address without `.git`, `github.com/apple/swift-collections`, and its version that of the pin. One pinned to a branch or a commit alone has no version, and nobody is
  asked about it.
- **What a build does not need is left out of the stage**, so that a plain project can be `verified` as SwiftPM leaves it: the `.git` right in a folder of `checkouts` that is recognised as a package, and the `repositories`
  beside that `checkouts` when it has only bare repositories, each in a folder `<name>-<8 hex>`. They go by two globs for each folder of SwiftPM's, `checkouts/*/.git` and `repositories` below its escaped path, and a glob
  counts only when all that it takes in the whole project is what is meant: with one `.git` more, or one that is no plain folder, every `.git` stays. They stay in the project, which nothing writes to. The record says how many were left out, and so does the first line of `verify`. A file at one of those paths that
  the commit tracks is a file that differs.
- **Where one is there all the same**, as in a folder that is no package's, it is a file like any other and leaves the run `unconfirmed`: a setting in it can start a program as git runs there. So do `artifacts` and
  whatever a build left.
- **`workspace-state.json`** is the tool's own work when it says no more than `Package.resolved` does: read whole, every object a JSON object and no list of its values, every key known, each dependency one of the pins with the same address, commit, version and
  folder, no artifact, no prebuilt, nothing edited. Anything else in it and it is a file like any other.
- **The commit** is in SwiftPM's cache of this user, in the repository whose `remote.origin.url` is the pin's address, with `.git` at the end or without.
- **Who may be asked**: the host of that address, over HTTPS, and only when that repository is there: SwiftPM asked it before. An address with a port, a user or another scheme is not asked.
- **The word**: the commit of the version's tag, `1.2.3` or `v1.2.3`, or `1.2` for `1.2.0`, the peeled one of an annotated tag; SwiftPM takes the most specific and the one without `v` first, and so does this. Another answer, or one
  with that reference twice, names nothing.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The engine: bare repositories, folders of a commit, `git-commit`, a host's commit | M |
| 2 | P0 | What a build does not need is left out of the stage; the adapter and the battery on it | M |
| 3 | P0 | The trial on a public project, the security review, the documents | M |

## Implementation order

- [x] P0 — item 1
- [x] P0 — item 2
- [x] P0 — item 3

## The trial

Clean clones of two public projects, resolved with `--disable-experimental-prebuilts` and run in a container with no network:

| Project | Packages | Offline | With the network |
|---|---|---|---|
| huggingface/swift-jinja | 1 | `verified`, `git-commit` | `verified`, `published` |
| huggingface/swift-huggingface | 25 | `verified`, 25 `git-commit` | `verified`, 25 `published` |

In the first, a file of the package changed, added and removed are `differs`, and so is a `Package.resolved` that is not the commit's or names another commit. A setting in the clone's `.git` is left out and counted. One file more in `.build` is
`unconfirmed`. A tag that moved, and an address that SwiftPM has not used, were tried with a made-up host alone.

## Surprises & Discoveries

- Observation: a build of a larger project was still going after ten minutes in a container with 6 processors. The trials use a small one.
- Ruling (the implementer of item 1): a submodule is told in the record as `esbuild` with another's file is: the package is `claimed` or `unconfirmed` in the list and never counted as altered, and `alteredList` has its folder with each submodule, whose `original` is `swh:1:rev:<commit>`. `verify` goes by that prefix — the list of a run has no word for it, a new one is a change of `src/compose.rs` and `crates/core`, and a comparison with nobody asked has no commit to look in — who reads `alteredList` finds a package that is not altered, as before with `esbuild`; where the lists had no room for it the reason is the general one. No step hangs on it.
- Ruling (the implementer of item 1): a file or a link at the path of a submodule is a difference, and a missing folder there is none — a repository can be put in a folder alone, and git leaves an empty one or, by hand, none — none known.
- Ruling (the implementer of item 1): a folder with another hash than the commit's tree has no answer when the trees cannot be read or are over the bounds, where it was `altered` before — it can differ by a submodule alone — an altered package is untold where the cache's repository is broken; the run is then `unconfirmed`.
- Ruling (the implementer of item 1): the bounds of a commit's trees are 100,000 entries, 64 steps, 4,096 bytes for a path and 32 MiB for all, those of an archive; a package whose hash is right is not walked as the run starts — a stage has no deeper folder — a larger package has no step once its host names its commit.
- Ruling (the implementer of item 1): the reading of the caches' repositories has 30 s for a run, all together, and out of time there is no list, as for the project's own — a list that depended on the time would tell the same files apart — a slow cache costs a run its list. In a comparison they have the time of the archives, and what was not read is `not-read`.
- Ruling (the implementer of item 1): a panic of the code that reads packs is caught at each reading, and says that the commit cannot be read — a cache can be broken, and a panic would lose the list of the run or end `verify` — none.
- Ruling (the implementer of item 1): a repository with a `reftable` in it is refused though its objects could be read, and one of SHA-256 is not looked for: no object of it has a name that is asked for — the contract says that both give nothing — a cache in the new form gives no step until it is read.
- Ruling (the implementer of item 1): `cached_as` serves for a commit as it does for an archive: the one the cache has under the version's tag, that `Files::reference` reads. A package as that one, whose host names another now, is contradicted, also when the other is not in the cache — two commits can have one tree, and then this is a false `differs`; it is `published` when the other is in the cache. A tag that the cache does not have leaves `no-archive`.
- Ruling (the implementer of item 1): a host that names a commit with a submodule speaks for no package, and against one that is as the cache's tag only when that one's commit differs from it elsewhere than in the submodule — else the package can be as both: git left the folder of the submodule empty, or the files were in the repository before — a tag moved between two such commits is untold.
- Ruling (the implementer of item 1): a package with a submodule gives way to an altered package of another manager in it, as one that its host can be asked about does — nothing was compared in the submodule, and what speaks against the inner one went untold — where the inner one is in the commit's own files it is told too.
- Ruling (the implementer of item 1): `src/packages/archive.rs`, which the brief does not name, has one more arm in the choice of a hasher: an archive has no hash that is a commit — `Hash::Commit` is matched there — none.
- Observation: the record does not have the commit that the lockfile named. So a package as that commit, where the host names one that is not in the cache and the cache has no tag of the version, is `no-archive` and not contradicted.
- Observation: read by this engine, the newest tag of 20 of the 21 repositories in SwiftPM's cache of this machine has the tree that git says, each in under 55 ms in a debug build; `mlx-swift` has a submodule.
- Observation: git can write other bytes into a checkout than the commit has (`eol`, `ident`, a filter as LFS has). Such a package would be `altered`; it was not tried.
- Ruling (the implementer of item 1): a lock whose hash is of another kind than `Adapter::locks_commits` says names nothing — the word of the step is chosen by the manager, and an archive must not be called `git-commit` — none.
- Ruling (the implementer of item 1): the sentences of a manager of commits are those of the others with `commit` for `archive` and `host` for `registry` — it has neither — the words in the report, `no-archive` among them, are the same for all.
- Ruling (the implementer of item 1): the body of an answer is handed on without the line end that `curl` was told to write after it, and each byte that is no UTF-8 is one `?`, where a run of them was one — a line with its length would not be found again — none for npm and cargo, whose answers are JSON.
- Ruling (the implementer of item 1): a loose object cut in its checksum alone counts, since its content has the hash — git refuses it — none.
- Ruling (the implementer of item 2, phase A): an adapter answers with `Adapter::unneeded`, a trait of its own with the `checkouts` that a path would go with (`top_of`) and the masks of one `checkouts`, each with the folders that are meant by it (`of`) — the count needs the place alone, and with no adapter that has one the project is not walked — none.
- Ruling (the implementer of item 2, phase A): the count goes by the place, beside or in a `checkouts` that the stage has or a mask removed, in a folder of packages or below a lockfile that a mask removed — a mask can take that lockfile out, and what was left out would go untold — a path that a mask of the user's took out at such a place counts also when its folder is no package.
- Ruling (the implementer of item 2, phase A): a bound met, a folder that cannot be read, one over 64 steps deep or on another disk leaves nothing out of the whole project, and not of that place alone — with one mask a stage is refused where there is such a folder, and with none it is not — such a project as SwiftPM leaves it is `unconfirmed`. A lockfile that does not read counts for its own place alone.
- Ruling (the implementer of item 2, phase A): the bounds are 1,000,000 entries, 64 MiB of paths, 64 MiB read, 5 s, and 384 MiB for the globs times the bytes of all paths — the first two are those of the stage, and each glob is held against every path of the stage — a project with four or more folders of SwiftPM's and very many files can be `unconfirmed`; so is a large one on a slow disk, by the time it took. How many packages there are is no bound.
- Ruling (the implementer of item 2, phase A): what is right in a folder whose owner cannot write in it, or that has a flag against that, stays — it could not be taken out of the copy, and the stage would be refused — with one clone made so, the `.git` of every clone beside it stays too, and the run is `unconfirmed`.
- Ruling (the implementer of item 2, phase A): only a folder is left out; a file or a link at such a path stays — SwiftPM makes folders, and a link leads elsewhere — with one such `.git` that of every clone beside it stays too, and the run is `unconfirmed`.
- Ruling (the implementer of item 2, phase A): what is left out is of the outermost folder of packages alone, and of none in a folder of packages of another manager — what is in a package is of it, and to take it out would alter it — a Swift project in `node_modules` is as before. Packages are compared in an inner folder of SwiftPM's too, when it is not in the `checkouts` of the outer one.
- Ruling (the implementer of item 2, phase A): masks are matched without regard to the case of ASCII letters, so on a disk that tells `.git` from `.GIT` one path would take out both; where the project has both, nothing goes by that glob — one of them was not looked at — none.
- Ruling (the implementer of item 2, phase A): the walk has its own `openat` and `fstatat` in `src/packages/left_out.rs` — those of `src/stage.rs` are private to it, and only three lines there were this item's — some thirty lines twice.
- Ruling (the implementer of item 2, phase A): the made-up adapter is asked for what is left out only by the tests that say so — `ALL` is what a stage goes by, and it is not in it — none.
- Observation: the look at this repository, 40,574 entries, takes 0.3 to 0.45 s in a debug build. It is not in `stageMs`, which starts after it.
- Observation: a commit that has a `.git` in a folder, made by hand, is `differs` when that `.git` is left out, by the folder above it: such a tree is not read as one.
- Ruling: the count in the record is `unneeded` — the status shows of a manager only what has one short word for a name, and `leftOut` would have been dropped and the entry marked as cut — none.
- Observation: a manager with no package, nothing loose and no link is not in the record, and its count goes with it. So where the policy's own `masks` take out all of `checkouts`, the `repositories` left out beside it are not told.
- Observation: `packages_found` in `src/stage.rs` drops a manager with no package, nothing loose and no link, and its count with it: when a mask of the user's takes out `checkouts` whole, `repositories` is left out and nobody is told.
- Observation: three things are covered by no test of the plain suite: that the case is looked at in a real stage, which needs a disk that tells it apart; the line in `create_masked_on_image`, which needs a disk image; and that a pipe put in the place of a lockfile after the walk is not waited for.
- Ruling (the implementer of item 2, phase A): the time and the number of paths are looked at after each `checkouts`, and no file is opened once the time is out — a project can have as many `checkouts` as entries, and all were asked about before — none.
- Ruling (the implementer of item 2, phase A): an adapter reads a lockfile into what it needs of it and lets go of each value that is no pin; the made-up one does — with every value of the file held, one of 1 MiB with `{"":0}` 150,000 times took 103 MiB for three clones and 342 MB for 64 readings; the engine bounds the bytes that are read and cannot bound what an adapter makes of them — the adapter of Swift has to do the same for `Package.resolved` and `workspace-state.json`, and have the same test.
- Observation: the peak of the look alone, optimised, in a process of its own (`/usr/bin/time -l`, peak footprint; an empty project has 2 MB): a lockfile of 1 MiB of 255-byte names 7 MB, of small values 5 MB; within the 5 s, 990,000 folders in one `checkouts` 45 MB, 495,000 `checkouts` 28 MB, and 64 MiB of long paths 131 MB. With 60 s in the place of 5, the first two of those are 342 and 322 MB: that is what the bound on entries lets through where a disk is fast enough. A plain stage of the long paths, with nothing left out, has 122 MB.
- Observation: the names of one folder are listed whole before any is counted (`list_names` in `crates/core/src/dirs.rs`), here as in the stage: a folder with many millions of entries is over the bound on entries by its names.
- Ruling (the implementer of item 2, phase B): the outermost folder of packages is the one that has `checkouts` in it, `.build` as a rule, and not `checkouts` — what the tool leaves beside `checkouts` is its own work only below that folder, and the lockfile that governs is then above `.build` — a `Package.resolved` in `.build` governs nothing and is a file more; a `checkouts` right in the project's own folder is no folder of packages.
- Ruling (the implementer of item 2, phase B): each folder in `checkouts` is a package, also one that no pin or two name: it has then no name, is `unconfirmed` and has a doubt, that it is not in the lockfile or that it is there at an address that is not read — a reader sees which one it is — none.
- Ruling (the implementer of item 2, phase B): a name is matched to the letter, and two pins whose last step differs by case alone name nothing — a disk can have one folder for both, and SwiftPM takes no such lockfile — a folder that somebody renamed by case is `unconfirmed`.
- Ruling (the implementer of item 2, phase B): what a package says it is, is what its pin says — its manifest is a program — nobody is told when a manifest has another name.
- Ruling (the implementer of item 2, phase B): a package at a branch or at a commit has that commit for its version, `github.com/a/b@<40 hex>`, can be `git-commit`, and is never asked about — a step needs a name and a version — none.
- Ruling (the implementer of item 2, phase B): an address is `https://`, a host in lowercase with a dot, and plain steps, with no `%`, `@`, port, query or slash at its end, and no second `.git` — of any other it is not sure how SwiftPM's rule for its cache reads it — those packages are `unconfirmed`.
- Ruling (the implementer of item 2, phase B): a pin of the versions 2 and 3 counts only when its `identity` is the last step of its address, in any case — SwiftPM makes it so, and else one of the two is another package — a mirror that changes the last step leaves its package `unconfirmed`.
- Ruling (the implementer of item 2, phase B): in `Package.resolved` a key that is not known is passed over, also when it is there twice; one that is read is there once — SwiftPM passes them over too — none.
- Ruling (the implementer of item 2, phase B): `workspace-state.json` of the versions 5, 6 and 7 is taken: by the source of 6.4.4 they have the same packages, and differ in what else there is, which has to be empty; `name` has to be the last step of the address — a tool can go by it — with a name given in an old manifest the file is one like any other.
- Ruling (the implementer of item 2, phase B): the settings of a repository in the cache are taken only as lines of git's own form; a comment, a quoted value, a second `origin`, any other remote, `include` or `url` in them and it is no evidence — each can change what the address is — a cache that somebody edited gives no step.
- Ruling (the implementer of item 2, phase B): the host is asked at the address that the cache's repository has, with `.git` or without, so `Host::word_at` is given the caches — the name of a package has no `.git`, and a host can redirect the one to the other — a cache deleted since asks without `.git`.
- Ruling (the implementer of item 2, phase B): a tag for a version of Swift, as `1.0.0@swift-5`, takes the word away only when it is of this version, and so does a tag that differs by what follows a `+` alone, which SwiftPM's comparison passes over; and a tag as `01.0.0`, which SwiftPM reads as `1.0.0`, is not looked for — which toolchain chose is not known — a package whose only tag is so has no word of its host.
- Ruling (the implementer of item 2, phase B): a package has its host's name in the record (`ref:pkg:swift/…`) only when the cache has the version's tag at that commit — only then the host gave it by that name — else it is told as `intact`.
- Ruling (the implementer of item 2, phase B): the engine takes an empty folder for the tool's own work when an adapter says so: `artifacts`, and `checkouts` and `repositories` of a project with no package — an empty folder has nothing, by the whole stage and not by what the adapter sees — an adapter that names one wrongly hides that it is there.
- Ruling (the implementer of item 2, phase B): what a build leaves (`debug`, `out`, `*.build`, `.lock`, `prebuilts`) is not recognised — nothing vouches for what was compiled, and it runs — a run that starts with a finished build in `.build` is `unconfirmed`.
- Ruling (the implementer of item 2, phase B): `verify` says of a path that was not left out only what the record shows: that no lockfile names the package, or else what can be, and claims none of it: that the project is too large or too slow to look through, or that something there is not as its package manager leaves it — a folder in `checkouts` that was taken as one member tells nothing.
- Observation: of the two made projects with real packages (`swift package resolve` of 6.4.4), one and three packages, each is `verified` offline as `git-commit`. That trial found a byte that was wrong in the text of `CACHEDIR.TAG`, which the tests with our own fixture did not: the texts are now held against git's hashes of the real files.
- Observation: the references of the 21 repositories in SwiftPM's cache of this machine, as a host lists them, are 0.5 to 55 KB, and 381 KB for `swift-syntax` with 5,016 of them. The bound of an answer, 16 MiB, has room for some 250,000 references of a pull request each.
- Observation: each reader of `Cargo.lock`, `.cargo-checksum.json`, `Cargo.toml`, the index's lines, `Package.resolved`, `workspace-state.json`, the references and the settings of a repository takes under 40 MiB and 0.3 s for 2 MB of a long key, of many short ones, of both and of lists in lists, in a debug build; 3,000 packages take 14 MiB and 1.3 s.
- Ruling (the implementer of item 2, phase B): a path that a mask took out is counted when the stage has the `checkouts` it goes with in a folder of packages, or when a mask took that out too and there is, or a mask took out, a lockfile of the manager above it — a project can have folders with these names, and with no lockfile nothing of ours is left out — in a project with a file named `Package.resolved`, a user who masks a `checkouts` and a `repositories` of the project's own is told of the second.
- Ruling (the implementer of item 2, phase B): the sentences of a manager of commits speak of the hosts of its packages — each address has its own — none.
- Observation: a crate's list of cargo's in `.build/artifacts/x` made that folder look empty to the adapter of Swift, and a file in it went untold in a run that was `verified`. It was found in a review of this phase before it was handed over, and has a test in both orders.
- Observation: read by this adapter, a real answer of GitHub's for `swift-collections`, with 805 references, has for each of the 37 tags in SwiftPM's cache the commit that git says.
- Ruling: `.build/.lock` is SwiftPM's own when it is the number of a process and nothing else — the first trial on a public project had one, which SwiftPM 6.4.4 writes when a command of its works there, and was `unconfirmed` by it alone — none: the number is not told.
- Ruling: the repository in the cache can be of the pin's address with `.git` or without — SwiftPM keeps one for both, and in the second public project one package of 25 had the other form and no proof by that alone. The host is asked at the address SwiftPM used — where a host has two repositories by the two forms, it is the one SwiftPM took the files from.
- Ruling: a host of git that answers 401 has given no answer, and the lockfile can stand in for it — GitHub and GitLab say so of a private repository and of one that is not there, asked without a credential, and one private dependency would leave every project `unconfirmed` with the network on and `verified` with it off — a repository that was deleted is `git-commit`, which it is. npm's and crates.io's 401 is a refusal, as before.
- Ruling (the implementer of the review of the engine): a commit with a name that is no text cannot be read, also where the clone lacks that file — no stage has such a name — a package that differs by such a file alone has no step, and is not told as altered.
- Observation: `src/compose.rs` and `src/packages/archive.rs` hold names as text only when they are UTF-8. A path that `verify` shows with a mark in the place of what is no text is held against no package's.
- Ruling (the implementer of the review of the engine): the settings of a repository in the cache have the sections `core` and `remote "origin"` alone, each once — all 21 of this user's have these and no other — one where a git of SwiftPM's writes another, as `extensions`, gives no step until it is known here.
- Ruling (the implementer of the review of the engine): `origin` has the keys `url`, `fetch`, `mirror` and `tagOpt` alone — the 21 have these four; `vcs` and `proxy` have git ask by another program or another way — as above.
- Ruling (the implementer of the review of the engine): `packed-refs` is read to its end, whatever was found, up to 1 GiB, and past that it is not read at all — nothing of it is held, so the time is what bounds it, and what is past a bound cannot be told as not there — a very large one costs time that is bounded, by that of a run for its caches.
- Ruling (the implementer of the review of the engine): a file of references that is a link, or a folder of them that is one, is there and is not read; a folder where a reference could be is none — git leaves the empty ones — a repository made by hand with links gives no step.
- Ruling (the implementer of the review of the engine): a name asked of a project's repository, as `main`, still goes past a tag that is there and names no object, to the branch, as git does; where `packed-refs` cannot be read whole there is no answer — it is not known that there is no tag — none for a file that git writes.
- Ruling (the implementer of the review of the engine): an object of a repository in a cache has at most 2 MiB, where a project's has 32 — it is held up to three times while it is read, for eight packages at once; the largest commit in this user's cache has 95 KB and the largest tree 19. A lock on the large ones would have kept them all readable, one at a time, and one alone takes over 64 MiB — a package with some 45,000 files right in one folder, or a commit message of 2 MiB, has no step.
- Ruling (the implementer of the review of the engine): one run of `curl` has the addresses of one host alone, and up to 32 run at once — so a host takes only its own time while there are not more than 32 parts, at most eight for each host — with more hosts than that some wait for others. One host alone is asked as before.
- Ruling (the implementer of the review of the engine): an address that there was no time for is asked once more with those whose connection broke, when they are few — it can have its answer then — none.
- Observation: optimised, for eight packages at once: 64 MiB of references each take 3 MiB of memory and 1 s of processor; a tree over the bound of an object 37 MiB, and one at it with a single long name 43. Past the deadline references are read for less than 1 ms. Many files take more than that: 60,000 in each commit 165 MiB, and 98,000 196, by the lists that are compared. The bound of 100,000 entries is what limits it.
- Ruling (the implementer of the review of the engine): the name of a reference is compared by its bytes, and of what is around it only ASCII spaces and line ends are taken off — git allows other spaces in a name, and such a one is another name — none.
- Ruling: a project that changes between the look and the copy can be refused, by a folder that was made too deep or shut in that time — `src/stage.rs` refuses what it cannot take out, for every mask, and a second look would have the same gap — nothing is hidden by it: what a glob takes is counted, and the next run is as it should be.
- Ruling (the implementer of the review of the adapter): a folder is SwiftPM's by a package that its lockfile names, or as the `.build` beside a `Package.swift`, and `workspace-state.json` is no sign of one — the project writes that file, and a package is compared whether it is there or not — a folder of the project's own named `checkouts` with a folder named as a package of the lockfile is held against that package.
- Ruling (the implementer of the review of the adapter): where a lockfile above any folder with a `checkouts` is past a bound, the list of the run fails, though it is not known whether the folder is SwiftPM's — what the lockfile names is not known, and to pass over the folder would tell of no contradiction — a project with a `Package.resolved` over 8 MiB, or over 64 of them, above folders named `checkouts` has no list.
- Ruling (the implementer of the review of the adapter): the bound on the globs times the bytes of all paths is 384 MiB, where 512 were the most it could be — near 512 a stage took 2.1 s more, and 2 is the most — a project between the two is `unconfirmed`.
- Ruling (the implementer of the review of the adapter): an adapter says a glob as the folder above, to the letter, and the rest — so the engine escapes the first and no adapter can forget to — none.
- Ruling (the implementer of the review of the adapter): the look holds a pipe or a socket for a link, neither a file nor a folder — a mask takes one as it takes any other, so it has to be among what a glob is held against — none.
- Ruling (the implementer of the review of the adapter): a `repositories` with nothing in it goes too, with a package beside it — each entry in it is as it should be, and there is nothing to hide — none.
- Ruling (the implementer of the review of the adapter): where a folder is SwiftPM's by its lockfile alone and the spec writes another lockfile in the place of that one, what was left out is not counted — nothing in the stage says then that the folder is SwiftPM's — such a run is `differs`, or `unconfirmed` where the commit has no lockfile. Only a spec that writes the commit's own lockfile, over a changed one of the project, can be `verified` with nothing told of the `.git` folders.
- Observation: `Repo::tree_within` in `src/compose.rs` gives the answer that the listing of the whole tree gave, a commit that cannot be read: the names of a tree are never longer than the paths that are counted after. What changes is what is held on the way there, so no test of an answer can tell the two apart.
- Observation: optimised, a stage with what is left out beside one with nothing left out: three folders of 250 letters with 250 clones and 40,000 files, 1.0 and 0.5 s; 55 such folders with 250 clones and 3,500 files, 0.8 and 0.2 s; a public project with 25 packages, 0.4 and 0.2 s, of which the look takes 0.07. Just under the bound of the globs, with four and ten folders of SwiftPM's below one long path, it takes 1.5 to 1.8 s more. On a disk image each glob is held against the paths twice, which was not measured. To count 40,000 paths that a mask took out is a part of 0.3 s of hashing.
- Ruling: `Adapter::tops` fails where a lockfile that it needs is past a bound, and there is no list of the run — with no folder in its place nobody would be told of what is in them — a dependency of any manager that has a `checkouts` below such a lockfile leaves the project with no list.
- Ruling: a reference in a cache is the one with that very name also on a disk that takes other letters for it — `V1.0.0` is no tag of SwiftPM's for `1.0.0` — none.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
