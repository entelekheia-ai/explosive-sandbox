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
`EXPLOSIVE_SANDBOX_SECURE`, which the binary already reads; `README.md` says how to turn it on.
**Why:** the maintainer wants `secure` on every surface.
**Change:** the same shape as `container_service`. The description says what is written to disk without it.

## Implementation order

- [ ] P0 — the flag, with a test for each refusal and for an existing policy left untouched
- [ ] P0 — the plugin files and the README
- [ ] P0 — a test that the server, started with the environment `plugin.json` gives it, and the CLI with no
      flag use one directory (with `HOME` set to a scratch directory)
- [ ] P0 — a native run with no launchers in the data directory is refused naming `setup`; check the text
      tells a plugin user what to do

## Surprises & Discoveries

