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

# Task: How many runs at once, and what they use

| Field | Value |
|---|---|
| Status | Done |
| Created | 2026-12-27 |
| Author | Danilo Borges |
| Issue | pending |
| Plan | [Plan-007](../plans/007-the-app-is-the-package.md), Track 4 |

---

## Context

The track is "Admission and usage" in the plan; its design is in "How many runs at once" and "What the sandbox uses", and its acceptance is the
track's own text.

It writes `crates/core/src/policy.rs`, `queue.rs`, `drive.rs`, `state.rs`, `status.rs`, `backend.rs`, `src/run.rs`, `src/setup.rs`,
`src/backend/`, a new module of the binary that reads the machine, `crates/ffi/src/`, their tests and `docs/reference/`. In the app and in the
plugin only what the new form of a value needs to go on working: what is drawn of it is Track 5's.

Gate: that of [Track 1](./055-one-executable.md), with the Swift packages' tests and `claude plugin test` over the app's plugin.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | A working day's readings of memory and pressure, one a minute | S |
| 2 | P0 | The machine's numbers, read by the binary and handed to the core | S |
| 3 | P0 | `queue.maxConcurrent` optional, and the rule of admission | L |
| 4 | P0 | The native lock taken before the slot | M |
| 5 | P0 | What a waiting run waits for, and the refusal of one that waited too long | S |
| 6 | P0 | The usage of a run: its cost measured, the sample published, the status document | L |
| 7 | P0 | The acceptance, over real runs | M |
| 8 | P1 | A review with the security lens, with Track 5's | S |

## Decided for it

**The policy.** `queue.maxConcurrent` absent is the rule. A number is a limit below the rule, and zero is refused as before. The default policy
omits it; `memoryBudgetMiB` stays 4096. An existing file is not written.

**The rule**, evaluated under the queue's lock with one reading of the machine:

1. With no slot held, a run enters unless pressure is critical (4). Its ceiling is compared with the budget without the headroom, so that what an
   older policy admitted still enters.
2. With one or more held, another enters when pressure is normal (1), and the available memory covers its ceiling and what the ones at work may
   still take, with 128 MiB for each virtual machine, and leaves a tenth of the machine. What a run at work already uses is no longer
   available, so it is not asked for twice when its usage is known, and is asked for whole when it is not.
3. Never more than four, nor than half the processors, one at the least; nor past `maxConcurrent`; nor past the budget, in which each virtual machine
   counts its headroom.

A machine whose numbers cannot be read admits one run at a time.

**The status document**, still of version 1, since fields are only added and `heldMiB` counts what it always meant, what is reserved:

- `budget.maxConcurrent` stays a number: the most that can be at work now by rule 3 and the policy. `budget.automatic` is `true` when the policy
  gives none.
- `machine`: `memoryMiB`, `availableMiB`, `pressure` (`normal`, `warning`, `critical`) and `roomFor`, how many more runs of the default ceiling would
  enter now. Absent when it cannot be read.
- On a holder, `usage`: `memoryMiB` of the workload, absent for a backend that cannot tell; `hostMiB`, the footprint on the Mac; and `at`. Absent
  when there is no sample, or it is older than ten seconds.
- On a waiter, `waitsFor`: `slot`, `budget`, `memory`, `pressure` or `native`.

**The sample** is one file for a run in a folder beside the queue, written by rename, of the user alone, bounded when it is read, and removed with the
run or by the sweep of a dead one. It is text of ours alone: no word of the project is in it.

**Usage must fit in the 5% of a core** that an idle run may use. The `container exec` for each sample is measured first; past the limit, one `exec`
that stays and prints the value takes its place, and past that too the workload's number is left out and that is said here.

## Implementation order

- [x] P0 — items 1 and 2 (1 was ended by the maintainer, who settled the rule without it; the 209 readings taken are in the plan)
- [x] P0 — items 3, 4 and 5
- [x] P0 — item 6
- [x] P0 — item 7
- [x] P1 — item 8: the range was read with the security lens, one major finding, fixed

## Surprises & Discoveries

- Observation: before the change `cargo test --workspace` was green, and so were the library with `integration`, by module, and each `tests/*.rs` but `container_service`. The core's own tests failed once in that second set, over a
  fixture this track had changed by then, and were green in the first. Formatting, clippy, the check for Linux, the Swift packages and the plugin have no run from before.
- Observation: one sample by `container exec` costs 0.038 s of processor, 0.013 of its client and 0.025 of the runtime and the virtual machine (20 of them in 9 s). One `exec` that stays and prints a value every
  2 s cost 0.25 s in 20 s, 0.025 a value. Every 2 s that is 1.9% of a core against 1.3%.
- Ruling: one `container exec` stays and prints the number every 2 s, started 2 s after the command, and ended with the watch of the run — reverses the ruling of one `exec` for each sample: each of those moves the virtual
  machine's count of writes, which has the whole clone walked, and that was not seen on the small project measured first — a guest or a client that hangs, ends, floods or prints anything but a number costs the
  workload's number alone, and `hostMiB` is still said — cost if wrong: `memoryMiB` is missing for the rest of that run, since the client is not started again.
- Observation: a project of 60,000 files, a command that sleeps, 30 s of it, release builds in turns, three times each, as the run's process and its children in % of a core and moves of the count of writes. No samples: 2.30,
  2.58, 2.09, no children, 2 moves each time. One `exec` for each sample: 8.20, 3.20, 8.95, children 0.68, 0.90, 0.63, moves 12, 6, 11. One that stays: 2.92, 2.04, 2.46, its client under 0.01, 2 moves each time. The load
  was 3 to 19, and the runtime and the virtual machine are not in these numbers.
- Observation: what stays is a shell and its `sleep` in the cgroup `sup`, with the supervisor: the workload's `work` held `sleep 30` alone, so neither its count of processes nor its memory has them, and it moves the count of
  writes no more than nothing does. The workload can see them in a list of processes, as it sees every `exec` of ours, and cannot signal them, which are root's.
- Observation: after `stop` no client was left. After SIGKILL of the run's process, which ends nothing of its own, the client was there 1 s later and gone after 7, by its closed pipe. One that is itself stuck then stays, as the
  workload's own client would. A guest that floods stands still behind its pipe: 0% of a core and 13 MB for the client, and nothing grew.
- Ruling: the samples are in `<data>/usage/`, beside the queue directory and not in it — the app watches `queue/` through FSEvents and reads the whole status at every change, so a file there would make it read
  every 2 s for each run with no window open — cost if wrong: one more folder in the data directory.
- Ruling: the rule takes for what a run uses only what the host measured, the footprint, never the number the guest gave, which is shown and nothing more, and only for a virtual machine — a native run is asked for whole as
  long as it is at work, since a page that its processes share counts in the footprint of each and leaves the available memory once — cost if wrong: a run waits beside a native one for memory that the native one has taken
  already.
- Ruling: what the runs use is read before the machine is, both under the queue's lock — memory taken between the two is then asked for twice; in the other order it would be given twice — cost if wrong: a run waits a moment
  longer.
- Ruling: no new field for the headroom: an entry counts 128 MiB unless its `backend` is `macos-native` — the entries of 0.2.0 have no field and are virtual machines too, and one that cannot be told counts as one — cost if
  wrong: a later headroom of another size needs the field then.
- Ruling: every slot file that is held counts, also one past the limit — a limit can be lowered while runs work, and before this those past it counted for nothing — cost if wrong: none.
- Ruling: `heldMiB` stays the sum of the ceilings, without the headroom — the dossier says that it counts what it always meant — cost if wrong: Track 5's "reserved" is 128 MiB a run lower than what the budget is compared
  with.
- Ruling: the queue takes the native lock itself, from a file that the backend opens (`Backend::lock_first`), in the same loop, with one deadline, one cancellation and one waiting file — `status` and `stop` see the
  run while it waits, and the kernel frees both locks of a process that is killed — cost if wrong: `NativeBackend::stage_until` is now `stage_under(lock, …)`, and its own wait is gone with its test, which the
  queue's tests replace.
- Ruling: a native run that has the lock and sees a native run in a slot, or a holder that names no backend, as 0.1.2 writes it, lets go of the lock and waits again — versions up to 0.2.0 take the slot first and then
  wait for the lock, so each would have what the other waits for until both are refused, a minute at the least, and with one slot, the policy of every install so far, any two crossing runs do that — cost if wrong: a
  native run can start some 250 ms later, while the one before lets go of its slot, and waits for a container run of 0.1.2.
- Ruling: a native run keeps the lock while it waits for memory, for the pressure to pass or for a slot, as the order that was decided has it — cost if wrong: native runs of other data directories wait behind it although none is at
  work, and their refusal then says that another was at work or before them.
- Ruling: that native runs go one at a time is said once, in `Rule`, by a claim that goes alone, and the queue and the status both ask it — so `roomFor` is one at the most when the policy's usual backend is
  `macos-native`, and none beside a native run — cost if wrong: it cannot see the native run of another data directory.
- Ruling: the status reads the machine after the queue and what the runs use, as an admission does — else `roomFor` could count memory twice for a moment — cost if wrong: none.
- Ruling: the wait for the lock and the wait for the slot share one deadline, where each had its own — the run waits once — cost if wrong: a native run behind long ones is refused after its timeout or a minute, and not
  after twice that.
- Ruling: `tests/run_start.rs` said that a native run behind the lock has a slot and is prepared; it now says that it has none — that is what the track changes — cost if wrong: none.
- Ruling: `waitsFor` is kept in the waiting file, rewritten in place under the queue's lock when it changes — a rename would lose the lock that says the run is alive — cost if wrong: none seen.
- Ruling: `status::read` keeps its two arguments, for the tests under `src/packages/`, which are not this track's, and `read_on` takes the machine — cost if wrong: one function more.
- Ruling: files outside the list were changed for what does not compile or is not true without it: `crates/core/src/admission.rs` (new, the rule alone), `lib.rs` of both crates, `src/mcp.rs`, `src/stop.rs` (one test),
  `crates/core/src/run_data.rs`, and a comment of `data.rs`.
- Ruling: a debug build reads a made-up machine from the file that `EXPLOSIVE_SANDBOX_TEST_MACHINE` names, and every test over the binary gives it one with room — else a test with two slots would wait for the memory of the Mac
  it is on — a release build has no trace of it.
- Observation: the processor of a run of `sleep 10` minus one of `sleep 0`, its process and its children, release builds in turns, three times each: -0.01, -0.01 and 0.06 s before (0.24, 0.24, 0.26 against 0.25, 0.25, 0.20);
  0.15, 0.09 and 0.08 after (0.34, 0.31, 0.31 against 0.19, 0.22, 0.23). With the four samples' share of the runtime and of the virtual machine, some 0.1 s, about 0.2 s in ten where the aim is 0.5.
- Observation: `hostMiB` of four virtual machines at work at once was 235, 236, 547 and 525; `vmmap -summary` said 235.6, 235.7, 546.8 and 524.4 MB, and `footprint` 236, 236, 547 and 524. Under 1% apart. `memoryMiB` was 1, 1, 144 and
  145 for two that slept and two that held 150 MB.
- Observation: on this Mac's own readings (24 GiB, 71% available, normal pressure) and a policy with no number, four container runs were at work and the fifth waited for `slot`. One `status` took 0.01 s.
- Observation: six native runs at once over one data directory and one slot, three of the release build of before, which takes the slot first, and three of the new one, three times over: all 18 `ok`, none waited over 2.7 s. Without
  the giving back of the lock the test of it fails at its 20 s.
- Ruling: a workload that frees memory right after a sample leaves up to that much counted as used, for 2 s, or 10 when its owner is suspended, and memory it fills with what compresses is available again until it is
  written anew — the rule can then let one run more in than the ceilings of all would allow — what still holds is each ceiling, the count of four, the policy's budget over all of them, and the pressure, which is read again
  for the next — cost if wrong: at the worst the Mac swaps for as long as runs that add up to the budget last.
- Ruling: a slot that is held and cannot be opened refuses the run, but for a link, which holds none — taken for free it would let one more in — cost if wrong: none seen.
- Ruling: the binding gives the new fields to Swift with defaults, and the app draws none — Track 5 draws them, and nothing in the app had to change to compile — cost if wrong: none.
- Ruling: in the app, more runs at once is told as looser only below four, and a policy that no longer has a number reads "as the memory allows, four at the most" — the core lets no more than four in, whatever the number, and the app takes the four from the binding
  (`mostAtOnce`).
- Observation: `AcceptanceTests` of `SandboxKit` give FSEvents 2 s, and fail now and then on this Mac while `fseventsd` is at 100% of a core and more: over the binary of before too, with the same two tests, and those pass over both in
  another run. The Swift side was the new one each time, so that clears what writes and not what reads; the whole package passed, 110 and 31 tests, in two of its four runs, the last over the final code.
- Observation: over real containers and a machine that was made up, 24 GiB with 3000 MiB available, a second run waited for `memory`, and with 20000 MiB and a warning, for `pressure`; each entered within the seconds after the machine was
  made well. One with a timeout of 1 s that waited its minute was `refused`: "queue wait ended after 60.0 s without enough memory: what the machine had available did not cover this run and what the ones at work may still take".
- Deferred minor: a run with a large ceiling can wait in vain behind small ones, since there is no order of arrival and a newcomer tries more often than one that has waited — it was so before this track, and with several slots
  the moment at which nearly all are free is rarer — cost: such a run is refused after its timeout or a minute; the review saw 155 runs of 512 MiB pass one of 3000 in 15 s.
- Deferred minor: a native run that is suspended while it waits for memory or a slot keeps the user's native lock, and holds no slot — cost: native runs of every data directory are refused, with "another was at work or before it",
  for as long as it is suspended.
