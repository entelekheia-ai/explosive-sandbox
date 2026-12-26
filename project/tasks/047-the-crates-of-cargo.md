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
| Status | In Progress |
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
- **The lockfile** is the nearest `Cargo.lock` above, by the rules the engine has. It is read by the form cargo writes, versions 1 to 4, and what does not fit names nothing. A name
  and version that is there twice, from two places, names nothing. Only an entry with a `checksum` names an archive.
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
- [ ] P0 — item 3
- [ ] P0 — item 4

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
- Ruling: a package with nothing to compare it with gives way to every package of another manager in it, or at its folder, that was compared or may be asked about, altered or not — one planted file kept npm
  from being asked about a package it had signed otherwise — it widens the ruling on item 1.

## Closure

- [ ] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
