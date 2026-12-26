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

# Task: the crates of cargo

| Field | Value |
|---|---|
| Status | Done |
| Created | 2026-12-26 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-010](../plans/010-an-engine-for-installed-packages.md), Track 3 |

---

## Context

A Rust project keeps its crates in its folder by `cargo vendor`. Each is compared with its `.crate` from cargo's own cache, whose hash is that of `Cargo.lock`:
`locked`. When cargo's cached index of crates.io shows that cargo asked it for the crate before, `verify` asks it again: `published`.

Done means the plan's Track 3: a clean clone of a public Rust project with its crates vendored, and cargo told so with `--config`, is `verified` with the network off as
`locked`, and with it as `published`; a crate that is not in cargo's index of crates.io is never asked about; one byte changed in a crate, a file more, a file less, another
version under the same name, a changed `.cargo-checksum.json` and a `Cargo.lock` that is not the commit's are each told; and the battery passes.

By the plan's own criterion the adapter is a module, its tests, one line in the list and documents. The step `published` is not the adapter's: the engine
lacked it, and it comes in a commit of its own, before.

The gate is that of [045](./045-the-engine-with-npm-and-pnpm.md). The contracts of 045 and [046](./046-the-scale-of-what-vouches.md) bind.

## The contract

### The engine: `published` (`src/signed.rs`, `src/verify.rs`)

- For a host with no keys, its word asked now is the step: the package is `published` when what it had is the archive with the hash of that word. One that is not is contradicted, and the run
  `differs`, whatever the lockfile says. A host with keys stays as it is: a word of its without a signature gives nothing.
- **A cached word of a host with no keys counts for nothing**, neither for a package nor against it.
- A word is read with a bound that an adapter's host can need: the index of one crate has 4.5 MB. The bound is the engine's.
- A host with no keys that answers and has no such version: no step, and the lockfile does not stand in, as with a signature that is not there. The sentence says that, and names no signature.
- A version that the host has withdrawn is what it published. The answer counts it and says so, and the result does not change.
- The words, the sentences and the counts are the same for each such host. No name of cargo's is in them.

### The adapter (`src/packages/cargo.rs`)

- **Where crates are.** A folder that has, right in it, a folder with a `.cargo-checksum.json` is one that holds crates, whatever its name. A crate is a folder right in it
  that has that file or a `Cargo.toml`, so that taking the file out does not make a crate a folder like any other. What else is there is a file like any other.
- **What it is.** The name and the version of its `Cargo.toml`, a claim. The folder's name is the crate's, or that and the version: else a doubt.
- **The lockfile** is the nearest `Cargo.lock` above, by the rules the engine has. It is read by the form cargo writes, versions 1 to 4, and what does not fit names nothing. Of a name
  and version that is there twice, from two places, the one entry with a `checksum` is what the crate is compared with, and gives no `locked`; with two of them, or none, it names nothing. Only an entry with a `checksum` names an archive.
- **The archive** is the `.crate` of that name and version in cargo's cache on this machine, from whichever registry; its hash is the lockfile's or there is nothing to compare with.
- **What `cargo vendor` makes of it**: `.gitignore` and `.gitattributes` left out at any depth, and `.cargo-checksum.json` made anew from the archive: `files` by path, sorted, and
  `package`, in one line with no blank and no end of line. Nothing in the file that is there is believed. Where versions of cargo differ, each is a layout.
- **Who may be asked.** `index.crates.io`, and `static.crates.io` for the archive, only when the lockfile says that the crate is from crates.io **and** cargo's cached index of
  `index.crates.io` has this name and version. That is read outside the project. An index of any other host is no evidence.
- A crate from git or a path has no `checksum`, and so no step.
- Nothing is let through, and nothing is recognised beside the crates.

## Measured

On the 25 crates of a public project, with cargo 1.96.1: against each `.crate`, whose hash is that of `Cargo.lock`, `cargo vendor` added `.cargo-checksum.json`, left out
`.gitignore` (13 crates) and `.gitattributes` (2), and changed no other byte and no executable bit. The file made anew was the same to the byte in all 25.

With the adapter: all 25 as published, named by the lockfile, and such that may be asked about. `cargo test --workspace` passed 632 tests before it, and 653 with it.

| cargo | crates, each as a layout |
|---|---|
| 1.96.1, 1.94, 1.93, 1.89, 1.88 | 368 |
| 1.84 | 257 |
| 1.80, 1.65 | 253 |
| 1.50 | 76 |
| 1.45 | 74 |
| 1.41, 1.37 | 78 |

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The engine's `published` | M |
| 2 | P0 | The adapter | M |
| 3 | P0 | The battery on it, and the hostile cases of its own | M |
| 4 | P0 | The trial on the public project, the security review, the documents | M |

## Implementation order

- [x] P0 — item 2
- [x] P0 — item 1, once Plan-009 is known not to write in the two files
- [x] P0 — item 3
- [x] P0 — item 4

## Surprises & Discoveries

- Observation: the engine had the name `published` and no way to prove it. Track 2 had left it out.

### Item 2: rulings of the implementer (Claude, a ruling of the run, not a maintainer decision)

- Observation: `cargo vendor` leaves `.gitignore` and `.gitattributes` out at any depth only since 1.94. From 1.37 to 1.93 it did so at the root alone, and up to 1.88 it left out
  more: `*.orig`, `*.rej`, `target`, a folder with a manifest of its own, and by the crate's manifest `Cargo.lock`, `.cargo_vcs_info.json`, the readme and the license; up to 1.53
  whatever has a name that starts with a dot. Read in `src/cargo/ops/vendor.rs` and `sources/path.rs` at the tags 0.38.0 to 0.97.0, then run: cargo 1.37, 1.41, 1.45, 1.50, 1.65,
  1.80, 1.84, 1.88, 1.89, 1.93, 1.94 and 1.96.1 each vendored 74 to 368 of the crates in a user's cache, from a local registry, and every crate was as one of the layouts.
- Observation: `static.crates.io` answers 403 to a version with `%2b` for its plus, and has the archive at `%2B` and at `+`.
- Observation: `Host::cached_archive` was given a hash alone, and cargo keeps an archive by its name, so here it gives none. The engine's commit gives it the caches and the package:
  it is then `archive_of(caches, package)`. `MAX_RECORD` in `src/signed.rs` is 1 MiB, and two of the 421 files of one user's index are larger, as cargo keeps them.
- **Observation, open, of the engine: a package of npm's can be hidden by a list of cargo's.** `tops` in `src/packages.rs` gives the outermost folder of one manager whole to it, and
  `is_seen` hides that from the others. A committed `web/x/.cargo-checksum.json` makes `web` a folder of crates, and what is in `web/node_modules` is then nobody's package. Tried whole, in
  a copy, with `zebra` altered there and all committed: `differs` (`packages-altered`) without the file, `verified` with no reason with it. One whose commit also takes the hash out of the
  lockfile was `verified` before too; what is new is that the lockfile can stay as it is. The adapter cannot mend it: to give up a folder that has a `node_modules` in it would hide the crates.
  The engine would have to hide from the others only what is in a manager's packages. **Closed** by the engine's commit, which does so, before this adapter came in.
- Observation: a crate for which the cached index has another hash than the lockfile is asked about all the same, though its member is no `ref:pkg:`. Tried.
- Ruling: a folder of crates in another is looked in too, and of a crate in another the outer one counts only when there is an archive to compare it with — a list written beside `vendor`, or
  above it, made altered crates files of the commit, and the run `verified`; the battery holds it now — a crate published with others vendored in it, and with no archive here, is told by those.
- Ruling: the one cache is cargo's home, and the registries in it are listed as a project is read, at most 16 of each kind, of the first 1024 entries — `Files` lists no folder, and
  its paths stay below the home — a home with more registries can miss an archive.
- Ruling: crates.io's folder comes first among the registries, then the others by name — a file of another under the same name would hide the good one, since the first counts — a
  broken archive in the first still leaves a crate with no step.
- Ruling: a lockfile is read whole or not at all, by a grammar of the lines cargo writes; tabs, CRs, escapes and other quotes are in none — what looks like an entry in a text
  can then never be one — a lockfile that somebody wrote by hand, or checked out with CRLF, names nothing.
- Ruling: a manifest is read up to the end of its first table, which has to be `[package]`, in any plain form that has one meaning — crates of before cargo wrote it anew have manifests by
  hand — one that is not read is a doubt, and the crate is still compared, by the name of its folder.
- Ruling: a crate that the lockfile does not have as declared is taken for the one its folder is named for, and for the newest of that name where the folder has no version — another
  version's files under the name are then `differs`, and not only without a step — of two versions before a release none is taken.
- Ruling: a lockfile above the nearest one takes its word away when it cannot be read, has the same crate with another hash, or has the package beside the nearest one as its own; also when
  that one's name cannot be read — cargo goes by the lockfile of the outermost workspace, and npm's adapter has the same rule — a nested project whose manifest is only a workspace has
  no `locked` below another lockfile.
- Ruling: only `registry+https://github.com/rust-lang/crates.io-index` is crates.io — every version of cargo writes it so, for the sparse index too — another spelling is not asked about.
- Ruling: the cached index is evidence by the name and the version, whatever hash it has; with the lockfile's hash it says also that the archive came from the host — a hash that differs is
  for the host to tell, and hiding it would hide a contradiction — none.
- Ruling: a file of the index with a mark that is neither an `etag` nor a `last-modified` is no evidence, nor is one of a form other than 3 with lines of 2 — cargo 1.68 to 1.96 write that
  one — after a change of the form crates are `locked` and not asked about, until it is read here.
- Ruling: each way an old cargo can have left a crate is a layout, whether or not this crate's manifest makes it so — an `include` cannot be matched without the rules of git — a crate without
  its `Cargo.lock` or readme, whose list says the same, is as published by any version.
- Ruling: what is right in a folder of crates and is no crate is counted as loose, and is a file like any other — the battery asks it of each manager — a count that a reader can take for
  more than a readme.
- Ruling: the battery's made-up `crates` has `Crates.lock` and `.crates-checksum.json` — the real adapter would find its folder, and both would write one lockfile — none.
- Ruling: in the battery, "the folder of the packages a link" has an answer of its own for cargo: the crate is found in the renamed folder and is `locked`, and the link leaves the run
  `unconfirmed` — a folder of crates is one whatever its name — none.

### Item 1: rulings of the implementer

- Ruling: an answer over 16 MiB, or for which the 256 MiB of all answers leave no room, is `too-large` and leaves no step, for npm too — the host did answer, and a project chooses how much the index
  of its crates weighs — 421 files of one user's index have 32.5 MB together. One that breaks off, also by the 20 s there are for each, is no answer, and leaves the lockfile.
- Ruling: files that are another archive's, which the cache has under the package's name, are contradicted also when the host's own archive could not be had — as for npm — none.
- Ruling: the host's word names a hash of a kind that is not read: `no-archive` — the version is there — the reason is not exact.
- Ruling: a package with nothing to compare it with is none where a package of another manager in it, or at the same folder, is altered; the inner one is told — one planted file makes such
  a claim, and with all of it in the commit the run was `verified` — a crate whose archive is not at hand and that has an altered package of npm's in it `differs`.
- Ruling: that a package was altered, as its manager alone finds, stands when the others' packages are hidden — the lockfile that says so can lie in one of them — none known.
- Ruling: where two managers have work of their own below one outermost folder, only the first's is one member, and the other's files are files like any other — `compose` has one such member for a
  path — a run is `unconfirmed`. No adapter but npm's has such work.
- Observation: 4,000 made-up trees of two managers: each file has one member, and with all of it in the commit a run `differs` exactly when one manager alone calls a package altered. The second pass
  costs as much as the two alone: 1,000,000 entries with 200,000 packages of each took 11.6 s in a debug build.

### The reviews

- Reviewed: df721e8 and 7b5916a, with the security lens, on the strongest model, by two agents that wrote none of it. The engine: ready with fixes, four. The adapter: not ready, eight. No
  step that is not due in either, and no text read as an entry in 60,000 files.
- Ruling: **that an altered crate of the commit is not told is a limit, and not a false `verified`, where the commit itself makes it no crate that its lockfile governs.** The run then had the commit's files,
  and says so — who writes the commit can make of any dependency files of the project, by moving it, by another name or by taking its hash out, and cargo itself builds such a one from a path — so an
  altered package is told where the commit's lockfile names it for its folder, and `docs/reference/verify.md` says that — cost if wrong: a reader takes `every file is the commit's` for more than it is.
- Ruling: by that, three findings are limits: crates right in the project's root; a nearer `Cargo.lock` that names nothing while cargo goes by an outer one; and a `Cargo.lock` that cargo would not have
  written so, with CRLF for one.
- Ruling: the others are mended: an outer crate counts by its archive's hash; the archive is the one with the lockfile's hash, from whichever registry; a crate that neither its manifest nor its folder names
  is taken for the lockfile's entry with the hash that its own list has, which cargo holds against the lockfile; names in any letter case; only the index of `sparse+https://index.crates.io/` is evidence; the
  layouts of an archive are made one at a time.
- Ruling (the coordinator, after the mending; it takes the place of the first one, by which every such package gave way): a package with nothing to compare it with, and that nobody can be asked about, gives way to every package of another
  manager in it that was compared or may be asked about, altered or not; **one that its own host may be asked about gives way only to an altered one** — one planted file kept npm from being asked about a package it had signed otherwise,
  and one planted package kept crates.io from being asked about an altered crate — what npm signed otherwise is not told where a claim that can be asked about is around it; that claim is then held against its own host, and the run
  `differs` by it, or is not `verified` — it widens the ruling on item 1.

### What the reviews found, mended: rulings of the implementer (Claude, a ruling of the run, not a maintainer decision)

- Observation: before it, 690 tests passed.
- Observation: the folder that cargo has for `sparse+https://index.crates.io/` is `index.crates.io-6f17d22bba15001f` from 1.68 to 1.84, and `index.crates.io-1949cf8c6b5b557f` since 1.85. Run: `cargo fetch` with a home of its own, by
  1.68.2, 1.69.0, 1.70.0, 1.74.1, 1.80.1, 1.83.0, 1.84.1, 1.85.1, 1.86.0, 1.88.0, 1.90.0 and 1.93.0 of `aarch64-apple-darwin`, and by 1.80.1 and 1.93.0 of `x86_64-apple-darwin`. Read: `util/hasher.rs` and `util/hex.rs` are the same in the tags
  0.69.0 to 0.85.0 that were looked at (nine), which hash by `SipHasher`, and in 0.86.0 to 0.97.0 (seven), by `rustc_stable_hash`. 1.68 and 1.69 ask the sparse index only when they are told to.
- Observation: cargo 1.96.1 builds no crate whose list has another `package` than the checksum in `Cargo.lock`. Run offline, with a home of its own and a crate made for it, with `--locked` and without: another hash, the right one in capitals and a
  text that is none end with "checksum for `mine v1.0.0` changed between lock files"; `null` and no `package` with "could not be calculated, but a checksum is listed". With the right one it built an altered crate in the folder `zz`.
- Observation: memory before, by the review's probe with 95,000 files, in a release build: 801 MB for one folder of the crate, 1,504 for two, 2,608 for four, 4,764 for eight.
- Ruling: `Adapter::layouts` gives an iterator, and `Published` keeps the archive and makes each layout as it is looked at; `installed` stops at the first that fits — a path of the archive that is not plain still leaves no reference, and a layout
  with one of its own is passed over, where before it left none — an adapter that says such a path beside good layouts is compared by the good ones. npm's has none: it only renames.
- Ruling: of two packages at one folder that were not compared, the one whose host may be asked stands, and else the first in the list — each would give way to the other, and the folder be nobody's — none known.
- Ruling: one sentence for all that a host with no keys can answer without a word, "of which the registry names no archive", and `no-version` stays its word in the report — a refusal, nothing, no such version and two lines are not told apart by what
  is read — a reader cannot tell a refusal from a version that is not there.
- Ruling: `no-room` is a reason of its own, for each address of which nothing was read once the 256 MiB are used, "with no answer of the registry read, since those about others took all the room there is" — of those that one `curl` was given it is not
  known which it asked for, so the sentence says neither — none. It takes the place of `too-large` for these, npm's too.
- Observation: memory after, by the same probe: 392 MB for one folder, 770 for two, 1,276 for four, 1,666 for eight, and 5.4 to 7.7 s where it was 8.1 to 13.5. A crate with none of the files that versions of cargo differ about: 118 MB, before 214.
- Ruling: cargo's layouts are one flag for each file until each is made, where they were a map for each — with the maps the 22 ways took most of the room by themselves — none.
- Ruling: an archive is chosen by its hash where more than one registry has a file of the name; of one alone the engine looks at the hash as it opens it — each crate would be read twice — none. What was hashed is kept for one reading of a project, of which a
  run with folders of two managers has two; what crates.io's word is held against is hashed again — `cache.rs` was not to be changed, and a cache for the whole process would outlive a run in the MCP server — some archives are hashed twice.
- Ruling: `cached_as` gives the hash of the first archive there is, crates.io's folders before the others — it can say one, and the engine reads that one again — where crates.io's folder has a third archive, and the crate is as one of another registry, what
  crates.io says against it is untold when its own archive cannot be had.
- Ruling: which entry a crate is taken for goes by the manifest, then the name of the folder, then the hash of its list, and of the last two an entry whose archive is here comes before one without — a folder named for a crate of the lockfile that has no archive
  here, or for one of the project's own, hid the altered crate as an unnamed one did, tried — none: it only chooses what is compared.
- Ruling: of entries with one hash the one that there is an archive of is taken — one more entry before the right one hid it, tried — none.
- Ruling: a list of over 32 MiB names no entry, as a lockfile of that size — a crate that nothing else names then has no step, and is files of the commit if it is in it — nobody was found with one.
- Ruling: the battery has `Want::Contradicted`, and `Tool::answer` is told whether the network is there — a crate as the archive in the cache, which is not the lockfile's, is contradicted by crates.io and unproven without it — none.
- Observation: `The three limits` are in `battery/vendored.rs`, each with its answer: `verified: every file is the commit's.`, and `differs` once a file of the crate is not the commit's.
- **Observation, closed by the ruling above as it is now, of the ruling that a claim gives way: it does so for a planted package too.** An altered crate that is not in the commit, that crates.io may be asked about and that has no archive here, `differs` online (`packages-not-signed`). With a good package of
  npm's planted in it, `third_party/zebra/node_modules/quagga`, and named in a lockfile, it is `unconfirmed` (`other-files`), and crates.io is not asked about it. Tried with the real adapter. Never `verified`: with all of it in the commit it was that before too.
- Observation, by reading: an outer crate whose archive has the lockfile's hash and cannot be read within the bounds (`archive.rs`) still counts, and hides one in it. No archive of crates.io's is known to be such.
- Ruling: the entries of a lockfile are held by their hash too — a project with as many unnamed crates as entries would have each looked for through all, by reading — none. 20,000 such crates take 3.3 s in a release build, twice as long as 10,000; the review's
  probes of cost gave 40,000 crates in 5.2 s and 2,000 crates 58 folders deep in 10.7 s.
- Ruling (the implementer): `altered` is by the files alone, so `esbuild` with a file that can be another package's does not take the place of a claim that can be asked about — what it is, is for npm to say, and a run without npm's word would lose
  both — none: that claim is told by its own host. At one folder the package that was compared still stands before the claim, as the ruling on two at one folder has it.
- Observation: 1,200 made-up runs of overlapping trees (600 trees, each with a host for npm alone and with one for both; seeds 1, 77, 4242 and 31337): each file has one member, 1,968 altered packages, 284 of them in a compared package of the other manager,
  and none untold. 148 claims that can be asked about stood.
- Observation: each new test was seen to fail, on the code before it or against one fault planted in a copy.

### What the last review found, mended

- Ruling (the coordinator, after the last review; it takes the place of "a name and version that is there twice names nothing"): of two entries for a name and version of which exactly one has a checksum, that one is what the crate is compared with, and it gives no
  `locked` — cargo writes such a lockfile itself, for a crate of the project beside one of a registry, and an altered crate was told of by nobody — a crate of the project's own that is vendored under that name is held against the other's archive.
- Ruling (the coordinator): a lockfile above packages that a bound leaves unread, the 32 MiB for all or the 64, is an error of the whole reading, `too-many`: the run goes on and has no list, and `verify`, the status and a declaration have no answer. For
  cargo's, npm's and pnpm's alike, and the outer ones as the nearest. The bounds go first to those — a planted lockfile made an altered package one that nothing is known of — a project with more than 64 of them, or larger ones, has no answer at all.
- Ruling (the implementer): `governs` is told by the folders above an outermost `node_modules` that has a package's folder in it, and above a folder of crates; npm's and pnpm's lockfiles have a bound of 64 each, as before, and the bytes together. One that is no
  text, a link or in a form that is not read is read, and names nothing — none.
- Ruling (the implementer): the doubt for a crate that is in the lockfile twice is `other-source`, and never `not-in-lockfile` — the lockfile has it from elsewhere too, and which of them the folder is it does not say — none.
- Ruling (the implementer): cargo's lockfile is read by the name it has and gives `locked` under that, `lock=cargo.lock`. npm's and pnpm's in other letters is only what a package is compared by, where the ones with their own name do not have it: it gives no `locked`, and
  still takes the word of an outer one — the tests of 045 have it so, and the hole was the same: an altered package in the commit was not told — a project on a disk that ignores case has no `locked` by it.
- Reviewed: 54d8f18 and 7444b08 on the join with Plan-009, and then a611527, with the security lens, on the strongest model, by a third agent: ready with fixes, all made or named as limits. No step that is not due in either pass.
- Ruling: a crate that `Cargo.lock` has under one name and version from two registries, each with a hash, stays untold when altered in the commit, and `docs/reference/verify.md` says so — cargo tells the two apart by a committed configuration, which is not
  read — cost if wrong: as for the other limits.
- Ruling: a lockfile of npm's with its name in other letters gives nobody leave to ask about a package — no name is told that was not before — none.
- Observation: the trial on a public project, a clone in a folder of its own: 25 crates `locked` with the network off and `published` with it; each change that the plan names is told; its tests ran in the sandbox with
  no network in 10 s. With all crates as published a declaration is written, with `"cargo": {"published": 25}`; with one altered and a command that ends with 0 there is none, since the run `differs`.
- Observation: the gate on the join with Plan-009, at 9ce5b7c. `cargo test --workspace`: 764 passed, 0 failed. With `--features integration`, without `container_service`: 643 passed, 0 failed, 1 ignored, which is the known escape of the
  native backend. The Swift tests of the binding pass. Of the app's 110, one failed twice right after a build and passes since: it gives a program 2 s to show, and the system takes from 0.5 s on for the first start of a program just
  built, and 0 for the next. The tests of the hooks pass, and the core builds for Linux.
- Observation: the plan's criterion holds: the two commits of the adapter change no file of `src/compose.rs`, `src/verify.rs` or `crates/core/src/state.rs`. What the reviews of it found in the engine and in npm's adapter is in commits of their own.

## Closure

- [ ] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
