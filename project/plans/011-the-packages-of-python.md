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


# Plan-011: The packages of Python

| Field | Value |
|---|---|
| Status | Backlog |
| Created | 2026-12-27 |
| Author | Danilo Borges |
| Depends on | [Plan-010](./010-an-engine-for-installed-packages.md) |
| Related | [ADR-0007](../adr/0007-one-scale-of-what-vouches-for-a-package.md), the measurement in [task 049](../tasks/049-the-measurement-of-python.md) |

---

## Summary

`verify` says of the packages of npm, pnpm, cargo and Swift whether each is the one that was published, or the one that the project's commit names. A project of Python's has no such answer: its packages are files
that nothing vouches for, and its runs are `unconfirmed`. This plan adds an adapter for them, in the form that a run in a container can use: a plain folder that `pip` or `uv` fills with `--target`. A measurement showed
that such a folder can be compared with the published wheels file by file. It comes after the release that has Swift.

## Goals

1. A clean clone of a public Python project, with its packages in a plain folder made for Linux, is `verified`: as `published` with the network on, and as `locked` with it off where pip's cache has the wheels.
2. Any file in that folder that a wheel does not explain leaves the run `unconfirmed`, and one that a wheel has otherwise makes it `differs`. Bytecode is never taken for good by the source beside it.
3. The lockfiles of uv, poetry and pdm and a requirements file with hashes each vouch for the packages they name.
4. A run with an environment, `.venv`, stays `unconfirmed`, and the first line says why and what to do in its place.
5. No answer about another package manager changes, and nobody is asked about a package that an installer on this machine did not ask PyPI for.

## Scope

### In scope

- A reader of zip archives in the engine, for hostile files.
- A package that can be one of several archives, since a version has a wheel for each platform.
- The adapter for a folder made by `--target`, by pip or by uv.
- `published`, by what PyPI says as it is asked, and `locked`, by a lockfile of the commit and a wheel in a cache.
- Four forms of lockfile, each in a track of its own.

### Out of scope

- **PyPI's signed statements** (PEP 740). They say from which workflow of which repository a wheel came. 34 of the 51 wheels first measured have one. They are signed by certificates that live for ten minutes, under roots that
  change, and are in a public log; the library made to check them brings 22 direct dependencies. What a statement says is where a package was built, which npm has too. That is one question for both, and a plan
  of its own. So this adapter has no `signed`.
- **Building from source** (an sdist). The hash of the source archive can be in a lockfile, and the files installed come from a build that ran on somebody's machine: of 60 packages with both, the pure sources were
  the same in 58, and the metadata was not. Such a package has no step. Few have only a source archive: 1% of the entries of eleven public lockfiles, and 4 of the 1,000 most used packages. Nothing is built here to find out.
- **An environment, `.venv` or `__pypackages__`, as something to vouch for.** One made on a Mac has links to a Python outside the project and programs for a Mac, and does not run in a Linux container. See the open questions.
- **conda, and packages from git, a path or an address of their own.** They have no step.
- **Whether a package is safe.** As in Plan-010.

## Design

### What a folder has, and what each part is held against

The measurement is in task 049. Of 145 packages installed by uv and by pip with `--target`, every file of every wheel was there and unchanged, but for what the installer writes. So each file in the folder is one of these:

```mermaid
flowchart TD
    F[a file in the folder] --> P{in the wheel of a package?}
    P -- yes, the same --> I[the package's]
    P -- yes, other content --> S{a script of the wheel's own, whose first line is #!python?}
    S -- the rest is the same --> I
    S -- no --> A[altered: differs]
    P -- no --> M{made by the installer?}
    M -- RECORD, made anew and the same --> I
    M -- INSTALLER, REQUESTED, .lock, a command in bin --> C{exactly as it writes one?}
    C -- yes --> I
    C -- no --> U
    M -- no --> B{in a __pycache__?}
    B -- yes --> L[left out of the stage]
    B -- no --> U[nobody's: unconfirmed]
```

- **`RECORD`**, the installer's list of a package's files, is made anew from the wheel and from what the installer adds, and compared. Nothing in the one that is there is believed. pip names the commands in it at a place where
  `--target` did not put them; that too is known.
- **`#!python`.** A wheel can bring a script of its own that starts so, and each installer writes the path of a Python in that line. One of 10 wheels chosen for it did. The rest of the file has to be the wheel's.
- **Commands** in `bin` are written from the wheel's `entry_points.txt`, in a form that each installer has. 145 packages had 62. They are made anew too, all but the first line.
- **Bytecode is code, and the source beside it says nothing of it.** A `.pyc` with other code, and with the time and size of the source in its head, ran in the place of the source in every version tried. pip writes
  some 5,000 of them for 145 packages, and with the path of a folder of its own inside, so that making them again gives other bytes for 3%. So they are not compared. `__pycache__` is what a run does not need, and it
  is left out of the stage as Swift's repositories are: the project keeps it, and the answer says how many. A `.pyc` anywhere else is a file that nobody vouches for, and Python runs one that has no source.
- **What runs without being asked for**, and what takes the place of something else, is caught by one rule, that every file has to be explained: `sitecustomize.py` and `usercustomize.py` in the folder run as Python starts, a
  `functools.py` runs in the place of the standard library's, and a folder `six/` in the place of `six.py`. A wheel can bring each of these too: then it is the package's, and whether it should is no question for `verify`.

### Which wheel

A version has several wheels, and a lockfile names them all. The one that was installed is the one, among those that the lockfile or PyPI names, whose files are in the folder. The engine compares a package with one
archive today, so it learns to take the first of several that matches. When none does, the package is altered only against a wheel that this machine could have taken: one in a cache with a hash of the lockfile, and the tags that the
installed `WHEEL` file claims. That file is the project's, so it chooses what is compared and nothing more.

### Who vouches

- **`locked`.** A lockfile of the commit, the nearest above the folder, has the wheel's SHA-256, and a cache on this machine has the wheel with that hash. pip keeps each wheel whole, and so does poetry. uv keeps the files unpacked and
  not the wheel, and what it notes of the hash is its own word. So with the network off a folder that only uv has filled is `unconfirmed`, and the first line says that no cache has the archives.
- **`published`.** PyPI has the SHA-256 of each file of a version at `https://pypi.org/pypi/<name>/<version>/json`, with the address of the file at `files.pythonhosted.org`. A wheel that no cache has is read from there and thrown away. An answer that a
  cache has counts for nothing, as for crates.
- **Who may be asked about.** Only a package that pip's or uv's cache on this machine shows was asked of PyPI, and never one whose lockfile names another index. A name can be private.

### The reader of zip archives

It is new, and reads what a stranger wrote. It goes by the central directory alone, and refuses an archive whose local headers say another thing, one with two entries of one name or of names that differ by case or Unicode form, a path that goes up, starts at the root or
has a backslash, a link, an encrypted entry, a method other than stored and deflated, anything before the first entry or after the end, and more entries, bytes or a higher ratio of compression than the bounds. Each of these has a test. `flate2`, which the
program has, unpacks; no new dependency is needed.

### An environment

A run with `.venv` is told as what it is: that the packages are in an environment, which has links and programs that nothing vouches for, and the one command that makes a folder that can be compared. That sentence is in the first line of `verify`.

## Tracks

Each track is a dossier, reviewed for security on the strongest model by who did not write it, and passes the battery that every adapter passes. The numbers 070 to 079 are kept for them.

- [ ] **Track 1 — The engine reads a wheel.** The reader of zip archives with a test for each thing it refuses, a package that is one of several archives, and an address of an archive that the host's answer gives. A made-up adapter in the tests uses all three. No answer of
      npm, cargo or Swift changes.
- [ ] **Track 2 — The folder of uv, with `uv.lock`.** The adapter with `published` and `locked`, `RECORD`, scripts, commands and `__pycache__`, for what uv and pip write, and the answer for an environment. At the end a clean clone of a public project with a `uv.lock` is
      `published` with the network on; the same with pip's cache at hand is `locked` with it off. A byte changed, a file added and removed, planted bytecode, `sitecustomize.py`, a module that takes the place of another, another wheel of the same version and a lockfile that is not the
      commit's are each told, and nobody is asked about a name that no cache shows.
- [ ] **Track 3 — A requirements file with hashes.** The form that pip and uv both write and take, and into which poetry and pdm export. The acceptance is Track 2's.
- [ ] **Track 4 — `poetry.lock`.** With poetry's cache, which has whole wheels.
- [ ] **Track 5 — `pdm.lock`.** Its cache is one database, which is not read: with the network off, only where pip's cache has the wheel.
- [ ] Run `/vibe-ops:close-plan` — retrospective against the goals, the demotion check. The plan file itself is
      kept. Stays unchecked until the plan is actually closed; a track list that is otherwise complete but has
      this box open is not finished.

## Success criteria

- `explosive-sandbox run --verify` on a clean clone of a public project of each form of lockfile, in a container with no network, prints `verified` and the count of Python's packages by step.
- The same with one file more in the folder prints `unconfirmed`, and with one byte changed `differs`.
- `docs/reference/verify.md` has a section for Python, and its table of who is asked names PyPI's two hosts.
- `cargo test --workspace` and `cargo test --features integration` pass, and `./scripts/check.sh; echo $?` prints `0`.

---

<!-- ===== LIVING SECTIONS — maintained during the work, not written at the end ===== -->

## Decision Log

- Decision: Python has a plan of its own, after the release that has Swift, for a plain folder made by `--target`, with `published` and `locked` and without PyPI's signed statements.
  Rationale: the maintainer's ruling, on the measurement in task 049. The plain folder is as clean to compare as vendored crates. To check a statement costs more than all the rest and is one question with npm's.
  Date / Author: 2026-12-27 / Danilo Borges

- Decision: bytecode in `__pycache__` is left out of the stage, and not made again and compared.
  Rationale: to make it again takes the Python that made it, and 3% has other bytes for the same code. Python writes it anew when it runs.
  Date / Author: 2026-12-27 / proposed by this draft; the maintainer has not ruled on it

- Decision: implementation goes to subagents by track, behind the repository's gate. What the engine is given to compare, the scale and the triage of reviews stay with the session that has the plan.
  Rationale: the split of Plan-010, which held.
  Date / Author: 2026-12-27 / proposed by this draft; the maintainer has not ruled on it

## Outcomes & Retrospective

Nothing yet.

<!-- ===== END LIVING SECTIONS ===== -->

---

## Open questions

- **Can an environment ever be vouched for?** One made inside a Linux image has links to that image's Python and scripts of the environment, some 17 files, that no wheel has. They are the same for each version of the tool that made them, as pnpm's scripts are. It would have to be made for the image that
  runs it, and to say what the links lead to. Nobody has measured one.
- **The first line of a script or a command** names a Python by its path. That path is of the machine that installed, and whoever wrote it chose what runs the command. Either only the names of Python's own programs are taken, wherever they are, or `bin` is left out of the stage
  and the packages run by `python -m`. The first keeps more projects working; the second says more. For Track 2.
- **The order of the tracks** is by how the forms were met, uv first, and requirements before poetry and pdm since both export to it. No numbers of use were taken.
- **A folder that two packages write to.** pip and uv take the last that is installed. Not measured.

## Related

- [Plan-010](./010-an-engine-for-installed-packages.md) — the engine, the scale and the battery.
- [Task 049](../tasks/049-the-measurement-of-python.md) — the measurement.
