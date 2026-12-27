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
| Status | In Progress |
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

- **Where packages are.** The folders right in a `checkouts` that is in a `.build`, or beside a `workspace-state.json`. The project can use another folder than `.build`.
- **The lockfile** is the nearest `Package.resolved` above, versions 1 to 3, read as JSON with no key twice. A pin of the kind `remoteSourceControl` with an address and a full commit names a package; any other names nothing.
- **What a folder is**: the package of the one pin whose address ends in the folder's name, without `.git`, as SwiftPM names it. The manifest is a program and is not read. None, or two: nothing.
- **Its name** is the host and the path of the address without `.git`, `github.com/apple/swift-collections`, and its version that of the pin. One pinned to a branch or a commit alone has no version, and nobody is
  asked about it.
- **The `.git` in a checkout is no part of the package, and nothing recognises it**: it is a file like any other and leaves the run `unconfirmed`. A setting there can start a program as git runs in the folder. So
  are the bare repositories, `artifacts` and whatever a build left. The user takes them out, or has the policy's `masks` do it.
- **`workspace-state.json`** is the tool's own work when it says no more than `Package.resolved` does: read whole, every key known, each dependency one of the pins with the same address, commit, version and
  folder, no artifact, no prebuilt, nothing edited. Anything else in it and it is a file like any other.
- **The commit** is in SwiftPM's cache of this user, in the repository whose `remote.origin.url` is the pin's address to the letter.
- **Who may be asked**: the host of that address, over HTTPS, and only when that repository is there: SwiftPM asked it before. An address with a port, a user or another scheme is not asked.
- **The word**: the commit of the version's tag, `1.2.3` or `v1.2.3`, or `1.2` for `1.2.0`, the peeled one of an annotated tag; SwiftPM takes the most specific and the one without `v` first, and so does this. Another answer, or one
  with that reference twice, names nothing.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The engine: bare repositories, folders of a commit, `git-commit`, a host's commit | M |
| 2 | P0 | The adapter and the battery on it | M |
| 3 | P0 | The trial on a public project, the security review, the documents | M |

## Implementation order

- [ ] P0 — item 1
- [ ] P0 — item 2
- [ ] P0 — item 3

## Surprises & Discoveries

- Observation: a build of a larger project was still going after ten minutes in a container with 6 processors. The trials use a small one.

## Closure

- [ ] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
