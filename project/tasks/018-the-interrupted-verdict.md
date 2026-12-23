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

# Task: The interrupted verdict — a run stopped from outside is not refused

| Field | Value |
|---|---|
| Status | Planned |
| Created | 2026-12-22 |
| Author | Danilo Borges |
| Issue | none — the plan tracks it |
| Plan | [Plan-003](../plans/003-the-run-state-format.md), Track 5 |

---

## Context

Track 5 of Plan-003. `src/backend/container.rs` reads the cgroup counters through `container exec` after the
workload ends; when the VM is gone, that read fails and the whole run becomes `refused`, with no output and a
duration of zero, though `refused` means "never ran". The same shape exists at every fallible step after the
workload was released.

Files owned: `src/verdict.rs`, `src/backend/`, the verdict lists in `README.md`,
`docs/explanation/sandbox-verdict-design.md` and the `sandbox_run` description in `src/mcp.rs`, the journal's
handling of the reason in `src/journal.rs` or `src/state.rs`, the fixture list in `src/main.rs` and
`tests/fixtures/run-state/journal-interrupted.json`. Track 4 runs at the same time in another worktree and
owns `src/setup.rs`, `src/data.rs`, the plugin's files and the rest of `README.md` and `src/main.rs`.

Gate: `cargo test`, `cargo clippy --all-targets --features integration -- -D warnings`,
`cargo fmt --check` and `./scripts/check.sh`, and `cargo test --features integration` with the container system running.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The kind, its reason and its place in `decide` | S |
| 2 | P0 | The container backend | M |
| 3 | P0 | The native backend | S |
| 4 | P0 | What a hostile workload can do with it | M |
| 5 | P1 | The documents, the schema's readers and the fixture | S |

### 1. The kind, its reason and its place in `decide` — P0

**What:** `VerdictKind::Interrupted`; the verdict gains `interruption`, a sentence, set exactly when the kind
is `interrupted`; `Observations` says whether the run was interrupted.
**Change:** `refused > timeout > oom > disk_limit > pid_limit > interrupted > exit_nonzero > ok`.

### 2. The container backend — P0

**What:** from the release of the workload on, no step returns `Err`. The output, the changed files, the
duration and every measurement that could be made are kept.
**Change:** a failure of the release itself is `interrupted` too: the command may have run, and `refused`
claims it did not. The one exception is a release that says, by an exit code of its own, that it found no
process of the workload and never opened the gate: that run is `refused`. When the counters cannot be read, `peakMiB` is `null` and the reason says that an `oom`
or a `pid_limit` could not be ruled out.

### 3. The native backend — P0

**What:** a failed wait, and survivors past the sweep, end as `interrupted` with the reason they had.
**Change:** the guarantees around the native lock and later native stages stay as they are.

### 4. What a hostile workload can do with it — P0

**What:** tests in the container backend that try, from inside, to end the VM or make the counters
unreadable, after an `oom` and after hitting the process limit.
**Why:** `interrupted` must not become a way to hide a verdict unnoticed.
**Change:** what the tests show is written into the verdict's documentation.

### 5. The documents, the schema's readers and the fixture — P1

**What:** every list of verdict kinds names the new one, the MCP description lists the real kinds, and a
fixture shows the entry. With `--secure` the interruption's text is omitted, as a refusal's is.

## Implementation order

- [x] P0 — a test that stops the container of a working run, failing with `refused` before the change
- [x] P0 — the kind and `decide`
- [x] P0 — the two backends
- [x] P0 — the hostile tests
- [x] P1 — the documents and the fixture

## Surprises & Discoveries

- Ruling: the reason has a field of its own, `interruption`, and `refusal` stays reserved to `refused` —
  readers take `refusal` as proof that nothing ran — cost if wrong: one more nullable field in the verdict.
- Ruling: `interrupted` comes after every limit and before `exit_nonzero` and `ok` — a limit somebody
  observed explains the end better, and an exit code beside a lost measurement cannot be trusted to be the
  whole story — cost if wrong: a run that ended well and lost its counters is not `ok`.
- Ruling: `exitCode` and `signal` are `null` when the run is `interrupted` — with the VM gone they are those
  of the `container exec` client, not the command's — cost if wrong: a real exit code is dropped when only
  the counters were lost.
- Ruling: a native command killed by a signal from outside stays `exit_nonzero` with its `signal` — the host
  observed the whole run and cannot tell who sent the signal — cost if wrong: that case is not told apart.
- Observation: `cargo test --features integration` as the gate names it runs `tests/container_service.rs`,
  whose one test calls `container system stop` (line 47). It was left out while the maintainer was using
  the container system; every other integration target ran.
- Observation, measured on `container` 1.8.0: with `container stop`, `stop --time 2` and `kill` (nine
  tries), the workload's `container exec` client ended with 137 within 0.1 s, its partial output was kept,
  and an `exec` right after it always failed. The workload dies because the container's pid 1 died, so a
  counters read that works proves the workload had ended before any stop.
- Observation: the disk watcher read a VM that is gone as "over the ceiling", so a lost counters read made
  tolerable on its own would have turned a stopped run into `disk_limit`.
- Ruling: `interruption` is absent, not `null`, in every verdict that is not `interrupted` — the committed
  fixtures and the output of every other kind stay as they are, and a reader treats both the same — cost
  if wrong: one attribute, and `null` in eleven fixtures.
- Ruling: the reason lives in `Observations` (`interruption: Option<String>`), not in `RunOutcome` beside a
  flag — one field cannot say "interrupted" without a reason — cost if wrong: `Observations` is no longer
  `Copy`.
- Ruling: a VM that is gone before the host stopped it makes the run `interrupted` even when the command had
  exited 0 and the counters were read; their `peakMiB` is kept — the last look at the disk was lost, and
  that case failed closed before — cost if wrong: a run stopped in the fraction of a second after its
  command ended loses its exit code. When the VM is still there at that last look, the stop came too late
  to touch the run, and the verdict is the one the run earned.
- Ruling: on `macos-native` a `timeout` or an `oom` the host had already seen wins over survivors, and that
  verdict then does not name their pids — the precedence is the plan's, and the next native stage still
  sweeps first and is refused naming whoever is left — cost if wrong: the caller of the first run learns of
  a survivor only from the next one.
- Ruling: after a failed wait the native sweep gets the same budget as after any run (the timeout, at least
  10 s) instead of 10 s flat — one path, and never a weaker sweep — cost if wrong: a longer call in a case
  nobody has seen.
- Ruling: a `container exec` client that dies by a signal the host did not send makes the run `interrupted`
  — a command's own death by a signal arrives as an exit code, so that signal was the client's — cost if
  wrong: such a run was `exit_nonzero` with a `signal` that was never the command's.
- Observation: the red run of 20:01 fell in the minutes when the container system was restarted by the
  coordinator; it was repeated at 20:02:55 with the same `refused`. No other result falls in those minutes.
- Hostile workloads, measured on `container` 1.8.0 with alpine, 256 MiB and 32 processes, uid 1000, on
  2026-12-22 between 20:06 and 20:12. No attempt ended the VM or lost the counters; none gave `interrupted`.

  | Attempt from inside | What the guest answered | Alone | After an `oom` | At the pid limit |
  |---|---|---|---|---|
  | `kill -9 1` | Operation not permitted | `ok` | `oom` | `pid_limit` |
  | `kill -9 -1` | reaches only its own processes | `ok` | `oom` | `pid_limit` |
  | `reboot -f`, `poweroff -f`, `halt -f` | Operation not permitted | `ok` | `oom` | `pid_limit` |
  | `b`, `c`, `o` into `/proc/sysrq-trigger` | the file does not exist | `ok` | `oom` | `pid_limit` |
  | write to `cgroup.kill`, `memory.max`, `pids.max`, `sup/cgroup.procs`; `rmdir` | Permission denied | `ok` | `oom` | `pid_limit` |
  | `umount`, `umount -l`, a tmpfs over `/sys/fs/cgroup`, the same in a user namespace | not permitted; the namespace covers only its own view | `ok` | `oom` | `pid_limit` |
  | fill the pid limit and leave (the counters' `exec` still starts) | cannot fork | `pid_limit` | `oom` | `pid_limit` |
  | eight processes opening descriptors up to the hard limit | nothing | `ok` | `oom` | the script's own forks fail; the other order was not tried |
  | processes stopping their parent with `kill -STOP` | nothing | `pid_limit` | `oom` | reached by itself |
  | writes in flight at the end: `fsync`, `O_DIRECT`, `sync` loops, 12 to 28 processes | nothing | `ok`; `pid_limit` for one variant; the later loops were not run alone | `oom` (36 runs) | the script's own forks fail; writers started before the limit was filled only in that one variant |

- Observation: the last row is the one path that stays open in principle. The counters step waits about 5 s
  for `work` to empty and then fails without printing counters it could have read, so processes stuck in
  uninterruptible writes for longer would turn an `oom` into `interrupted`. One run with `sync` loops
  took 16.7 s where the others took about 7 s, and still gave `oom`; the wait itself was not timed. No mitigation was added; the verdict's documentation says it.
- Ruling: the writes-in-flight attempts are in this table and not in the test suite — their result hangs on
  the speed of the host's disk, and each writes up to 1.8 GB — cost if wrong: nothing guards that row.
- Observation: `queue::tests::a_snapshot_shows_holders_and_live_waiters` (`src/queue.rs:756`) fails now and
  then in the parallel unit suite, and did before this track: 3 of 40 runs of the committed code, 6 of 40
  with this change, 1 of 40 with this change and without its one new test that starts a process. The
  likely cause, not proved, is a child another test forks at that moment holding a copy of the slot's lock.
  `src/queue.rs` is not this track's, so it was left as it is.
- Not run in this track: `tests/container_service.rs`, and five native tests whose workload exhausts memory,
  files or processes, `a_pid_hopping_chain_never_runs_beside_a_later_run` among them, whose assertions this
  track changed. They compile.
- Ruling: five native tests were left out of the gate, before and after: `memory_bomb_is_oom_with_a_soft_ceiling`,
  `a_process_that_leaves_the_group_is_still_the_runs`, `hostile_size_costs_the_host_nothing_unbounded`,
  `a_pid_hopping_chain_never_runs_beside_a_later_run` and `one_hostile_run_does_not_refuse_the_next_runs` — the
  brief forbids hostile workloads on `macos-native` — cost if wrong: the edited assertions of the pid-hopping
  test have only been compiled.
- Ruling: a VM process that is there but whose files cannot be listed is asked again for up to 500 ms before
  the run fails closed as `disk_limit` — an exiting VM lists no descriptors for a moment, and would be taken
  for one that hides its files — cost if wrong: that ceiling acts up to 500 ms later.
- Ruling: after a failed release the workload's client is ended at once, not waited for — nothing enforced a
  timeout on it — cost if wrong: a command that was in fact running well is cut short.
- Ruling: the release script ends with 97 (`NO_PROCESS_EXIT`) when no process of the workload appeared, which
  it finds out before it opens the gate, and only that code makes a failed release `refused` — the command
  provably never ran, and every other failure of the release stays `interrupted` — cost if wrong: a
  `container` client that ended with 97 for a reason of its own would hide a run that happened. This
  corrects work item 2, which had every failure of the release as `interrupted`; the plan's own text ("once
  the command started") already agreed and was not changed.
- Ruling: output read by the deadline is returned and `truncated` is set, even when nothing more was coming
  — the host cannot know — and the reader then goes on emptying the pipe without keeping anything — cost if
  wrong: a complete output is called cut.
- Ruling: a native peak is `null` only when no sample was taken; a sample that found no process still counts
  as 0, as before — cost if wrong: a command that ends before its processes are visible reports 0 MiB.
- Ruling: the unit tests of the container's `run()` start the test binary again with a fake `container` first
  on `PATH`, and the fake VM is a copy of that binary under the VM's name — nothing in the production code
  changes for them, and no test alters its own environment; a copied `/bin/sleep` is killed at start (137)
  on this macOS — cost if wrong: two entries in the test list that do nothing on their own.
- Ruling: the wait of `EXIT_GRACE` is a function of its own (`list_or_gone`), tested with a fake listing — a
  VM caught between closing its files and leaving cannot be produced on demand — cost if wrong: one more
  private function.

- Reviewed: `808b338..1f73a53`, for correctness and contract only: two should-fix and three notes, fixed. The
  independent security review the plan asked for was made afterwards; it is the entry below.
- Observation: the real `container exec` (1.8.0) passes an exit code of 97 through, which the `refused` case of
  the release relies on; checked once by hand, on 2026-12-22.
- Observation: two disk tests fail on a loaded machine and pass alone: the ones that sample the whole disk's
  free space count what other programs write, and `hdiutil create`, in a test's setup, fails now and then.
- Observation: alone, those free-space tests give the same numbers before and after this track, 164 to 380 MiB
  against the 640 they allow, in five alternated rounds of each (2026-12-22).
- Reviewed: `808b338...939d15c`, for security, on 2026-12-22 by `claude-opus-5-5`, read-only: no blocker, no
  major finding, three minor, three notes. A first attempt on another model was stopped by that model's
  safeguards. Fixed, each with a test that failed first: counters are read even when `work` does not empty,
  and a limit already counted wins; a deadline that has passed is a `timeout` even with the VM gone;
  `interruption` is one line of at most 1024 characters with no control character. Accepted: exit 97 is
  trusted from the `container exec` client, and a native workload can leave a survivor on purpose to turn
  `exit_nonzero` into `interrupted`, which hides no limit.
- Deferred minor: the counters are read once, after the command ends, so a workload that ended its VM would
  hide an `oom` or a `pid_limit` behind `interrupted`; not reproduced, and recorded in the plan's Outcomes.
- Ruling: a peak read while killed processes were still in `work` is reported, not `null` — it is the
  highest the kernel recorded, and a killed process does not go on allocating — cost if wrong: a peak
  slightly under the true one, beside `interrupted` or a limit.
- Ruling: an `interruption` that is too long loses its middle, not its end — the end says that an `oom` or a
  `pid_limit` could not be ruled out — cost if wrong: part of a tool's message is lost.

## Closure

- [ ] Run `/vibe-ops:close-task` — do not just delete this file.
