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

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The engine's `published` | M |
| 2 | P0 | The adapter | M |
| 3 | P0 | The battery on it, and the hostile cases of its own | M |
| 4 | P0 | The trial on the public project, the security review, the documents | M |

## Implementation order

- [ ] P0 — item 2
- [ ] P0 — item 1, once Plan-009 is known not to write in the two files
- [ ] P0 — item 3
- [ ] P0 — item 4

## Surprises & Discoveries

- Observation: the engine had the name `published` and no way to prove it. Track 2 had left it out.

## Closure

- [ ] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
