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

# Task: What a run costs

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-27 |
| Author | Danilo Borges |
| Issue | pending |
| Plan | [Plan-007](../plans/007-the-app-is-the-package.md), Track 3 |

---

## Context

The track is "What a run costs" in the plan; its design is in "The cost of a run", and its acceptance is the track's own text. It settles the
plan's "Carried" items for Track 3. The watch over the disk is done (`Pace`, `src/backend/container.rs`) and is not touched.

It writes `src/stage.rs`, `src/run.rs`, `src/request.rs`, `src/lib.rs`, `src/backend/container.rs`, `src/packages/npm.rs`,
`crates/core/src/journal.rs`, `crates/core/src/data.rs`, their tests, and what `docs/reference/` says of the data directory. Not the app,
not the plugins, not the queue.

Gate: that of [Track 2](./056-a-process-per-run.md).

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The baseline, measured before any change: the time to the answer on a project of some 17,000 files, by step | S |
| 2 | P0 | The trash: a stage that ended is renamed into it, and a process of low priority empties it after the answer | L |
| 3 | P0 | One probe before the queue, the second only after a wait, with `image ls -q` | S |
| 4 | P0 | The journal read from its end, and no line taken whole whatever its length | M |
| 5 | P0 | A link of `node_modules` that leads to another version than the lockfile's leaves a doubt | M |
| 6 | P1 | The cost of the check of `container`'s signature, measured, and run beside other work where that skips nothing | S |
| 7 | P0 | The acceptance's measurements, and the ten minutes of four runs in a loop | S |
| 8 | P0 | The security review on the strongest model | M |

## Decided for it

- **The order at the end of a run**: its virtual machine or processes are gone, its image is detached, the stage is renamed, the slot is released,
  the line is written, the answer printed, and only then the process that deletes is started.
- **The trash is `work/trash/` in the data directory**, of the user alone, on the volume of the stages. A stage goes in under its run's name.
- **Only the directory this run made is renamed.** The entry is compared, device and inode, with the descriptor held since it was created. When they
  differ, when the rename fails, or when four stages are there already, the run deletes its own through its descriptors, as before, and
  before it releases the slot. A stage whose machine may still run is kept where it is, as before.
- **The process that deletes** is this executable with a hidden command, in a session of its own, at the lowest priority, with no standard input, output or
  error open to the caller's. It takes one lock with no wait: when another holds it, it ends. It deletes one stage after another until the
  trash is empty, with the helpers of `src/stage.rs` that follow no link, and ends. It is started by a run that put something there or that found something
  there, never by `status` or by a command that only reads.
- **The trash holds only what may be deleted.** Nothing reads from it and no path in it is ever given to a run.
- **A journal's line has a bound for a reader** of what the writer can write, never less; a longer one is passed over, and memory never holds more than
  the bound.

## Implementation order

- [x] P0 — items 1, 3 and 4
- [x] P0 — item 2
- [x] P0 — items 5 and 6
- [x] P0 — items 7 and 8

## Surprises & Discoveries

- Observation: the baseline by step, of `/usr/bin/true` on an invented project of 17,000 files (98 MB), while other work kept the machine busy (load
  average 24 to 32). In a container the stage began after 0.25 to 0.7 s, took 0.4 to 0.7 to make and 0.65 to 0.9 to hash, the command 1.1 to 1.6, and the
  deletion 2.4 to 3.8 of an answer after 6.9 to 7.6. In a native run the stage began after 0.1 s, took 0.5 to 1.2 to make and 0.9 to 1.3 to hash, the
  command 0.1, and the deletion 3.4 to 14.9 of an answer after 5.5 to 16.7. The deletion is the largest step of both.
- Observation: `container image ls` takes 0.13 to 0.15 s, `image ls -q` 0.01 to 0.02, `system status` 0.02 to 0.09, `image inspect` 0.05, and `codesign` with the
  requirement 0.09 to 0.10.
- Observation: `container run` fetches an image that is not there, and has no option that forbids it (1.8.0, `container run 127.0.0.1:1/none:1` tries the
  network for 43 s, then "Connection refused"). So a run that relied on the later failure would download an image nobody asked for.
- Ruling: `image ls -q` is asked again just before every `container run`, waited or not, and `system status` only when that listing does not have the image —
  the observation above, and the backend's own rule that it never pulls; it needs no notion of whether the run waited — 0.02 s for each run.
- Ruling: a line of the journal has at most 256 MiB, for the reader and for the writer. A run whose line would be longer is recorded as with `--secure`, without its
  text, and standard error says so — `outputBytes.max` has no ceiling in a policy, so no constant covers the writer unless the writer keeps to it; under the default
  policy the longest is some 160 MiB — a user who lets a run print hundreds of MiB loses that text from the journal, not from the verdict.
- Observation: the gap of the links was there for npm and for pnpm: Plan-010 had closed neither. Both tests failed before the change with no doubt recorded.
- Ruling: the doubt goes to the package the link leads to, as `other-version` in `doubtedList`, and the link stays with the tool's own work — the document has no field for a
  doubt about a link, and `doubted` stays the count of that list, which `verify` relies on — a reader sees which package is in the wrong place and not which link
  leads to it; naming the link would need a field.
- Ruling: `src/packages/npm/pnpm.rs` was changed too, which the list of files does not name — it is the submodule of `npm.rs` that reads pnpm's lockfile, and kept no version of
  what a folder or a package needs — none.
- Ruling: of pnpm the versions are read for the folders of the project and for the packages in the store, all entries of a package with different peers taken together. No doubt is told of a link
  the lockfile does not have there, of pnpm's hoisted ones in `.pnpm/node_modules`, of one whose entry is a folder, an address or a commit, or by a lockfile that is not as pnpm
  writes it — there the lockfile names no other version — such a link stays without a doubt, as before.
- Ruling: a pnpm lockfile with more than 262,144 needs vouches for nothing, as one with as many packages does — each costs more memory than its line — a project of that size loses
  the step `locked`.
- Ruling: two runs that end at once cannot both take the fourth place: a run holds the lock of the open folder `work/` for a look and a rename, and the process that deletes holds that of
  `work/trash/` — without the first, four runs that end together could leave seven stages; no lock file is made, so none is in the trash — a run that waits more than 250 ms for its turn deletes its
  own stage.
- Ruling: a stage is not put in the trash either when a process of the run may be alive, or when its disk image is still mounted after the detach — the process that deletes would work beside it, and a
  volume that did not let go is looked for by the place it was mounted at — such a run answers after its deletion, as before.
- Ruling: the process that deletes tries as a run does, through descriptors, and unlocks by path only what is then still there — a native run can leave an ACL that only a path undoes, which the
  emptying of `work/native/` undid before, and it would stay in the trash for good and take one of the four places — by path only in `work/trash/`, where no run may write.
- Ruling: the lowest priority is `nice` 20 and not macOS's background band too — measured on the 17,000 files, the deletion takes 1.6 s with the first and 7 to 10 with both, and a run makes a stage every
  1.3 to 2.4 s, so runs one after another would fill the trash and answer as slowly as before — on a busy machine the deletion competes for the disk.
- Ruling: `Stage` says where it goes, by `leave_to`, which `run.rs` calls on both backends — a stage made elsewhere, as by a test, is deleted when it is dropped, and `create_masked`, `create_masked_on_image` and
  `counted` are as they were — an entry that forgot the call would delete before its answer.
- Ruling: `drive.rs` and `native.rs` needed no change: the stage was already dropped before the slot, and a native stage is dropped after its lock.
- Observation: the signature of `container` costs 0.09 to 0.10 s for each run, once. Before it there is only the reading of the spec and the policy, a few milliseconds; everything after it starts `container`, waits for
  the queue, or makes the stage, which a backend that cannot run must not do.
- Ruling: so the check of the signature stays where it is. What was put beside other work is the question for the image's digest, 0.05 s, which is asked while the files are hashed.
- Observation: the time to the answer, `true` on the 17,000 files, release builds of before and after run in turns, five times each after a warm-up. In a container a median of 4.48 s before (4.39, 4.40, 4.48, and 7.42
  and 7.44 when the virtual machine took 3 s more to start) and 2.37 after (2.34, 2.37, 2.37, 2.37, and 5.32), which is 53%. Native, 3.08 s before (3.06 to 3.12) and 1.29 after (1.27 to 1.31), which is
  42%. So a native run answers in less than half the time, and one in a container misses half by 0.13 s: its command, with the start of the machine, is 1.05 s of both.
- Observation: the processor of `sleep 10` and of `sleep 0` in a container, three times each: 0.38, 0.37 and 0.38 s against 0.34, 0.35 and 0.33 before; 0.29, 0.26 and 0.28 against 0.24, 0.22 and 0.23 after. An idle run of ten
  seconds costs some 0.05 s more, where the aim is 0.5 at most.
- Observation: four loops of container runs on the 17,000 files for ten minutes made 331 runs, all `ok`. The trash was looked at 138,605 times and had four stages at most (78,484 times four, 56,018 three); it was empty
  3.3 s after the last run, with no stage left. The median answer there was 6.8 s: with four at once the trash is mostly full, and most runs delete their own.
- Observation: the library's unit tests take over 120 s of processor in one process, on the unchanged tree too, so under that limit they have to be run by module.
- Observation: the same with the final build, in turns with the one of before: a container run 2.26 s against 4.34 (52%), a native one 1.26 against 2.99 (42%), medians of five.
- Ruling: 52% of the time of before is taken as the half that the track asks of a container run — what is left is the start of the virtual machine
  and the hashing of what ran, and neither is given up for a number — cost if wrong: some 0.1 s a run.
- Ruling: the record does not name the link that leads to another version; its package has the doubt — a field more in the journal is easier to add
  than to take back — cost if wrong: a reader has to look for the link.
- Observation: the security review found one blocker, one major point, two minor ones and three notes, and all are mended. The blocker was new in this
  track: each dependency of a `pnpm-lock.yaml` kept a copy of its holder's key, so a file of 400 KB took 2.2 GB of the Mac's memory, outside every
  ceiling. A holder's key is now held once and told by its place in the text: 18 MB for the same file.
- Ruling: a yes to the network is for one folder, which the program resolved and the question showed whole, and `--network-approved` carries it —
  the question showed the model's own path, which can be a link or too long to read — cost if wrong: a path over 400 characters, or with a character that is
  not shown, is compared offline with no question.
- Ruling: a stage that cannot be deleted is renamed out of the way, four at the most, and every run says where it is — cost if wrong: up to four stages stay on
  the disk until the user removes them.
- Ruling: what the schema says of `env` names the place and never the value — cost if wrong: a wrong type there is a little harder to see.
- Observation: the second look, at the fixes alone, found the first class again in an older line: a key of 2 MB under `packages` was hashed for each line below
  it, and held a run for minutes before it started. The rule now is that a key of a lockfile is hashed and copied once, and never for a line below
  it; a test has keys of 4 MB over 200,000 lines in each section. What the lockfiles of a project need is counted over all of them.
- Deferred minor: a cancelled run is not asked about while one lockfile is read. One of 22 MB takes 0.8 s.
