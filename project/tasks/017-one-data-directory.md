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

# Task: One data directory — the plugin drops its own, and setup adopts its policy once

| Field | Value |
|---|---|
| Status | Planned |
| Created | 2026-12-22 |
| Author | Danilo Borges |
| Issue | none — the plan tracks it |
| Plan | [Plan-003](../plans/003-the-run-state-format.md), Track 4 |

---

## Context

Track 4 of Plan-003; the plan's section "One data directory" is the spec. It runs after Track 3, with which
it shares `src/main.rs`.

Files owned: `.claude-plugin/plugin.json`, `commands/setup.md`, `src/setup.rs`, the `Setup` command in
`src/main.rs`, `src/data.rs`, `README.md`, `tests/data_dir.rs` (new). Track 5 runs at the same time in
another worktree and owns `src/backend/`, `src/verdict.rs` and the verdict lists in `README.md` and `docs/`.

Gate: `cargo test`, `cargo clippy --all-targets --features integration -- -D warnings`,
`cargo fmt --check` and `./scripts/check.sh`; the caller runs `cargo test --features integration`.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The plugin uses the default directory | S |
| 2 | P0 | `setup --adopt-policy-from <dir>` | S |
| 3 | P0 | The plugin's `secure` setting | S |

### 1. The plugin uses the default directory — P0

**What:** `EXPLOSIVE_SANDBOX_DATA` leaves `plugin.json`; `--data` leaves `commands/setup.md`, which passes the
old directory to `--adopt-policy-from`; `README.md` says there is one directory.
**Why:** the CLI and the MCP server share one queue and one journal.
**Change:** the command's `allowed-tools` pattern must match the new command exactly, or the user is asked.

### 2. `setup --adopt-policy-from <dir>` — P0

**What:** copies `<dir>/policy.json` into the data directory when the data directory has none.
**Why:** a policy the user edited survives the move.
**Change:** before the step that writes the default policy. A relative `<dir>` is refused. The source is
opened with `O_NOFOLLOW`, must be a regular file of the effective user that nobody else can write, is read
from that descriptor up to a bound, and must parse as a policy. The copy is created exclusively, 0600. A
missing directory or policy is no failure: the plugin passes the flag on every setup. A source that is
refused is a failed step, and the default policy is not written in its place.

### 3. The plugin's `secure` setting — P0

**What:** a `userConfig` entry in `plugin.json`, off by default, passed to the server as
`EXPLOSIVE_SANDBOX_PLUGIN_SECURE`, which the binary reads beside the user's `EXPLOSIVE_SANDBOX_SECURE`; `README.md` says how to turn it on.
**Why:** the maintainer wants `secure` on every surface.
**Change:** the same shape as `container_service`. The description says what is written to disk without it.

## Implementation order

- [x] P0 — the flag, with a test for each refusal and for an existing policy left untouched
- [x] P0 — the plugin files and the README
- [x] P0 — a test that the server, started with the environment `plugin.json` gives it, and the CLI with no
      flag use one directory (with `HOME` set to a scratch directory)
- [x] P0 — a native run with no launchers in the data directory is refused naming `setup`; check the text
      tells a plugin user what to do

## Surprises & Discoveries

Gate counts, 2026-12-22. Before, in the worktree: `cargo test` 257 passed, clippy and `fmt --check` clean,
`check.sh` exit 0 (70 checks, 0 failed), `claude plugin test` 7 passed. After, in a scratch copy:
`cargo test` 272 passed (13 in `tests/data_dir.rs`, 2 unit tests), clippy and `fmt --check` clean,
`claude plugin test` 7 passed. `check.sh` on a clone of HEAD with the patch: exit 1, two failures on
`project/log/README.md`; an unpatched clone gives the same two. It was not run on the patched worktree.

Ruling: a relative `<dir>` is refused even when the data directory already has a policy — a bad argument is
heard on the first setup, not later — a plugin whose substitution broke fails a step on every setup, and
an empty one stops setup with a usage error.

Reviewed: `b25b7f9`, under the security and product-claims lenses: one blocker and one should-fix, fixed.

Ruling: with a policy in the data directory the source is only compared with it, and named when the two
differ — a stricter policy left behind must not go unsaid — the line repeats on every setup until the old
file is removed.

Ruling: the plugin's setting has a variable of its own — with the user's, its default `false` would have
turned off a `true` the user exported — two names for one switch.

Ruling: the adopted copy is the source's bytes, written to a temporary file beside `policy.json` and
hard-linked into place — a kill part way leaves no partial policy and a link never replaces a file — the
step fails on a filesystem without hard links (`--data` on such a volume).

Ruling: the source is bounded at 1 MiB — a policy is a few hundred bytes — a larger hand-written policy is
refused, naming the bound.

Ruling: only the source file's owner and mode are judged, not `<dir>`'s, as the plan says — someone who can
write `<dir>` could swap in another file the user owns that parses as a policy.

Ruling: a source that does not parse or is otherwise refused skips only the policy step; signing and the
container steps still run — `setup` steps do not stop one another — none seen.

Ruling: `data::open_nofollow` now opens with `O_NONBLOCK` for `check_private` too — one opener for both — a
FIFO at the data directory's `policy.json` no longer blocks that check.

Observation: the plan's "`apple-container` runs are unaffected" (section "One data directory") does not hold:
`Policy::load` refuses a missing `policy.json` (`src/policy.rs:314-322`), so a user who only used the
plugin has every run refused after the update until `/setup` runs. The shim also downloads the release
again into the new directory (`bin/explosive-sandbox:59`). The README says to run `/setup` again.

Observation: the plugin's shim runs the release its `VERSION` pins (0.1.2), which predates
`--adopt-policy-from`; the new `commands/setup.md` works only once a release with the flag ships with it.

Observation: a native run with no launchers is refused as "no offline launcher at <path>: `setup` has not
run" (`src/backend/native.rs:295-299`). It names `setup`, not `/explosive-sandbox:setup`; the file belongs
to Track 5.
- Observation: Claude Code 2.1.354 passes `false`, the manifest's default, for a `secure` setting the user never
  set, and `true` when it is set; measured on 2026-12-22 with a plugin whose server only wrote down its
  environment.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file.
