---
vibe-ops-template: task@3
---

# Task: Track 6 — setup, CLI and MCP

| Field | Value |
|---|---|
| Status | Planned |
| Created | 2026-12-04 |
| Author | Danilo Borges |
| Issue | none — the repository has no remote until the release track |
| Plan | Plan-001 (explosive-sandbox milestone 1), Track 6 |

---

## Context

Tracks 2–5 built the pieces — spec, policy, verdict, queue, stage, two backends — and nothing joins
them yet. This track is the join: `setup` prepares a machine, `run` takes a spec to a verdict, and an
MCP server offers the same two operations to an agent.

Plan text: *"`setup`, `run`, the `rmcp` server exposing `sandbox_run` and `sandbox_validate`.
Acceptance: one spec run through the CLI and through the MCP server returns identical verdicts
(ignoring durations); every backend returns `refused` naming `setup` before it ran."*

## Decisions taken for this track

- **Data directory**: `$EXPLOSIVE_SANDBOX_DATA` if set (Track 8 sets it to `${CLAUDE_PLUGIN_DATA}`),
  else `~/Library/Application Support/explosive-sandbox`. Created `0700`. Under it: `policy.json`,
  `launchers/`, `work/native/` (the launchers' read-write exception) and `work/container/`, `queue/`
  (its own `0700` directory — never under `work/`, which a native workload can write; review finding
  10). The native lock is per user, `~/Library/Caches/local.explosive-sandbox.native.lock`, owned by
  `NativeBackend`; `sign_launchers(unsigned, data)` signs `work/native/`.
- **`setup`** is idempotent and does, in order: create the data directory; write a default
  `policy.json` only when absent (never overwrite the user's); sign the launchers — `setup` takes
  `--launchers <dir>` with the unsigned builds (`scripts/build-launchers.sh` output; Track 8 ships them
  beside the binary) and calls `sign_launchers`, so the binary never compiles C; check `container system status` and the default image, pulling it only with
  `--pull`. Each step prints one line; a step that cannot run says so and `setup` exits non-zero.
- **`run --spec <file|->`**: load the policy, `resolve`, acquire the queue (`Queue::new(<data>/queue,
  budget, maxConcurrent)`), build the stage per backend — native **only through `NativeBackend::stage(…, masks)`** (it takes the
  per-user lock and sweeps before cloning; Track 5 second follow-up), container through
  `Stage::create_masked(<data>/work/container, …, &policy.masks)` — so masks never fail open (Track 4
  ruling); pick the backend, `probe`, `run`, `Verdict::finished`,
  print the verdict JSON on stdout. `queuedMs` counts the queue wait plus the native lock wait. Exit code 0 whenever a verdict was printed, whatever it says; 2 for
  a usage error. A refusal is a verdict (`refused`), never an error exit.
- **MCP**: `explosive-sandbox mcp` serves stdio with `rmcp` (features `server`, `macros`,
  `transport-io`); tools `sandbox_run` (input schema = `RunSpec`'s schemars schema, output = the verdict
  JSON) and `sandbox_validate` (the existing `validate` logic). Both share one function with the CLI, so
  identical verdicts follow by construction; the acceptance test still checks it end to end.
- No caller input loosens policy (AGENTS.md invariant); the MCP arguments go through the same
  `resolve`.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | `src/data.rs` — data directory resolution and layout | S |
| 2 | P0 | `src/setup.rs` + `setup` subcommand | M |
| 3 | P0 | `src/run.rs` — the one function spec → verdict; `run` subcommand | M |
| 4 | P0 | `src/mcp.rs` + `mcp` subcommand (rmcp 3.12) | M |
| 5 | P0 | tests: CLI vs MCP identical verdict (ignoring durations), on the container backend and on native; `refused` naming `setup` for each backend on an empty data dir; a masked `.env` absent inside a run started through `run`, on both backends | M |

## Gate

`cargo test`; `cargo test --features integration -- --test-threads=1`; `cargo clippy --all-targets
--features integration -- -D warnings`; `cargo fmt --check`; `./scripts/check.sh`.

## Implementation order

- [ ] P0 — items 1–3
- [ ] P0 — item 4
- [ ] P0 — item 5 and the gate

## Surprises & Discoveries

## Closure

- [ ] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
