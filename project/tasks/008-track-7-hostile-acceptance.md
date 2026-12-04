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
| gradual memory bomb, ceiling 512 MiB | `oom`, peak 512 MiB, memory `hard` | not run — the ceiling is `soft` (guardrail); first run gave `oom` at 777 MiB |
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
- Decision (maintainer, plan Decision Log): the native memory-bomb row left `scripts/acceptance.sh` —
  the guardrail admits a hostile workload only where `enforced` is `hard`; the small native memory
  integration test stays.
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
- Ruling (CLI/MCP implementation, a ruling of the run, not a maintainer decision): `Queue::acquire_unless`
  (queue.rs) takes a `cancelled` check beside the deadline and `acquire` calls it with `|| false`;
  `run_text_unless` (run.rs) is the cancellable entrance and `run_text` stays the CLI's — cost if wrong:
  one more public queue method.
- Ruling (same run): the queue wait is `max(timeout, 60 s)` and past it the refusal reads "queue wait ended
  after N s without a free slot" — unkeyed, since no policy key is at fault. `drive` takes the wait as a
  parameter so a unit test uses 300 ms, not 60 s.
- Ruling (same run): the pending cap counts runs waiting and running (4), and the refusal for the fifth is
  an unkeyed `refused` verdict (a result, not a tool error), no backend — cost if wrong: a client that
  expects an error frame gets a verdict.
- Ruling (same run): rmcp already drains in-flight work for 5 s after stdin closes, so the runtime's own
  `shutdown_timeout` is 500 ms (not 5 s): the server exits about 5.5 s after stdin closes with a run it
  cannot stop. A run in progress is abandoned, not stopped (the native launcher child may finish alone).
- Ruling (same run): `data::check_private` checks the data directory, its `policy.json` and `launchers/`
  by `fstat` on descriptors opened with `O_NOFOLLOW` (a link is refused), owner = effective uid and no
  group/other WRITE bit (read bits are allowed: a 0755 directory passes). `run` calls it before the policy
  is parsed; a `--policy` file outside the data directory is not checked. A part that is absent passes.
  The owner branch has no test (needs another user); the mode branch has.
- Observation: the native `RunLock::take` wait (native.rs, frozen) still has no deadline and no
  cancellation check; a cancelled call that is already past the queue waits there. Fits the parked slice.
- Observation: the MCP-level tests reach the queue only on a backend that probes, so they run under
  `--features integration` with signed launchers; the unit tests in run.rs prove the same cancel and
  deadline paths without a backend.
- Decision (maintainer): native — a spike stacking a second sandbox profile that denies LaunchServices;
  if it fails, `filesystem`/`network`/`tree` report `best-effort`; F2–F5 are fixed either way. Container
  disk — Apple `container` 1.7.1 has no VM disk option and `/work` is a host bind mount, so a policy key
  `diskMiB` with a `disk_limit` verdict.

- Ruling (container follow-up, implemented): with `--read-only` the rootfs refused `mkdir /run/es`, so the
  gate's directory is its own `--tmpfs /run/es` that setup `chmod 755`s before `mkfifo` — uid 1000 can open
  the FIFO but, the directory being root's and the FIFO root's, cannot replace it — cost if wrong: a
  workload could write into `/run/es` if the mode were left at the tmpfs default 1777.
- Ruling (container follow-up): masks are normalised inside `compile_mask` (leading `./`, doubled and
  trailing `/` dropped), so policy load and `Stage` (frozen, it calls `compile_mask`) agree with no edit to
  `stage.rs`; a mask left with a `.` or `..` component, or with none, is refused — cost if wrong: a policy
  that spelled `a/./b` stops loading.
- Observation: the review's late-fork evasion (`watch.sh`) cannot yield `pid_limit` after the fix: the
  kill at the head of the counters exec leaves the watcher (which detects the exec by polling `/proc`)
  no time to fork, so the verdict is `ok` and `late` is never written.
- Ruling: the `watch.sh` test asserts the property — `late*` never in `changedFiles`, verdict `ok` or
  `pid_limit` — rather than `pid_limit`; passed 3/3, and went red with the counters read moved before
  `cgroup.kill` — cost if wrong: none, `pid_limit` was never the property.
- Ruling: `container_infinite_loop_times_out_from_the_host`'s wall bound widens 10 s → 20 s — under the
  parallel suite it took 10.008 s (a dozen VMs booting), alone 4 s; the verdict and `durationMs` remain
  the proof — cost if wrong: a host timeout slower by up to 10 s would go unseen by that bound.

## Closure

- [ ] Run `/vibe-ops:close-task` — do not just delete this file. Stays unchecked until closure actually
      runs; a dossier that looks otherwise finished but has this box open is not done.
