---
vibe-ops-template: task@3
---

# Task: Track 7 — hostile acceptance and security review

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-04 |
| Author | Danilo Borges |
| Issue | none — the repository has no remote until the release track |
| Plan | Plan-001 (explosive-sandbox milestone 1), Track 7 |

---

## Context

Plan text: *"The full acceptance table on this Mac, with Activity Monitor's memory pressure staying out
of red; then a security review of the whole branch. Acceptance: the table, plus every review finding
fixed or recorded here with its reason."*

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | `scripts/acceptance.sh` — the table through the built binary, `memory_pressure` sampled every 0.5 s during each row | S |
| 2 | P0 | the table run on this Mac, results below | S |
| 3 | P0 | security review of `main..plan-037`, split by concern, findings triaged | L |

## The table (release build, `scripts/acceptance.sh`, 2026-12-04)

| Row | apple-container | macos-native |
|---|---|---|
| gradual memory bomb, ceiling 512 MiB | `oom`, peak 512 MiB, memory `hard` | `oom`, peak 777 MiB, memory `soft` |
| infinite loop, timeout 3 s | `timeout`, 4.6 s wall | `timeout`, 3.6 s wall |
| fork bomb | `pid_limit` (pids 64) | `refused`, key `pids`, never run |
| tree-sitter with a `.dylib` grammar | not applicable | `ok` (`parse`), original untouched |
| `curl`/`wget` to 1.1.1.1, offline | `exit_nonzero` | `exit_nonzero` |

Memory pressure stayed `normal` on every row (`memory_pressure -Q`, sampled every 0.5 s). The
original project's checksum was unchanged after the whole table. No container or launcher process was
left running.

## Surprises & Discoveries

- Observation: `tree-sitter fuzz` always recompiles the parser through `xcrun`, which refuses to run
  inside App Sandbox (`xcrun: error: cannot be used within an App Sandbox.`), even with `--lib-path`.
  A compiler is therefore unavailable to any native workload. Evidence: the fuzz row's first run,
  `exit_nonzero` in 110 ms with that stderr; `tree-sitter parse --lib-path ./tiny.dylib` in the same
  clone returned `ok` with the parse tree.
- Ruling: the tree-sitter row proves its property — a macOS binary loading a `.dylib` grammar from the
  clone, original untouched — with `parse`; a fuzz harness must be built on the host and run as a
  binary — cost if wrong: the plan's success criterion names fuzzing, and a user who expects
  `tree-sitter fuzz` to work natively is refused by the toolchain, not by us. The docs must say so.
- Observation: the native soft ceiling overshoots by up to one allocation step. The gradual bomb
  doubles its string every 0.2 s; the watcher (50 ms) saw 777 MiB against a 512 MiB ceiling before it
  killed. The verdict reports the real peak, so it does not lie.
- Observation, fixed in this track: `macos-native` accepted a spec asking `limits.pids` and ran it with
  no process limit (`enforced.pids: none`) — against the invariant "refuse, never fall back". Evidence:
  `{"argv":["/usr/bin/true"],"backend":"macos-native",…,"limits":{"pids":64}}` → `ok`. Now a native
  spec that asks `pids` or `cpus` is refused naming the key; the policy's own defaults still apply
  silently (they are the user's, and `enforced` reports what held). Test:
  `a_limit_native_cannot_enforce_is_refused_when_asked`.
- Ruling: the native memory-bomb row runs, although the repository guardrail says a hostile workload
  runs only where `enforced` is `hard` for what it exhausts — the plan's table names the row
  explicitly, and the bomb is gradual (one doubling per 0.2 s) so the watcher stays ahead of the Mac —
  cost if wrong: on a Mac under load a faster bomb could push memory pressure up before the kill.
- Observation: the container fork-bomb row was first refused with "the spec needs `project`, `files`,
  or both" — a spec with neither is refused on every backend. The script now passes the fixture.

- Reviewed: d8aa8b4..4212233, security lens, three reviewers split by concern. Reports
  (not kept in the repository): `sec-native.md`, `sec-container.md`, `sec-cli-mcp.md`.
- Observation: reproduced in the main loop — a project that ships `Z.app` (host-cloned, so no
  quarantine) escapes App Sandbox through LaunchServices: the workload `/usr/bin/open -g -j -n Z.app`
  got verdict `ok` with `filesystem: clone`, while Z ran as the user outside every sandbox and wrote a
  file into the original project. Parked for the maintainer (plan Open questions).

### Follow-up after the whole-branch review

- Ruling (container, finding 1 — the second instance of *a process escapes the run*, now in the guest):
  the counters exec first writes `1` to `work/cgroup.kill` and waits for `cgroup.events` `populated 0`
  (bounded, else the run is refused), then reads; `tree: contained` then holds before the read, not
  only after `container stop` — cost if wrong: none.
- Ruling (container, finding 2, part a): the container runs `--read-only --tmpfs /tmp` (probe line
  `rootfs-readonly`), so the guest's own disk takes no writes; the bound on `/work` waits on the
  maintainer — cost if wrong: a workload expecting a writable `/` outside `/tmp` and `/work` fails.
- Ruling (container, findings 3–5): a mask with a trailing `/`, `./` or `//` is normalised at load, and a
  mask that still contains `.` or `..` components is refused; the native refusal names `none` instead
  of a field `Enforced` lacks, and `resolve`'s doc lists `pids`/`cpus`; the workload runs with
  `exec -- "$@"`.
- Ruling (CLI/MCP, findings 1, 2, 4): the queue wait gets a deadline (the run's timeout, at least 60 s)
  and refuses past it; `sandbox_run` checks rmcp's cancellation token in the queue loop and before the
  stage and the run; at most 4 `sandbox_run` calls are pending, the rest refused at once, so
  `sandbox_validate` stays answerable; the server shuts down with a 5 s timeout. The data directory,
  `policy.json` and `launchers/` must be owned by the user with no group or other write bit, checked
  through descriptors at `setup` and at every run. Schema errors are collected with `take`.
- Parked: the native slice (findings F1–F5) waits on the maintainer's answer about the native backend;
  F2–F5 fit the track and are queued behind it. The acceptance script's native memory bomb against the
  repository guardrail is a question too.

## Closure

- [ ] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
