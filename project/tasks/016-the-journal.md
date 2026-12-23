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

# Task: The journal — record, rotation, recent and --secure

| Field | Value |
|---|---|
| Status | Planned |
| Created | 2026-12-22 |
| Author | Danilo Borges |
| Issue | none — the plan tracks it |
| Plan | [Plan-003](../plans/003-the-run-state-format.md), Track 3 |

---

## Context

Track 3 of Plan-003, over the contract of [014](./014-the-run-state-contract.md). The plan's section "The
journal" is the spec.

Files owned: `src/journal.rs` (new), `src/main.rs`, `src/mcp.rs`, `src/data.rs`, the journal half of
`src/state.rs`, `tests/journal.rs` (new), `tests/fixtures/run-state/journal-*.json`, `README.md`,
`AGENTS.md`. Track 2 owns `src/queue.rs` and runs at the same time in another worktree.

Gate: `cargo test`, `cargo clippy --all-targets --features integration -- -D warnings`,
`cargo fmt --check` and `./scripts/check.sh`; the caller runs `cargo test --features integration`.
A security review on the strongest model reads the track before it merges.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | `journal::record`, the rotation and `journal::recent` | M |
| 2 | P0 | The calls at both entrances | S |
| 3 | P0 | `--secure` | S |
| 4 | P1 | The measurement, and the documents | S |

### 1. `journal::record`, the rotation and `journal::recent` — P0

**What:** one line per run in `<data>/journal/runs.jsonl`, at most two files.
**Why:** nothing records a run after it ends.
**Change:** `data::check_private` holds before anything is written. The directory is 0700 and the files
0600, opened through the directory's descriptor with `O_NOFOLLOW`, with the ownership and mode check the
queue directory has (reuse it, do not copy it). The lock covers the count, the rotation and the append. The rotation comes
first, when the file has 1000 lines or the line would take it past 64 MiB, so a file exceeds that size only
when a single line does. A file whose last line was cut by a crash gets a newline before the append.
`recent` returns `StoredEntry` values, newest first across both files, skips a line that is not an
envelope, and creates nothing.

### 2. The calls at both entrances — P0

**What:** every verdict `run` and `sandbox_run` return is recorded, the pending-cap refusal and the
unreadable spec included. A failure to record goes to stderr and changes neither the verdict nor the exit
code.
**Why:** `src/run.rs` has no single return.
**Change:** in `sandbox_run` the mint and the record run on a blocking thread, for the pending-cap refusal
too. Those refusals go one at a time, behind an async lock taken before the thread: a blocking thread for
each would undo the cap that refused them.

### 3. `--secure` — P0

**What:** a flag on `run` and on `mcp`; `JournalData` gains `omitted`, absent without the flag.
**Why:** the maintainer wants everything or nothing, with no redaction.
**Change:** as the plan's section says; one more fixture shows it.

### 4. The measurement, and the documents — P1

**What:** the size in bytes of a real line at the truncation limits, default and maximum, plain text and
worst-case escaping, written here. `README.md` documents the journal, what it stores and `--secure`; the
source-of-truth table in `AGENTS.md` gains the journal's row.
**Why:** the plan asks for the number, and a user must know that output is written to disk.

## Implementation order

- [x] P0 — `src/journal.rs`
- [x] P0 — the entrances
- [x] P0 — `--secure`
- [x] P1 — the measurement and the documents

## Surprises & Discoveries

- Superseded on 2026-12-22 by the maintainer, who asked for it on every surface: `--secure` is a flag of the two commands, not a field of the run spec — the maintainer asked for a
  flag, and a field would change the published spec — cost if wrong: an MCP client cannot ask for it on one
  run.
- Ruling: `--secure` keeps the project's path and identifier — they say which project ran, and hold nothing
  the caller typed as a command — cost if wrong: a path that is itself sensitive is recorded.
- Ruling: `record` and `recent` take the data directory, not the journal directory — `record` needs it for
  `check_private`, and one meaning serves both — cost if wrong: Plan-004 passes the other path and reads an
  empty journal.
- Ruling: `O_APPEND` is set with `fcntl` after `queue::open`, which does not pass it — the queue's opener is
  reused with only its visibility changed — cost if wrong: one unsafe call more than a flag on the opener.
- Ruling: `recent` applies the journal directory's ownership and mode check, takes the lock shared only to
  open both files, and does not call `check_private` — it writes nothing, and a rotation between the two
  opens would show one file twice — cost if wrong: a journal under a group-writable data directory is read.
- Ruling: `recent` returns an error for a journal directory others can reach, and an empty list for one
  that does not exist — the two mean different things to a reader — cost if wrong: Plan-004 must handle an
  error it could have ignored.
- Ruling: an empty file is never rotated, and a line cut by a crash counts towards the 1000 — a single
  oversized line would otherwise replace `runs.1.jsonl` with nothing — cost if wrong: none found.
- Ruling: each entrance records before it sends the verdict — a closed pipe still leaves
  the line; a client that leaves loses the line of a run that lasts over the server's 5 s of shutdown — cost
  if wrong: a journal lock held by a stuck process delays the verdict, by 2 s at most.
- Ruling: a failure is written with `writeln!` to stderr, its result ignored — `eprintln!` panics on a
  closed stderr and would lose the verdict — cost if wrong: none found.
- Ruling: `omitted.changedFilesBytes` counts contents and not paths, and `changedFiles` counts binary files
  too — the paths are what the flag drops, not a size asked for — cost if wrong: a reader underestimates
  what was left out.
- Ruling: `create_layout` creates `journal/` as it creates `queue/`; `record` creates it too when `setup`
  never ran, the data directory included — a refusal before `setup` is still a run — cost if wrong: a first
  refused run leaves a data directory behind.
- Ruling: the retry of a creating open that answers `ENOENT` lives in `queue::open`, which the queue and
  the journal share — the queue had the same defect, shown by
  `many_openers_that_create_one_name_at_once_all_get_it` — cost if wrong: a directory removed meanwhile is
  tried 100 times before the error.
- Observation: at the maximum `outputBytes` one NUL-filled line passes 64 MiB, so it has a file to itself
  and two such runs in a row leave two files of about 288 MiB together, before `argv` or many small changed
  files; the plan's Decision Log says the byte limit keeps two files near 128 MiB. A policy that sets a
  larger maximum raises it further.
  The test `a_line_at_the_output_cap_is_bounded` asserts the four sizes' bounds.
- Observation: these are not the largest a line can be. The changed files' cap counts path and content
  bytes only, so many empty files add JSON around each that no cap counts: with 5-byte paths filling the
  cap, 10,067,090 bytes at the default and 81,160,523 at the maximum for the changed files alone. `argv`,
  up to the 16 MiB a spec may be, is not under `outputBytes` either.
- Observation: on macOS, `openat(O_CREAT | O_NOFOLLOW)` of one new name by several callers at once can
  answer one of them `ENOENT`. It lost 1 of 24 concurrent records in 2 of 10 test runs, always on
  `journal.lock`. `journal.rs` retries it; `writers_that_create_the_journal_at_once_all_record` shows it.
  The queue had the same defect, and `queue::open` now retries for both.
  > Promoted to learning on 2026-12-22
- Reviewed: `61c1a38..571d9d7`, the journal, under the security and product-claims lenses. One blocker, a
  lock waited for without bound, and four should-fix, all fixed or stated in `README.md`.
- Ruling: a record waits 2 s for the lock and then is lost with a line on stderr; a refusal over the pending
  cap waits 2 s for its turn too — a verdict is worth more than its line — cost if wrong: a very slow disk
  shared by many runs loses lines.
- Ruling: a reason for not recording is reported once per process, eight reasons at most — a client that
  never reads stderr would block the server — cost if wrong: a later failure for the same reason is silent.
- Ruling: `EXPLOSIVE_SANDBOX_SECURE` turns `secure` on for any value but `false` and empty — a mistyped
  value must not store text — cost if wrong: `0` or `no` turns it on.
- Ruling: a spec that cannot be read is heard when its one `secure` is anything but `false` or null, or, for
  text that is not JSON or names it twice, when it holds the word — its refusal can quote it — cost if
  wrong: a line without text; a key written with escapes in text that is not JSON is not heard.
- Reviewed: `efa5789..1498f37`, the fixes of both reviews, under the security lens: three should-fix and four
  notes, fixed here.
- Deferred minor: `writers_that_create_the_journal_at_once_all_record` failed in 4 of 28 runs of modified
  code during that review, with no message kept, and in none of about 150 of this code. The retry now
  pauses between tries; the message of a failure in CI would say more.
- Deferred minor: an access control list inherited from the directory the user chose is not refused, for
  the journal as for the queue; `README.md` says so.

## Closure

- [x] Run `/vibe-ops:close-task` — do not just delete this file.
