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

# Task: the measurement of Python

| Field | Value |
|---|---|
| Status | Done |
| Created | 2026-12-27 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-010](../plans/010-an-engine-for-installed-packages.md), Track 5 |

---

## Context

The plan asks for a measurement on five public projects before an adapter for Python: who runs with an environment in the project's folder, what of it can be recognised, where an archive
would come from, and what checking one of PyPI's signed statements takes. The maintainer then decides whether the adapter is built.

## Measured

uv 0.13.8, on flask, starlette, pydantic-settings, fastapi and the Python SDK of the Model Context Protocol, each with its `uv.lock` in the commit.

### An environment, `.venv`

`uv sync --frozen`, 51 packages in all, each held against the wheel whose SHA-256 is in `uv.lock`:

- Every file of every wheel was there, unchanged, but for `RECORD`, which uv writes anew with what it adds: `INSTALLER`, `REQUESTED` and the scripts of commands.
- Beside the packages, 17 files and links: programs that start the environment, `pyvenv.cfg`, and **links to a Python outside the project**. The scripts of commands begin with the whole path of that Python.
- No bytecode, until something is run there.
- One made on a Mac does not run in a Linux container, for its links and for packages with compiled parts. All five projects keep `.venv` out of the commit.

### A plain folder

`uv pip install --target deps --python-platform aarch64-unknown-linux-gnu --python-version 3.13 --require-hashes --no-deps`, over what `uv export --frozen` prints, for three of them, 42 packages:

| | |
|---|---|
| The files of the wheels, content and executable bit | 42 of 42 packages |
| Changed | `RECORD`, in each |
| Added in each | `INSTALLER`, `REQUESTED` |
| Beside them | `.lock`, and `bin/` with 6 scripts |

There is no link and no Python in it, it is made on a Mac for Linux, and a container with no network ran with `PYTHONPATH=deps`. It is for Python what `cargo vendor` is for Rust.

### Where a wheel comes from

- **uv keeps no wheel**: its cache has the files unpacked, and beside them the hash that the wheel had, which is uv's word and cannot be checked again. So with the network off there is nothing to hold a package
  against, and no `locked`, as with pnpm. pip keeps the wheels it fetched.
- With the network, `files.pythonhosted.org` has the wheel at the address in `uv.lock`, and PyPI's index says its hash: `published`.
- uv's cache has a folder for each index, `pypi` for the public one, and in it the names that were asked: the evidence that a name can be told.

### PyPI's signed statements

- 34 of the 51 wheels have one: 5 of 6, 3 of 3, 4 of 6, 6 of 10 and 16 of 26.
- One says that a wheel with this name and hash came from a workflow of a repository. It is signed with a key whose certificate lives for ten minutes, by an authority of Sigstore's, and is in a public log.
- To check one: the chain of the certificate to a root held here, with another curve than the one this program has; that the log had it in those ten minutes, by the log's signature; the signature over the statement; and
  that the repository is the one PyPI says publishes the package, which is PyPI's word. The roots change, some once a year.
- The library made for it brings 22 direct dependencies. One written here for this alone would be some hundreds of lines of the kind that is easy to get wrong.

### A second measurement, on three other projects

pydantic, poetry and pdm, in Linux containers with Python 3.14 and 3.15, uv 0.14.0, pip 26.3, poetry 2.5.3 and pdm 2.30.0. Each wheel was first held against the lockfile's SHA-256.

| Installed by | Packages | Every file of the wheel, unchanged | Added |
|---|---|---|---|
| uv, `--target` | 145 | 145 | `INSTALLER`, `REQUESTED`, `.lock`, 62 commands |
| pip, `--target` | 145 | 145 | the same without `.lock`, and 5,081 `.pyc` |
| pip, `--target --no-compile` | 145 | 145 | no `.pyc` |
| poetry, `.venv` | 69 | 68 | `INSTALLER`; the odd one is pip, which came with the environment |
| pdm, `.venv` and `__pypackages__` | 88 | 88 | `INSTALLER`, and `REQUESTED` in 33 |
| uv, ten wheels chosen to break this | 10 | 9 | |

- `RECORD` is written anew by all. pip's names commands where `--target` did not put them.
- The tenth wheel has a script of its own that starts with `#!python`: uv, pip and poetry write the path of a Python in that line.
- pip's cache has each wheel whole, 145 of 145 with the lockfile's hash. poetry's has whole wheels too. pdm's is a database, which was not opened.
- pip's `.pyc`, made again by the same Python, have the same code, and 3% have other bytes.
- Of 60 packages that have both a wheel for every platform and a source archive, in 58 every file outside `.dist-info` is in both, the same. Of the files in `.dist-info` 164 are, and 144 are not.
- Only a source archive: 27 of 2,704 entries of eleven public `uv.lock` files, and 4 of the 1,000 most used packages.

What runs and is no package's file, planted in a folder on `PYTHONPATH`:

| Planted | Runs |
|---|---|
| `sitecustomize.py`, `usercustomize.py` | as Python starts |
| `functools.py`, as a module of the standard library | in its place |
| a folder `six/` beside `six.py` | in its place |
| a `.pyc` in `__pycache__` with other code, and the time and size of the source | in the place of the source |
| a `.pyc` with no source beside it | yes |
| a `.pth` with an import | no; in a `.venv`, as Python starts |

## What an adapter would take

- The engine reads one more kind of archive, a zip.
- `RECORD` is made anew from the wheel and compared, as cargo's list of checksums is.
- The packages of a folder made by `--target`; an environment stays `unconfirmed`, for its links and its programs.
- `published` with the network, and `locked` with the network off only where pip's cache has the wheel.

## Recommendation

Build it, for the plain folder, with `published` and `locked`. The comparison is as clean as cargo's. **Leave `signed` for a decision of its own**: the plan says that an adapter comes in whole, but here that step costs more than
all the rest, brings keys that change, and says of a wheel only which repository PyPI says it is from. With the network off a run with Python's packages would mostly be `unconfirmed`, and that is to be known before.

## Implementation order

- [x] P0 — the measurement
- [x] P0 — the maintainer's decision: the plain folder, with no signatures, in [Plan-011](../plans/011-the-packages-of-python.md), after the release that has Swift

## Surprises & Discoveries

- Observation: `textual` has a `uv.lock` in its commit with no package in it.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
