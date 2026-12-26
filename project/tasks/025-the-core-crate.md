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

# Task: The core crate — the portable code leaves the binary

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-23 |
| Author | Danilo Borges |
| Issue | none; the plan holds the summary |
| Plan | [Plan-005](../plans/005-the-app-and-the-store-spike.md), Track 2 |

---

## Context

The package is one binary with no library. The app of Plan-005 needs the spec, policy, verdict, queue,
journal and status code without the backends, so that code becomes a crate that builds with no Darwin-only
API. Nothing a user or a test outside `src/` sees may change.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | Break the cycles inside the one package | M |
| 2 | P0 | Move the portable modules to `crates/core` | M |
| 3 | P0 | Living docs and the readers of moved paths | S |

### 1. Break the cycles — P0

**What:** `open_dir` and `names_in` leave `stage` for a POSIX module `dirs`; `owner_alive` leaves `run` for
`context`, which mints the names it reads; `native_root` leaves `backend/native` for `data`; `validate_text`,
`validate_output`, `schema_of`, `schema_errors` and `Document` leave `main` for `document`; the `Backend`
trait gets an associated `Stage`, so `drive` no longer names the Darwin one.
**Why:** each is a portable module that reaches into a Darwin one, or into `main`.

### 2. Move — P0

**What:** the repository root stays the binary's package and becomes the workspace root. `crates/core`
(package `explosive-sandbox-core`) takes `context`, `data`, `dirs`, `document`, `drive`, `journal`, `policy`,
`project_name`, `queue`, `spec`, `state`, `status`, `verdict`, `backend` (the trait) and `capture`. One
version for all crates, in `[workspace.package]`.
**Acceptance:** `git diff 5c4835b -- tests/` is empty; the set of test names is the one of before; the six
schemas and the help are the same bytes; `by=` in a run's identifier carries the product's version; `cargo
check -p explosive-sandbox-core --target aarch64-unknown-linux-gnu` succeeds.

### 3. Readers of moved paths — P0

**What:** `AGENTS.md`, `release.yml` (its test step and the version it greps), `scripts/package-plugin.sh`,
the version test, the tier table of Plan-005.

## Implementation order

- [x] Baseline: test names, unit results, schemas and help of the binary at 6e0ba69
- [x] Item 1, `cargo test` green
- [x] Item 2, acceptance above
- [x] Item 3, `./scripts/check.sh` (the workflow's test step goes with the binding, dossier 026)

## Surprises & Discoveries

- Ruling: the crate is `explosive-sandbox-core`, not `core` — a package named `core` shadows Rust's own in
  every crate that depends on it, and macros expand to `::core::` — cost if wrong: a rename.
- Ruling: the root stays the binary's package — `tests/`, the launchers' paths, `package-plugin.sh` and the
  release workflow keep their paths — cost if wrong: one more move, with nothing depending on it.
- Ruling: this session does the split and an implementer does the binding, where the plan's Decision Log says
  `lead` — the design was settled by the survey, the split's acceptance is the existing tests, and the disk
  holds one build directory; the architecture review stays — cost if wrong: a second review round.
- Ruling: the CLI keeps an enum of its own for the names `schema` takes, mapped to the core's — the core
  would otherwise depend on `clap` — cost if wrong: one mapping.
- Ruling: the fixtures stay in `tests/fixtures/run-state`, and the core's tests read them from there — the
  shipped plans name that path — cost if wrong: a move.
- Observation: `CARGO_PKG_VERSION` in the core is the core's version, and the test of `by=` reads the same
  variable, so it would pass on a wrong one. One `[workspace.package]` version is what keeps it right; checked
  on the built binary with `status`.
- Observation: with a root package, plain `cargo test` runs the root alone. `default-members` puts the core's
  tests back; without it, the core's 144 tests would have stopped running with no message.
- Observation: the integration suite without `container_service` passed but for
  `container_a_gigabyte_into_work_under_128_mib_is_disk_limit_and_bounded_on_the_host`, which samples the
  free space of the whole disk (849 MiB fell). Alone it passed, as `AGENTS.md` says to check.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file.
