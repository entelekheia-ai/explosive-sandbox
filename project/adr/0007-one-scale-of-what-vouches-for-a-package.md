---
vibe-ops-template: adr@2
---

<!--
 Copyright (c) 2026 Danilo Borges (https://github.com/daniloborges)

 Licensed under the Apache License, Version 2.0 (the "License");
 you may not use this file except in compliance with the License.
 You may obtain a copy of the License at

 https://www.apache.org/licenses/LICENSE-2.0
-->

# ADR-0007: One scale of what vouches for a package

| Field | Value |
|---|---|
| Status | Accepted |
| Date | 2026-12-26 |
| Deciders | Danilo Borges |
| Supersedes | [ADR-0002](./0002-the-commit-and-what-differs-from-it.md), in part: `verified` no longer rests on npm's signature alone |

---

## Context

`verify` said that a run is `verified` when every file it had is the commit's or of a package npm signed. Other package managers do not sign. crates.io says over
HTTPS which hash a version has, a Swift package is a folder of a git commit, and nearly every manager writes a lockfile with a hash for each package, which
is in the commit. And with the network off a project of npm's was `unconfirmed`, although the commit fixed each archive that it installed.

The project under test can be hostile. It writes its own lockfile, and its settings can have sent its package manager to another archive than the published one.

## Decision

We will give each package one step of one scale, the highest that was proved, and count the packages by package manager and by step in every answer.

| Step | Means |
|---|---|
| `signed` | its host published this under that name, by a signature checked with a key held here |
| `published` | its host says, asked now over HTTPS, that this is what it has under that name |
| `git-commit` | this is what a repository has at the commit that the lockfile names |
| `locked` | a lockfile of the project's commit, which governs the package's folder, has the hash of this archive for this package |

- Any step leaves a run `verified`. The first line says which, and how many of each.
- **A contradiction wins over every step.** A package that was altered, or whose host signed something else, makes the run `differs`.
- A host that was asked and has no word on a package, or one that cannot be judged here, leaves it without a step: the run is `unconfirmed`. The lockfile stands in
  only for a host that nobody asked, or that did not answer.
- `locked` is decided from lockfiles alone, read as their package manager reads them. It says nothing of what an installation would give today.
- `locked` is proved as the run starts, when the lockfile and the archive are at hand, and is written in the list that the run's identifier covers. A comparison
  then asks one thing: whether the run had, at the lockfile's path, the file that the commit has there.
- Whether the commit's lockfile names a package is a fact beside its step. A signed package that it does not name is counted apart.
- A cache gives no step. It is where an archive is read, once hashed, and the evidence that a host was asked for a package before, without which it is not asked.
- Among the answers kept about a run's own commit, one that `differs` stands before any that is `verified`.

## Options considered

- **Option A — signatures alone** — the strongest claim; rejected because most package managers have none, and their runs would never be `verified`.
- **Option B — `verified` for a signature, another word for a lockfile** — one word for one strength; rejected because the difference is of each package and not of
  the run, and a reader of one word would still have to ask what it rests on.
- **Option C (chosen) — one word for the run, and a scale for each package** — the word says that nothing is without a voucher, and the counts beside it say which.
- **`locked` only where the package manager would obey the lockfile** — a stronger claim; rejected because settings, hooks, manifests and versions decide that, and to
  follow them the engine would have to be each package manager. Two reviews kept finding one more.
- **The highest step proved, whatever the others said** — simpler; rejected because a lockfile would then save a package that npm's signature denies: the project
  writes the lockfile.

## Consequences

- A clean checkout with its packages installed is `verified` with the network off, when their archives are in the cache.
- `verified` says less than before when read alone: a package that is `locked` is one that the project's commit names, and nobody outside the project vouched for it. A malicious
  package that the commit names is `locked`. So the counts are in the first line, in what is kept, and in the status.
- Who can change the folder and not the commit can put another archive in a package's place when a stale lockfile of the commit names that archive for that folder,
  although an installation would not. A signature, when it is asked for, still says whose the archive is.
- An altered package from another registry, or any with a hash in the lockfile and its archive in the cache, is `differs` now, where nothing was known of it before.
- With the network off a contradiction by npm cannot be seen, and the first line says that no signature was asked.
- npm may begin to sign with a key this program does not have. Its packages are then `unconfirmed` when npm is asked, until a release has the key.
- A package from another registry is `locked` with the network on too, since nobody may be asked about it: a project can so keep npm from being asked. The
  first line says that no host was, and what npm signed counts against the package where it is known without asking: from npm's cache, or
  from another folder with the same package, when the lockfile has the same public address for both.
- `esbuild` with another package's file in it has no step with the network off.
- A new package manager brings what it has for each step, and no new word.

## Related

- [Plan-010](../plans/shipped/010-an-engine-for-installed-packages.md) — the engine and the scale.
- [ADR-0002](./0002-the-commit-and-what-differs-from-it.md) — how the content of a run is recorded, which stands.
