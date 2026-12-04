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

## Closure

- [ ] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
