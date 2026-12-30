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
| Depends on | [Plan-010](./shipped/010-an-engine-for-installed-packages.md) |
| Related | [ADR-0007](../adr/0007-one-scale-of-what-vouches-for-a-package.md), the measurement in task 049 (closed dossier — `git show 1ed8a5f29417bf5f46f7f6b369f1b122ea249aca:project/tasks/049-the-measurement-of-python.md`) |

---

## Summary

`verify` says of the packages of npm, pnpm, cargo and Swift whether each is the one that was published, or the one that the project's commit names. A project of Python's has no such answer: its packages are files
that nothing vouches for, and its runs are `unconfirmed`. This plan adds an adapter for them, in the form that a run in a container can use: a plain folder that `pip` or `uv` fills with `--target`. A measurement showed
that such a folder can be compared with the published wheels file by file. It comes after the release that has Swift.

## Goals

1. A clean clone of a public Python project, with its packages in a plain folder made for Linux, is `verified`: as `published` with the network on, and as `locked` with it off where pip's cache has the wheels.
2. Any file in that folder that a wheel does not explain leaves the run `unconfirmed`, and one that a wheel has otherwise makes it `differs`. Bytecode is never taken for good by the source beside it.
3. The lockfiles of uv, poetry and pdm and a requirements file with hashes each vouch for the packages they name, in a folder that `pip` or `uv` made with `--target`.
4. A run with an environment, `.venv`, stays `unconfirmed`, and the first line says why and what to do in its place.
5. No answer about another package manager changes, and nobody is asked about a package that an installer on this machine did not ask PyPI for.

## Scope

### In scope

- A package that is a set of paths in a folder it shares with others, in the comparison, in the record of a run and in `verify`.
- A reader of zip archives in the engine, for hostile files.
- A package that can be one of several archives, since a version has a wheel for each platform.
- The adapter for a folder made by `--target`, by pip or by uv.
- `published`, by what PyPI says as it is asked, and `locked`, by a lockfile of the commit and a wheel in a cache.
- Four forms of lockfile, each in a track of its own.

### Out of scope

- **PyPI's signed statements** (PEP 740). They say from which workflow of which repository a wheel came. 34 of the 51 wheels first measured have one. They are signed by certificates that live for ten minutes, under roots that
  change, and are in a public log; the library made to check them brings 22 direct dependencies. What a statement says is where a package was built, which npm has too. That is one question for both, and a plan
  of its own. So this adapter has no `signed`.
- **Building from source** (an sdist). The hash of the source archive can be in a lockfile, and the files installed come from a build that ran on somebody's machine: of 60 packages with both, the sources were
  the same in 58, and the metadata was not. Such a package has no step. Few have only a source archive: 1% of the entries of eleven public lockfiles, and 4 of the 1,000 most used packages. Nothing is built here to find out.
- **An environment, `.venv` or `__pypackages__`, as something to vouch for.** One made on a Mac has links to a Python outside the project and programs for a Mac, and does not run in a Linux container. See the open questions.
- **conda, and packages from git, a path or an address of their own.** They have no step.
- **Whether a package is safe.** As in Plan-010.

## Design

### What this changes in the engine

Plan-010 has as its first goal that a new package manager is a module and a line in a list, and changes neither `src/compose.rs`, `src/verify.rs` nor the record. **Python does not fit that, and this plan does not pretend that it does.** Three things that the engine
takes for given are not so here, and the first two tracks change them before any adapter is written:

- **A package is no folder.** With `--target` all packages share one: `six` is `six.py` and `six-1.17.0.dist-info/`, others put files into one `google/`, and commands go into one `bin/`. The engine gives each package a folder, and each file to the package whose folder it is in (`src/packages.rs`), and the
  record has one member for each folder (`src/compose.rs`). A package becomes a set of paths. A path that two wheels bring, as `tests/__init__.py`, is the package's of either when it equals the file of one of them: which of the two an installer leaves was found to be no matter of their order.
- **The hash in the record is not of all the files.** `verify` holds that hash against what the archive alone can give (`src/signed.rs`). `RECORD` has the hashes of commands with a path of the machine in them, and pip's has rows of bytecode, so no archive gives it. The recorded hash of a package is then over the files that its wheel
  has and that no installer changes. What an installer writes is looked at as the run starts, and is a part of the record of its own.
- **A version has many archives.** See "Which wheel".

What npm, cargo and Swift are answered does not change by a byte, which the battery holds.

### What a folder has, and what each part is held against

Task 049 has the measurement. Of 145 packages installed by uv and by pip with `--target`, every file of every wheel was there and unchanged, but for what the installer writes. So each file in the folder is one of these:

```mermaid
flowchart TD
    F[a file in the folder] --> P{in the wheel of a package?}
    P -- yes, the same --> I[the package's]
    P -- yes, other content --> S{a script whose first line in the wheel is #!python?}
    S -- the first line is one that is known, the rest the same --> K[known as the installer's work]
    S -- no --> A[altered]
    P -- no --> M{RECORD, INSTALLER, REQUESTED, .lock or a command in bin?}
    M -- exactly as an installer writes it --> K
    M -- no --> U[nobody's: unconfirmed]
```

- **`RECORD`**, the installer's list of a package's files, is made anew from the wheel and from what the installer adds, and compared. Nothing in the one that is there is believed. pip names the commands in it at a place where `--target` did not put them; that is known too.
- **`#!python` and commands.** A wheel can bring a script that starts so, and each installer writes the path of a Python in that line. The commands in `bin`, 62 for 145 packages, are written from the wheel's `entry_points.txt` in a form that each installer has. All but the first line is made anew and compared. **The
  first line chooses the program that runs the file, so it is held to a rule too**, and a line that is not by the rule leaves the file to nobody. The rule is the second open question; nothing is built before it is answered.
- **Files of a wheel's `.data`** go to places that each installer chooses, as pip puts a header under `include/python/`. Only the places that were measured are known.
- **Bytecode is code, and the source beside it says nothing of it.** A `.pyc` with other code, and with the time and size of the source in its head, ran in the place of the source in every version tried. What is done with it is the first open question. In any case a `.pyc` is never vouched for by the source, one without a source is a file like any other, and
  so is one in the project's own `__pycache__`.
- **What runs without being asked for, or takes the place of something else,** is caught by one rule, that every file has to be explained: `sitecustomize.py` and `usercustomize.py` in the folder run as Python starts, a `functools.py` runs in the place of the standard library's, and a folder `six/` in the place of `six.py`. A wheel can bring each of them
  too: the fourth open question.

### Which wheel

A version has several wheels, one for each platform, and a lockfile names them all. The engine takes the first, among those that the lockfile or PyPI names, that explains **every** file the package has: a mix of two is none. The tags in the installed `WHEEL` file say which to try first. That file is the project's, so it can choose what is
compared, and never what the answer is. What is said when no wheel explains the files is the third open question.

A wheel is found by its hash. pip's cache is by a hash of the address, and the lockfiles of poetry and pdm and a requirements file have no address of a file. So the address comes from pip's own copy of PyPI's index page of the package, or from PyPI's answer as `verify` asks. Which of the two is at hand with the network off is for Track 4 to measure first.

An archive has a bound of 256 MiB. Of the 28 wheels of torch 2.16.0 14 are larger, those for Linux on arm64 among them. Such a package has no step, and the answer says that its archive is too large.

### Who vouches

- **`locked`.** A lockfile of the commit, the nearest above the folder, has the wheel's SHA-256, and a cache on this machine has the wheel with that hash. pip keeps each wheel whole, and so does poetry. uv keeps the files unpacked and not the wheel, and what it notes of the hash is its own word. So with the network off a folder that uv alone has
  filled is `unconfirmed`, and the first line says that no cache has the archives.
- **`published`.** PyPI has the SHA-256 of each file of a version at `https://pypi.org/pypi/<name>/<version>/json`, with the file's address at `files.pythonhosted.org`. A wheel that no cache has is read from there and thrown away. An answer that a cache has counts for nothing, as for crates.
- **Who may be asked about.** Only a package that pip's or uv's cache on this machine shows was asked of PyPI, and never one whose lockfile names another index. A name can be private.
- **Names** are compared as PyPI does, in lowercase with each run of `-`, `_` and `.` as one `-`, and versions in the normal form of PEP 440. One place does both.

### The reader of zip archives

It is new, and reads what a stranger wrote. A zip has its directory at the end, and the engine reads an archive once, from its start, and writes nothing to the disk. So the archive is held in memory while it is read. Eight threads with 256 MiB each would be 2 GiB: one bound is shared by all, and a large one waits for its turn.

It goes by the directory alone and refuses an archive with any of these, each with a test:

- two entries with one name, or with names that differ by case or by Unicode form; a file and a folder at one path;
- a path that goes up, starts at the root, or has a backslash, a NUL or bytes that are no UTF-8; an extra field that gives another name;
- a local header that says another thing than the directory, but for the sizes and the checksum where the entry says that they come after the data;
- entries that overlap, and bytes that are in no entry, before the first, between two or after the end;
- a checksum or a size that is not that of what was unpacked;
- a link, an encrypted entry, a method other than stored and deflated, and the forms for archives over 4 GiB;
- a directory, a number of entries, a size when unpacked or a ratio of compression over its bound.

`flate2`, which the program has, unpacks. No new dependency is needed. None of 193 wheels in a cache of pip's would be refused for its headers.

### An environment

A run with `.venv` is told as what it is: that the packages are in an environment, which has links and programs that nothing vouches for, and the one command that makes a folder that can be compared. That sentence is in the first line of `verify`.

The command is `pip install --target` with `--no-compile`, `--require-hashes` and the platform of the container. Commands that were installed on a Mac name a Python of the Mac, so the reference says to run `python -m`.

## Tracks

Each track is reviewed for security before it is merged, and passes the battery that every adapter passes.

- [ ] **Track 1 — A package is a set of paths.** In the comparison, the record and `verify`, with what an installer writes kept apart from what the archive has. A made-up manager in the tests has packages that share a folder. No answer and no record of npm, cargo or Swift changes.
- [ ] **Track 2 — The engine reads a wheel.** The reader of zip archives with a test for each thing it refuses and a measure of its memory; a package that is one of several archives; an address of an archive that the host's answer gives.
- [ ] **Track 3 — `published`, for a folder of `--target`.** The adapter with the files, `RECORD` and scripts, for what uv and pip write, over `uv.lock`. At the end a clean clone of a public project is `verified` with the network on. A byte changed, a file added and removed, planted bytecode, `sitecustomize.py`, a module that takes the place of another,
      and another wheel of the same version are each told, and nobody is asked about a name that no cache shows.
- [ ] **Track 4 — `locked`, with `uv.lock`.** How a wheel is found in pip's cache comes first. At the end the same clone is `verified` with the network off where pip's cache has the wheels, and a lockfile that is not the commit's is told.
- [ ] **Track 5 — Commands and environments.** `bin`, and the answer for a `.venv`.
- [ ] **Track 6 — A requirements file with hashes.** Such a file has no fixed name, and two lockfiles of one kind in a folder speak against each other. So the track says which one governs, and what is made of `-r` and `-c`: `requirements.txt` alone, unless the measurement says otherwise.
- [ ] **Track 7 — `poetry.lock`.** With poetry's cache, which has whole wheels.
- [ ] **Track 8 — `pdm.lock`.** pdm's cache is one database, which is not read: with the network off, only where pip's cache has the wheel. pdm's export was installed into a folder of `--target` and that folder was not compared; poetry's was not tried. Both come first in their tracks.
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

## Outcomes & Retrospective

Nothing yet.

<!-- ===== END LIVING SECTIONS ===== -->

---

## Open questions

The first four are the maintainer's, and Tracks 2 to 5 wait for them.

1. **What is done with `__pycache__`?** Example: pip writes `flask/__pycache__/app.cpython-314.pyc`, and one that somebody planted runs in the place of `flask/app.py`, which was compared.
   - (a) It is left out of the stage, as the repositories in Swift's clones are. Python compiles again at each start, and the planted file stays in the project, where it can run outside the sandbox. One glob for each folder of packages does it, and such a path in a wheel must then not count as missing.
   - (b) It stays, and leaves the run `unconfirmed`, unless the folder was made with `--no-compile`.
   - Proposed: (a), and `--no-compile` in the command that the reference gives.
2. **Which first lines are taken in a script or a command?** Example: `#!/usr/bin/env -S python3 -c "…"` above an intact command runs what is written in that line.
   - (a) `bin` is left out of the stage. A package like `ruff`, whose program is there and whose module looks for it there, does not run.
   - (b) Only the absolute path of a file outside the project, whose name is `python`, `python3` or `python3.N`, with no argument; and the three lines for `/bin/sh` that installers write where that path is long or has a space, to the byte.
   - Proposed: (b).
3. **What is said when no wheel explains the files?** Example: one byte of `flask/app.py` was changed; or the package was built from source on this machine.
   - (a) `differs` when there is a published wheel with the tags that the package claims, and it is not the same; `unconfirmed` when there is none with those tags. Who changes the tags too gets to `unconfirmed` and never to `verified`. A wheel that only PyPI has is then fetched to say `differs`.
   - (b) Always `differs`, which speaks against packages built here too.
   - Proposed: (a).
4. **What of a published package that the lockfile does not name?** Example: a wheel that this machine once asked PyPI for is added to the folder, and brings a `sitecustomize.py`, which runs as Python starts.
   - (a) `verified`, with the number in the first line, as for npm.
   - (b) `unconfirmed` where a lockfile governs the folder, since in Python a wheel that nobody imports can run.
   - Proposed: (b).

Not decided, and of no hurry:

- **Can an environment ever be vouched for?** One made inside a Linux image has links to that image's Python and scripts of the environment, some 17 files, that no wheel has. They are the same for each version of the tool that made them, as pnpm's scripts are. It would have to be made for the image that
  runs it, and to say what the links lead to. Nobody has measured one.
- **The order of the lockfiles.** That of the tracks is by how the forms were met, uv first. No numbers of use were taken.

## Related

- [Plan-010](./shipped/010-an-engine-for-installed-packages.md) — the engine, the scale and the battery.
- Task 049 (closed dossier — `git show 1ed8a5f29417bf5f46f7f6b369f1b122ea249aca:project/tasks/049-the-measurement-of-python.md`) — the measurement.
