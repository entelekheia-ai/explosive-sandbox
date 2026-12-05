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
| Plan | [Plan-001](../plans/001-sandbox-verdict-milestone-1.md) (explosive-sandbox milestone 1), Track 6 |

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

- [x] P0 — items 1–3
- [x] P0 — item 4
- [x] P0 — item 5 and the gate

## Surprises & Discoveries

- Ruling: `rmcp` resolved to 3.12.1 (features `server`, `macros`, `transport-io`; `server` pulls `schemars`
  1.2.3, the same copy the crate uses) with `tokio` 1.54 (`rt-multi-thread`, `macros`, `io-std`) as its runtime — rmcp
  is tokio-only — costs a larger dependency tree — none if wrong beyond that.
- Ruling: `run` probes the backend before taking a queue slot or building the stage (the dossier's order
  lists the stage first) — a backend that cannot run must not wait in the queue, take the per-user native
  lock, sweep the launchers' containers or clone a project; the backend's own `run` still re-checks — a
  probe that races a `setup` is the only cost.
- Ruling: `queuedMs` = queue wait + the whole `NativeBackend::stage` call (lock wait, sweep and clone; the
  lock wait alone is not exposed) for native, queue wait only for the container — the API has no narrower
  measure — over-reports native queue time by the sweep and clone (tens of ms).
- Ruling: the MCP tools take `Parameters<RunSpec>` (so the advertised input schema is `RunSpec`'s) and
  re-serialize it to text for the same `validate_text` path the CLI uses — one parser, schema pass and
  policy merge for both — a request that does not deserialize into `RunSpec` is a JSON-RPC invalid-params
  error from rmcp, not a `refused` verdict (the CLI gives a `refused` verdict for the same text).
- Ruling: both MCP tools return `CallToolResult::structured` (a `refused` verdict and `{ok:false}` are
  results, not tool errors) with no declared output schema — `Json<Verdict>` would declare one, but
  `sandbox_validate` has two shapes — a client cannot validate the output against a schema from `tools/list`.
- Ruling: `setup` without `--launchers` leaves signed launchers alone or reports "skipped" and does not
  fail — the default policy allows only the container backend, so no native launchers is not a broken
  machine — a user who wants native and forgets the flag finds out at the first native run's `setup` refusal.
- Ruling: launchers are signed with the read-only prefix `/opt/homebrew/` only (the one the native `PATH`
  names) — `setup` has no flag for more — a runtime elsewhere needs `setup --launchers` extended.
- Ruling: `run` and `mcp` read the data directory from the environment only; `run --policy` overrides the
  policy file but not the data directory (queue, work roots, launchers) — Track 8 sets the one variable —
  a caller wanting a different data directory sets `EXPLOSIVE_SANDBOX_DATA`.
- Ruling: a spec the CLI cannot read (missing file, over 16 MiB, not UTF-8) prints a `refused` verdict and
  exits 0, like every other refusal — the dossier says a refusal is never an error exit; `validate` keeps its
  exit 1 — `run` and `validate` differ on this.
- Ruling: the CLI-vs-MCP test blanks `durationMs`, `queuedMs` and `peakMiB` before comparing —
  `peakMiB` is a measurement that varies between two runs of one spec — a peak that differed in kind would
  go unseen; `enforced`, `stdout`, `changedFiles` and the rest compare exactly.
- Ruling: the tests that need no signed launcher or running container (the `setup` refusals for both
  backends, the MCP limit test, the tool list) live in `tests/refusals.rs` outside the `integration`
  feature, as `cargo test` needs nothing installed; the container one reads "image not present" from a
  policy naming an image that cannot exist, so it refuses naming `setup` with or without `container`.
- Edits outside the owned set: none (no `pub` or accessor was missing). `main.rs` lost `policy_path_from`
  to `data::data_dir_from`; messages are unchanged and `tests/cli.rs` passes untouched.
- Faults planted in a scratch copy, one per property: (1) `sandbox_run` clamping `memoryMiB` to the policy
  max instead of refusing — `refusals::the_mcp_path_cannot_loosen_a_limit` red (verdict `ok`, wanted
  `refused`); (2) `run` passing `&[]` for the masks — `e2e::a_masked_env_file_is_absent_from_a_container_run`
  and `..._native_run` red; (3) `drive` without `probe` — `refusals::native_without_signed_launchers_refuses_naming_setup`
  and `run::tests::a_failed_probe_refuses_before_the_queue_and_the_stage` red.
- Observation: a `mcp` process killed while a run is in flight leaves that run's stage directory and, for a
  container, its VM — `Stage`'s `Drop` and the stopper do not run on SIGKILL; the native sweep cleans native
  leftovers at the next native stage, nothing sweeps `work/container/` — Track 7 or the plugin should
  decide.
- Observation: the repository's AGENTS.md says the repo's `Commands` need a "completed `setup`" for the
  integration tests; these tests do their own `setup --launchers`, and the container ones need only Apple
  `container` with `alpine`.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
