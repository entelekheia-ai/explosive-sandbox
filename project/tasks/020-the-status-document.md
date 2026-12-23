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

# Task: The status document — the queue and the last runs as one view

| Field | Value |
|---|---|
| Status | In Progress |
| Created | 2026-12-22 |
| Author | Danilo Borges |
| Issue | none — the plan tracks it |
| Plan | [Plan-004](../plans/004-the-status-command-and-the-pane.md), Track 1 |

---

## Context

Track 1 of Plan-004 fixes the document the command, the MCP tool, the pane and later the macOS app read. At
the end, the fixture validates against the printed schema, and `status::read` over a data directory with one
held slot and two journal lines returns one holder whose `project` and `elapsedMs` agree with its `id`, no
waiter, and both lines newest first.

Files owned: `src/status.rs`, `tests/fixtures/run-state/status.json`, `Timestamp::parse` in `src/context.rs`,
the schema entry in `src/main.rs`, the `dead_code` attributes of `queue::snapshot` and `journal::recent`.

Gate: `cargo test`, `cargo clippy --all-targets --features integration -- -D warnings`, `cargo fmt --check`,
`./scripts/check.sh`.

## Work items

| # | Priority | Item | Effort |
|---|---|---|---|
| 1 | P0 | The type, `read`, the schema document and the fixture | M |

### 1. The type, `read`, the schema document and the fixture — P0

**What:** `Status` and `status::read`; `schema status`; `status.json`.
**Why:** Tracks 2 and 3 and the app are built against it.
**Change:** as in the plan's Design.

## Implementation order

- [x] P0 — the type, `read`, the schema document and the fixture

## Surprises & Discoveries

- Ruling: an entry's `data` is cut to 8 KiB by one rule over every string and list, tighter until it fits, with
  `clipped` set — a rule that names no field also bounds the ones a later version adds — cost if wrong: a
  long command is shown cut, and the reader has to open the journal.
- Ruling: a verdict member this version does not know is removed when it holds text, and numbers and flags are
  shown — it could be a later version's name for output, which the maintainer decided to leave out — cost if
  wrong: a later version's harmless sentence is not shown by this one. A new text member of the verdict has to
  be added to the lists of shown text in `src/status.rs`; `interruption`, which Plan-003 is adding, is there already.
- Ruling: `omitted` beside the envelope means left out by the view, and `data.omitted` means never stored; both
  have the `--secure` shape — one shape for text that is missing, two places to tell why — cost if wrong: a
  reader that looks at one place only misses the sizes of the other case.
- Ruling: `data` is raw JSON in the printed schema, which names the `queue-entry` and `journal-entry` documents
  in prose — a typed one would make a document with a later version's verdict fail its own schema — cost if
  wrong: a generator gets no types for `data` from this schema alone.
- Ruling: `project` is the identifier's locator also when `data.unnamed` is set, as the plan defines it — cost
  if wrong: a reader that ignores `unnamed` shows `inline-files` as a project's name.
- Ruling: the acceptance holds the slot in-process with `Queue::acquire`, not with the `queue-hold` process —
  a unit test has no path to the binary, and `read` has no command yet — cost if wrong: none; Track 2 runs the
  two-process check the success criteria name.
- Observation: a slot written by 0.1.2 holds a bare number, which `queue::snapshot` does not return, so it is a
  holder with no envelope and counts as the whole budget. Accepted by the coordinator: a case of transition.
- Observation: `stage::tests::hostile_size_is_bounded_by_the_output_cap` measures the memory of the whole test
  process, so a test beside it that builds hundreds of megabytes makes it fail.
- Observation for Track 2: `queue::snapshot` waits for the queue's mutex with no limit, and `journal::recent`
  gives up after two seconds. `recent` has no upper bound here; the command and the tool have to set one.
- Observation for Track 3: `argv` and a refusal's reason are untrusted text and can hold control characters.
- Reviewed: 808b338..dfe1241, on Opus with the security lens. No BLOCKER, five SHOULD-FIX, four NOTE, all
  fixed: the fixture was not newest first (1); no test saw a waiter (2); a long `id`, `sets` or key was not
  bounded (3); unknown verdict text was shown (4); twenty valid entries could make 4 MB (5); the descriptions of
  absent fields and of `heldMiB` (6, 7, 8); two untested branches (9).
